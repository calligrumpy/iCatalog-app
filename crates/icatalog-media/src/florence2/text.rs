//! Florence-2 Base FT uses a six-layer BART encoder and decoder with shared
//! token embeddings. We process one image at a time, without padding.
use crate::caption_model::constants::{FLORENCE2_BOS, FLORENCE2_EOS};
use candle_core::{Device, Result, Tensor};
use candle_nn::{embedding, layer_norm, linear, Embedding, LayerNorm, Linear, VarBuilder};

const WIDTH: usize = 768;
const HEADS: usize = 12;
const HEAD_DIM: usize = WIDTH / HEADS;
const VOCAB: usize = 51_289;
const LAYERS: usize = 6;

struct KeysValues {
    keys: Tensor,
    values: Tensor,
}

impl KeysValues {
    fn append(&self, next: &Self) -> Result<Self> {
        Ok(Self {
            keys: Tensor::cat(&[&self.keys, &next.keys], 1)?,
            values: Tensor::cat(&[&self.values, &next.values], 1)?,
        })
    }
}

struct Attention {
    query: Linear,
    key: Linear,
    value: Linear,
    output: Linear,
    norm: LayerNorm,
}

impl Attention {
    fn new(vb: &VarBuilder<'_>, name: &str) -> Result<Self> {
        let weights = vb.pp(name);
        Ok(Self {
            query: linear(WIDTH, WIDTH, weights.pp("q_proj"))?,
            key: linear(WIDTH, WIDTH, weights.pp("k_proj"))?,
            value: linear(WIDTH, WIDTH, weights.pp("v_proj"))?,
            output: linear(WIDTH, WIDTH, weights.pp("out_proj"))?,
            norm: layer_norm(WIDTH, 1e-5, vb.pp(format!("{name}_layer_norm")))?,
        })
    }

    fn split_heads(x: &Tensor) -> Result<Tensor> {
        x.reshape(((), HEADS, HEAD_DIM))?
            .transpose(0, 1)?
            .contiguous()
    }

    fn project(&self, input: &Tensor) -> Result<KeysValues> {
        Ok(KeysValues {
            keys: Self::split_heads(&input.apply(&self.key)?)?,
            values: Self::split_heads(&input.apply(&self.value)?)?,
        })
    }

    fn attend(&self, input: &Tensor, context: &KeysValues) -> Result<Tensor> {
        let queries = Self::split_heads(&input.apply(&self.query)?)?;
        let scores = (queries.matmul(&context.keys.t()?)? / (HEAD_DIM as f64).sqrt())?;
        let probabilities = candle_nn::ops::softmax_last_dim(&scores)?;
        let combined = probabilities
            .matmul(&context.values)?
            .transpose(0, 1)?
            .contiguous()?
            .reshape(((), WIDTH))?;
        (input + combined.apply(&self.output)?)?.apply(&self.norm)
    }
}

struct Block {
    attention: Attention,
    expand: Linear,
    contract: Linear,
    norm: LayerNorm,
}

impl Block {
    fn new(vb: VarBuilder<'_>) -> Result<Self> {
        Ok(Self {
            attention: Attention::new(&vb, "self_attn")?,
            expand: linear(WIDTH, 3072, vb.pp("fc1"))?,
            contract: linear(3072, WIDTH, vb.pp("fc2"))?,
            norm: layer_norm(WIDTH, 1e-5, vb.pp("final_layer_norm"))?,
        })
    }

    fn feed_forward(&self, x: &Tensor) -> Result<Tensor> {
        let delta = x.apply(&self.expand)?.gelu_erf()?.apply(&self.contract)?;
        (x + delta)?.apply(&self.norm)
    }
}

struct Positions {
    table: Tensor,
    norm: LayerNorm,
}

impl Positions {
    fn new(vb: &VarBuilder<'_>) -> Result<Self> {
        Ok(Self {
            table: vb.get((1026, WIDTH), "embed_positions.weight")?,
            norm: layer_norm(WIDTH, 1e-5, vb.pp("layernorm_embedding"))?,
        })
    }

    fn add(&self, tokens: &Tensor, position: usize) -> Result<Tensor> {
        // BART reserves the first two position embeddings.
        let slice = self
            .table
            .narrow(0, position.saturating_add(2), tokens.dim(0)?)?;
        (tokens + slice)?.apply(&self.norm)
    }
}

struct DecoderLayer {
    block: Block,
    cross: Attention,
}

/// Each image gets its own decoder state. Cross-attention projections are
/// constant across tokens, self-attention sees only this token and its past.
struct DecodeState {
    image_and_prompt: KeysValues,
    history: Option<KeysValues>,
}

impl DecoderLayer {
    fn step(&self, x: &Tensor, state: &mut DecodeState) -> Result<Tensor> {
        let attention = &self.block.attention;
        let current = attention.project(x)?;
        let history = match &state.history {
            Some(previous) => previous.append(&current)?,
            None => current,
        };
        let hidden = attention.attend(x, &history)?;
        state.history = Some(history);
        let hidden = self.cross.attend(&hidden, &state.image_and_prompt)?;
        self.block.feed_forward(&hidden)
    }
}

pub(super) struct Language {
    shared: Embedding,
    bias: Tensor,
    encoder_positions: Positions,
    decoder_positions: Positions,
    encoder: Vec<Block>,
    decoder: Vec<DecoderLayer>,
}

impl Language {
    pub(super) fn new(vb: VarBuilder<'_>) -> Result<Self> {
        let model = vb.pp("model");
        let enc = model.pp("encoder");
        let dec = model.pp("decoder");
        let mut encoder = Vec::with_capacity(LAYERS);
        let mut decoder = Vec::with_capacity(LAYERS);
        for index in 0..LAYERS {
            encoder.push(Block::new(enc.pp("layers").pp(index))?);
            let layer = dec.pp("layers").pp(index);
            decoder.push(DecoderLayer {
                cross: Attention::new(&layer, "encoder_attn")?,
                block: Block::new(layer)?,
            });
        }
        Ok(Self {
            shared: embedding(VOCAB, WIDTH, model.pp("shared"))?,
            bias: vb.get((1, VOCAB), "final_logits_bias")?,
            encoder_positions: Positions::new(&enc)?,
            decoder_positions: Positions::new(&dec)?,
            encoder,
            decoder,
        })
    }

    fn encode(&self, image: &Tensor, prompt: &[u32]) -> Result<Tensor> {
        let tokens = Tensor::new(prompt, &Device::Cpu)?.apply(&self.shared)?;
        let sequence = Tensor::cat(&[&image.squeeze(0)?, &tokens], 0)?;
        let mut hidden = self.encoder_positions.add(&sequence, 0)?;
        for block in &self.encoder {
            let projected = block.attention.project(&hidden)?;
            let attended = block.attention.attend(&hidden, &projected)?;
            hidden = block.feed_forward(&attended)?;
        }
        Ok(hidden)
    }

    pub(super) fn generate(&self, image: &Tensor, prompt: &[u32]) -> Result<Vec<u32>> {
        let encoded = self.encode(image, prompt)?;
        let mut states = self
            .decoder
            .iter()
            .map(|layer| {
                Ok(DecodeState {
                    image_and_prompt: layer.cross.project(&encoded)?,
                    history: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        // A forced start token follows the decoder seed. Bound greedy
        // decoding and suppress repeated trigrams per the checkpoint config.
        let mut ids = Vec::new();
        let mut token = FLORENCE2_EOS;
        for position in 0..96 {
            let input = Tensor::new(&[token], &Device::Cpu)?.apply(&self.shared)?;
            let mut x = self.decoder_positions.add(&input, position)?;
            for (layer, state) in self.decoder.iter().zip(&mut states) {
                x = layer.step(&x, state)?;
            }
            if position == 0 {
                token = FLORENCE2_BOS;
                continue;
            }
            let logits = (x.matmul(&self.shared.embeddings().t()?)? + &self.bias)?;
            let mut scores = logits.squeeze(0)?.to_vec1::<f32>()?;
            token = next_token(&ids, &mut scores)?;
            if token == FLORENCE2_EOS {
                break;
            }
            ids.push(token);
        }
        Ok(ids)
    }
}

fn next_token(ids: &[u32], scores: &mut [f32]) -> Result<u32> {
    if let [.., a, b] = ids {
        for triple in ids.windows(3) {
            if let [x, y, z] = triple {
                if (x, y) == (a, b) {
                    if let Some(score) = scores.get_mut(*z as usize) {
                        *score = f32::NEG_INFINITY;
                    }
                }
            }
        }
    }
    let Some((index, _)) = scores
        .iter()
        .enumerate()
        .filter(|(_, score)| score.is_finite())
        .max_by(|(_, left), (_, right)| left.total_cmp(right))
    else {
        candle_core::bail!("no valid Florence-2 output token");
    };
    Ok(index as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avoids_repeating_trigrams_without_suppressing_other_phrases() {
        let mut scores = [0., 1., 2., 3.];
        assert_eq!(next_token(&[1, 2, 3, 1, 2], &mut scores).unwrap(), 2);
        assert_eq!(
            next_token(&[1, 2, 3, 2, 1], &mut [0., 1., 2., 3.]).unwrap(),
            3
        );
        assert!(next_token(&[], &mut [f32::NAN]).is_err());
    }
}
