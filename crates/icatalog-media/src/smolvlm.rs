//! SmolVLM-500M-Instruct on CPU. Use one global view of the entire preview.
//! Model configuration: https://huggingface.co/HuggingFaceTB/SmolVLM-500M-Instruct
use crate::caption_model::constants::{
    SMOLVLM_AFTER_IMAGE, SMOLVLM_BEFORE_IMAGE, SMOLVLM_EOS, SMOLVLM_OPENINGS, SMOLVLM_PROMPT,
    SMOLVLM_REPLY,
};
use crate::caption_model::{clean_caption, Model, ModelFile};
use crate::{MediaError, Result};
use candle_core::{DType, Device, Tensor};
use candle_nn::{linear_no_bias, Linear, VarBuilder};
use candle_transformers::models::{llama, siglip};
use image::{imageops, ImageBuffer, Rgba};
use tokenizers::Tokenizer;

pub const MODEL_ID: &str =
    "HuggingFaceTB/SmolVLM-500M-Instruct@753c1752602b5e739af7a7fa6947a635051897a3:global-cpu-v2";

pub(crate) const TOKENIZER: ModelFile = ModelFile {
    name: "tokenizer.json",
    size: 3_548_256,
    sha256: "5ece781dc8d2b2f3e2f289ca0ae50b17cfc27dd27bfe7971bb8241e0b964331a",
};
pub(crate) const WEIGHTS: ModelFile = ModelFile {
    name: "model.safetensors",
    size: 1_015_025_832,
    sha256: "d05b567eeaf534e83d375551f068ed57b5f52d37c657197f644af5ef9db091a2",
};

const SIDE: usize = 512;
const MAX_NEW_TOKENS: usize = 64;

fn model_error(error: impl std::fmt::Display) -> MediaError {
    MediaError::Decode(format!("SmolVLM: {error}"))
}

pub struct SmolVlm {
    vision: siglip::VisionModel,
    projection: Linear,
    language: llama::Llama,
    tokenizer: Tokenizer,
    before: Tensor,
    after: Tensor,
}

fn language_config() -> llama::Config {
    llama::Config {
        hidden_size: 960,
        intermediate_size: 2560,
        vocab_size: 49280,
        num_hidden_layers: 32,
        num_attention_heads: 15,
        num_key_value_heads: 5,
        use_flash_attn: false,
        rms_norm_eps: 1e-5,
        rope_theta: 100_000.,
        rope_scaling: None,
        bos_token_id: Some(1),
        eos_token_id: Some(llama::LlamaEosToks::Single(SMOLVLM_EOS)),
        max_position_embeddings: 8192,
        tie_word_embeddings: false,
    }
}

impl SmolVlm {
    pub fn load() -> Result<Self> {
        let mut bytes = Vec::new();
        TOKENIZER.stage(Model::SmolVlm, &mut bytes)?;
        let tokenizer = Tokenizer::from_bytes(bytes).map_err(model_error)?;
        let mut weights = Vec::new();
        weights
            .try_reserve_exact(WEIGHTS.size as usize)
            .map_err(model_error)?;
        WEIGHTS.stage(Model::SmolVlm, &mut weights)?;
        let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &Device::Cpu)
            .map_err(model_error)?;

        let mut vision_config = siglip::Config::base_patch16_224().vision_config;
        vision_config.image_size = SIDE;
        let vision = siglip::VisionModel::new(&vision_config, false, vb.pp("model.vision_model"))
            .map_err(model_error)?;
        let config = language_config();
        let projection = linear_no_bias(
            16 * vision_config.hidden_size,
            config.hidden_size,
            vb.pp("model.connector.modality_projection.proj"),
        )
        .map_err(model_error)?;
        // Idefics3 nests the Llama layers under text_model but keeps lm_head at the root.
        let text = vb.rename_f(|name| name.replacen("model.", "model.text_model.", 1));
        let language = llama::Llama::load(text, &config).map_err(model_error)?;
        let embed = |text: &str| -> Result<Tensor> {
            let tokens = tokenizer.encode(text, false).map_err(model_error)?;
            let ids = Tensor::from_slice(tokens.get_ids(), (1, tokens.len()), &Device::Cpu)
                .map_err(model_error)?;
            language.embed(&ids).map_err(model_error)
        };
        let before = embed(SMOLVLM_BEFORE_IMAGE)?;
        let after = embed(&format!(
            "{SMOLVLM_AFTER_IMAGE}{SMOLVLM_PROMPT}{SMOLVLM_REPLY}"
        ))?;
        Ok(Self {
            vision,
            projection,
            language,
            tokenizer,
            before,
            after,
        })
    }

    pub fn caption(&self, width: u32, height: u32, rgba: &[u8]) -> Result<String> {
        let image = prepare_input(width, height, rgba)?;
        let raw = self.generate(&image).map_err(model_error)?;
        format_caption(&raw).ok_or_else(|| model_error("empty description"))
    }

    fn generate(&self, image: &Tensor) -> candle_core::Result<String> {
        let features = group_patches(&image.apply(&self.vision)?)?.apply(&self.projection)?;
        let input = Tensor::cat(&[&self.before, &features, &self.after], 1)?;
        let start = input.dim(1)?;
        let mut cache = llama::Cache::new(true, DType::F32, &language_config(), &Device::Cpu)?;
        let mut logits = self.language.forward_input_embed(&input, 0, &mut cache)?;
        let mut ids = Vec::new();
        let mut text = String::new();
        for index in 0..MAX_NEW_TOKENS {
            let next = logits.flatten_all()?.argmax(0)?.to_scalar::<u32>()?;
            if next == SMOLVLM_EOS {
                break;
            }
            ids.push(next);
            // Read one token past a potential sentence boundary. This keeps
            // decimal points and most punctuation inside names intact.
            text = self
                .tokenizer
                .decode(&ids, true)
                .map_err(|e| candle_core::Error::Msg(e.to_string()))?;
            if let Some(sentence) = first_sentence(&text) {
                return Ok(sentence.to_owned());
            }
            if ids.len() == MAX_NEW_TOKENS {
                break;
            }
            let token = Tensor::new(&[[next]], &Device::Cpu)?;
            logits = self.language.forward(&token, start + index, &mut cache)?;
        }
        Ok(text)
    }
}

fn first_sentence(text: &str) -> Option<&str> {
    for (offset, _) in text.match_indices(". ") {
        let before = text.get(..offset)?;
        let word = before.split_whitespace().next_back()?;
        if word.contains('.')
            || matches!(word, "Mr" | "Mrs" | "Ms" | "Dr" | "St" | "No")
            || (word.len() == 1 && word.starts_with(char::is_uppercase))
        {
            continue;
        }
        return text.get(..offset.saturating_add(1));
    }
    None
}

fn format_caption(raw: &str) -> Option<String> {
    let text = clean_caption(raw)?;
    for &(prefix, replacement) in SMOLVLM_OPENINGS {
        if let Some(subject) = text.strip_prefix(prefix) {
            if !subject.chars().any(char::is_alphanumeric) {
                continue;
            }
            let mut chars = subject.chars();
            if replacement.is_empty() {
                return Some(chars.next()?.to_uppercase().chain(chars).collect());
            }
            return Some(format!("{replacement}{subject}"));
        }
    }
    Some(text)
}

/// Pack each 4 × 4 block of the 32 × 32 patch grid in row-major order.
/// The connector then maps these 64 vectors to the decoder's embedding space.
fn group_patches(patches: &Tensor) -> candle_core::Result<Tensor> {
    let channels = patches.dim(2)?;
    patches
        .reshape((1, 8, 4, 8, 4, channels))?
        .transpose(2, 3)?
        .contiguous()?
        .reshape((1, 64, ()))
}

fn prepare_input(width: u32, height: u32, rgba: &[u8]) -> Result<Tensor> {
    if !(1..=1920).contains(&width)
        || !(1..=1920).contains(&height)
        || rgba.len() != (width * height * 4) as usize
    {
        return Err(model_error("invalid preview dimensions or RGBA length"));
    }
    let source = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba)
        .ok_or_else(|| model_error("invalid RGBA buffer"))?;
    let square = imageops::resize(
        &source,
        SIDE as u32,
        SIDE as u32,
        imageops::FilterType::Lanczos3,
    );
    let mut values = Vec::with_capacity(3 * SIDE * SIDE);
    for channel in 0..3 {
        values.extend(
            square
                .pixels()
                .map(|pixel| f32::from(pixel[channel]) / 127.5 - 1.),
        );
    }
    Tensor::from_vec(values, (1, 3, SIDE, SIDE), &Device::Cpu).map_err(model_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_after_the_first_sentence_without_splitting_decimals_or_initials() {
        assert_eq!(first_sentence("A 2.5 metre sign."), None);
        assert_eq!(first_sentence("A U.S. flag. Behind"), Some("A U.S. flag."));
        assert_eq!(
            first_sentence("St. Paul’s Cathedral. In"),
            Some("St. Paul’s Cathedral.")
        );
        assert_eq!(first_sentence("A cat. The"), Some("A cat."));
    }

    #[test]
    fn shortens_complete_openings_and_preserves_uncertainty() {
        for (raw, expected) in [
            ("The main subject is a cat.", "A cat."),
            ("The image depicts an owl.", "An owl."),
            ("The main subject appears to be a bird.", "Possibly a bird."),
            ("A picture of a cat.", "A cat."),
            ("The main subject is ...", "The main subject is ..."),
            ("The main subject island.", "The main subject island."),
        ] {
            assert_eq!(format_caption(raw).as_deref(), Some(expected));
        }
    }

    #[test]
    fn validates_preview_and_normalizes_three_planes() {
        for (width, height) in [(0, 1), (1, 0), (1921, 1), (1, u32::MAX), (1, 2)] {
            assert!(prepare_input(width, height, &[0; 4]).is_err());
        }
        assert!(prepare_input(1, 1, &[0; 5]).is_err());
        let input = prepare_input(1, 1, &[255, 0, 128, 255]).unwrap();
        assert_eq!(input.dims(), &[1, 3, 512, 512]);
        let values = input.flatten_all().unwrap().to_vec1::<f32>().unwrap();
        assert_eq!(values[0], 1.);
        assert_eq!(values[SIDE * SIDE], -1.);
        assert!((values[2 * SIDE * SIDE] - 1. / 255.).abs() < 1e-6);
    }

    #[test]
    fn connector_preserves_patch_order_across_rows_and_columns() {
        let grid = Tensor::arange(0u32, 1024, &Device::Cpu)
            .unwrap()
            .reshape((1, 1024, 1))
            .unwrap();
        let groups = group_patches(&grid)
            .unwrap()
            .squeeze(0)
            .unwrap()
            .to_vec2::<u32>()
            .unwrap();
        assert_eq!(groups.len(), 64);
        assert_eq!(
            groups[0],
            [0, 1, 2, 3, 32, 33, 34, 35, 64, 65, 66, 67, 96, 97, 98, 99]
        );
        assert_eq!(groups[1][0], 4);
        assert_eq!(groups[8][0], 128);
        assert_eq!(groups[63][15], 1023);
    }

    #[test]
    #[ignore = "requires task model:smolvlm and release-mode CPU inference"]
    fn different_images_do_not_share_decoder_state() {
        let model = SmolVlm::load().unwrap();
        let first = model.caption(1, 1, &[255, 0, 0, 255]).unwrap();
        model.caption(1, 1, &[0, 0, 255, 255]).unwrap();
        assert_eq!(model.caption(1, 1, &[255, 0, 0, 255]).unwrap(), first);
    }
}
