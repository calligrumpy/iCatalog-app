//! DaViT and the single-frame image projection for Florence-2 Base FT.
//! All grid sizes and channel counts come from the pinned model configuration.

use candle_core::{Device, Result, Tensor};
use candle_nn::{
    conv2d, layer_norm, linear, ops::softmax_last_dim, Conv2d, Conv2dConfig, LayerNorm, Linear,
    VarBuilder,
};
use image::{imageops, ImageBuffer, Rgba};

const SIZE: usize = 768;
const WINDOW: usize = 12;
const HEAD: usize = 32;
const GRID: usize = 24;
const EPS: f64 = 1e-5;

fn prepare(width: u32, height: u32, rgba: &[u8]) -> Result<Tensor> {
    if !(1..=1920).contains(&width)
        || !(1..=1920).contains(&height)
        || rgba.len() != (width * height * 4) as usize
    {
        candle_core::bail!("invalid preview dimensions or RGBA length")
    }
    let Some(source) = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba) else {
        candle_core::bail!("invalid RGBA buffer")
    };
    // Catalogue previews are opaque JPEGs. Keep the whole frame, including corners.
    let square = imageops::resize(
        &source,
        SIZE as u32,
        SIZE as u32,
        imageops::FilterType::CatmullRom,
    );
    let mut rgb = Vec::with_capacity(3 * SIZE * SIZE);
    for (channel, mean, std) in [
        (0, 0.485_f32, 0.229_f32),
        (1, 0.456, 0.224),
        (2, 0.406, 0.225),
    ] {
        rgb.extend(
            square
                .pixels()
                .map(|p| (f32::from(p[channel]) / 255. - mean) / std),
        );
    }
    Tensor::from_vec(rgb, (1, 3, SIZE, SIZE), &Device::Cpu)
}

pub(super) struct Vision {
    stages: Vec<Stage>,
    position: Tensor,
    projection: Tensor,
    norm: LayerNorm,
}

impl Vision {
    pub(super) fn new(vb: VarBuilder<'_>) -> Result<Self> {
        let tower = vb.pp("vision_tower");
        let mut stages = Vec::new();
        let mut input = 3;
        for (index, (channels, depth)) in [(128, 1), (256, 1), (512, 9), (1024, 1)]
            .into_iter()
            .enumerate()
        {
            stages.push(Stage::new(&tower, index, input, channels, depth)?);
            input = channels;
        }

        let axis = |name| vb.get((50, 512), name)?.narrow(0, 0, GRID);
        let columns = axis("image_pos_embed.column_embeddings.weight")?
            .unsqueeze(0)?
            .broadcast_as((GRID, GRID, 512))?;
        let rows = axis("image_pos_embed.row_embeddings.weight")?
            .unsqueeze(1)?
            .broadcast_as((GRID, GRID, 512))?;
        let frame = vb
            .get((100, 1024), "visual_temporal_embed.pos_idx_to_embed")?
            .narrow(0, 0, 1)?;
        let position = Tensor::cat(&[columns, rows], 2)?
            .reshape((GRID * GRID, 1024))?
            .broadcast_add(&frame)?;
        Ok(Self {
            stages,
            position,
            projection: vb.get((1024, 768), "image_projection")?,
            norm: layer_norm(768, EPS, vb.pp("image_proj_norm"))?,
        })
    }

    pub(super) fn encode(&self, width: u32, height: u32, rgba: &[u8]) -> Result<Tensor> {
        let mut x = prepare(width, height, rgba)?;
        for stage in &self.stages {
            x = stage.forward(x)?;
        }
        let patches = (&x + &self.position)?;
        // Spatial mean followed by temporal means (one frame per patch).
        let sequence = Tensor::cat(&[patches.mean_keepdim(0)?, patches], 0)?;
        sequence
            .matmul(&self.projection)?
            .apply(&self.norm)?
            .unsqueeze(0)
    }
}

struct Stage {
    embed: Conv2d,
    norm: LayerNorm,
    blocks: Vec<Block>,
    side: usize,
    channels: usize,
    first: bool,
}

impl Stage {
    fn new(
        tower: &VarBuilder<'_>,
        index: usize,
        input: usize,
        channels: usize,
        depth: usize,
    ) -> Result<Self> {
        let first = index == 0;
        let (kernel, stride, padding) = if first { (7, 4, 3) } else { (3, 2, 1) };
        let config = Conv2dConfig {
            stride,
            padding,
            ..Default::default()
        };
        let conv = tower.pp(format!("convs.{index}"));
        let mut blocks = Vec::new();
        for layer in 0..depth {
            let pair = tower.pp(format!("blocks.{index}.{layer}"));
            blocks.push(Block::new(
                pair.pp("spatial_block"),
                channels,
                Attention::Window,
            )?);
            blocks.push(Block::new(
                pair.pp("channel_block"),
                channels,
                Attention::Channel,
            )?);
        }
        Ok(Self {
            embed: conv2d(input, channels, kernel, config, conv.pp("proj"))?,
            norm: layer_norm(if first { channels } else { input }, EPS, conv.pp("norm"))?,
            blocks,
            side: (SIZE / 4) >> index,
            channels,
            first,
        })
    }

    fn forward(&self, mut x: Tensor) -> Result<Tensor> {
        let side = self.side;
        // The stem normalizes its output. Later stages normalize the preceding grid.
        if !self.first {
            x = x.apply(&self.norm)?.t()?.contiguous()?.reshape((
                1,
                self.channels / 2,
                side * 2,
                side * 2,
            ))?;
        }
        x = x
            .apply(&self.embed)?
            .reshape((self.channels, side * side))?
            .t()?
            .contiguous()?;
        if self.first {
            x = x.apply(&self.norm)?;
        }
        for block in &self.blocks {
            x = block.forward(x, side)?;
        }
        Ok(x)
    }
}

enum Attention {
    Window,
    Channel,
}

struct Block {
    before_attention: Depthwise,
    kind: Attention,
    attention_norm: LayerNorm,
    qkv: Linear,
    projection: Linear,
    before_ffn: Depthwise,
    ffn_norm: LayerNorm,
    expand: Linear,
    reduce: Linear,
}

impl Block {
    fn new(vb: VarBuilder<'_>, c: usize, kind: Attention) -> Result<Self> {
        let attention = vb.pp(match kind {
            Attention::Window => "window_attn",
            Attention::Channel => "channel_attn",
        });
        Ok(Self {
            before_attention: Depthwise::new(vb.pp("conv1.fn.dw"), c)?,
            kind,
            attention_norm: layer_norm(c, EPS, attention.pp("norm"))?,
            qkv: linear(c, 3 * c, attention.pp("fn.qkv"))?,
            projection: linear(c, c, attention.pp("fn.proj"))?,
            before_ffn: Depthwise::new(vb.pp("conv2.fn.dw"), c)?,
            ffn_norm: layer_norm(c, EPS, vb.pp("ffn.norm"))?,
            expand: linear(c, 4 * c, vb.pp("ffn.fn.net.fc1"))?,
            reduce: linear(4 * c, c, vb.pp("ffn.fn.net.fc2"))?,
        })
    }

    fn forward(&self, x: Tensor, side: usize) -> Result<Tensor> {
        let x = self.before_attention.residual(x, side)?;
        let attended = self.attend(x.apply(&self.attention_norm)?, side)?;
        let x = self.before_ffn.residual((x + attended)?, side)?;
        let hidden = x.apply(&self.ffn_norm)?.apply(&self.expand)?.gelu_erf()?;
        x + hidden.apply(&self.reduce)?
    }

    fn attend(&self, x: Tensor, side: usize) -> Result<Tensor> {
        let (pixels, channels) = x.dims2()?;
        let heads = channels / HEAD;
        // Every stage's side divides evenly into 12x12 windows. Channel
        // attention instead treats the full image as one group of tokens.
        let span = match self.kind {
            Attention::Window => WINDOW,
            Attention::Channel => side,
        };
        let across = side / span;
        let tokens = span * span;
        let ordered = x
            .reshape((across, span, across, span, channels))?
            .transpose(1, 2)?
            .reshape((pixels, channels))?;
        let qkv = ordered
            .apply(&self.qkv)?
            .reshape((across * across, tokens, 3, heads, HEAD))?
            .permute((2, 0, 3, 1, 4))?
            .contiguous()?
            .reshape((3, across * across * heads, tokens, HEAD))?;
        let q = qkv.get(0)?;
        let k = qkv.get(1)?;
        let v = qkv.get(2)?;
        let mixed = match self.kind {
            Attention::Window => {
                let scores = (q / (HEAD as f64).sqrt())?.matmul(&k.t()?)?;
                softmax_last_dim(&scores)?.matmul(&v)?
            }
            Attention::Channel => {
                // Each head has a 32x32 matrix of channel correlations.
                let scores = (q / (tokens as f64).sqrt())?.t()?.matmul(&k)?;
                v.matmul(&softmax_last_dim(&scores)?.t()?)?
            }
        };
        mixed
            .reshape((across * across, heads, tokens, HEAD))?
            .transpose(1, 2)?
            .reshape((across, across, span, span, channels))?
            .transpose(1, 2)?
            .reshape((pixels, channels))?
            .apply(&self.projection)
    }
}

// Candle's CPU grouped convolution runs a separate convolution per channel.
// Keep channels contiguous instead, and fuse the residual with the 3x3 filter.
struct Depthwise {
    taps: Vec<Vec<f32>>,
    bias: Vec<f32>,
}

impl Depthwise {
    fn new(vb: VarBuilder<'_>, channels: usize) -> Result<Self> {
        Ok(Self {
            taps: vb
                .get((channels, 1, 3, 3), "weight")?
                .reshape((channels, 9))?
                .t()?
                .to_vec2()?,
            bias: vb.get(channels, "bias")?.to_vec1()?,
        })
    }

    fn residual(&self, x: Tensor, side: usize) -> Result<Tensor> {
        let channels = self.bias.len();
        let input = x.flatten_all()?.to_vec1::<f32>()?;
        let mut output = input.clone();
        for pixel in output.chunks_exact_mut(channels) {
            for (value, bias) in pixel.iter_mut().zip(&self.bias) {
                *value += bias;
            }
        }
        let pitch = side * channels;
        for (y, row) in output.chunks_exact_mut(pitch).enumerate() {
            for (i, weights) in self.taps.iter().enumerate() {
                let Some(sy) = (y + i / 3).checked_sub(1).filter(|&sy| sy < side) else {
                    continue;
                };
                // Skip pixels outside the grid to supply one pixel of zero padding.
                let src = sy * pitch + if i % 3 == 2 { channels } else { 0 };
                let dst = if i % 3 == 0 { channels } else { 0 };
                let Some((src, dst)) = input.get(src..(sy + 1) * pitch).zip(row.get_mut(dst..))
                else {
                    candle_core::bail!("inconsistent vision grid")
                };
                for (pixel, target) in src
                    .chunks_exact(channels)
                    .zip(dst.chunks_exact_mut(channels))
                {
                    for ((value, sample), weight) in target.iter_mut().zip(pixel).zip(weights) {
                        *value += sample * weight;
                    }
                }
            }
        }
        Tensor::from_vec(output, (side * side, channels), &Device::Cpu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_core::DType;

    #[test]
    fn rejects_invalid_preview_geometry_before_resizing() {
        for (width, height) in [(0, 1), (1, 0), (1921, 1), (u32::MAX, u32::MAX), (2, 1)] {
            assert!(prepare(width, height, &[0; 4]).is_err());
        }
        assert!(prepare(1, 1, &[0; 5]).is_err());
    }

    #[test]
    fn normalizes_rgb_in_channel_order() -> Result<()> {
        let rgb = prepare(1, 1, &[255, 0, 128, 255])?;
        assert_eq!(rgb.dims(), &[1, 3, 768, 768]);
        let expected = [
            (1. - 0.485) / 0.229,
            -0.456 / 0.224,
            (128. / 255. - 0.406) / 0.225,
        ];
        for (i, value) in expected.into_iter().enumerate() {
            let sample = rgb.get(0)?.get(i)?.get(0)?.get(0)?.to_scalar::<f32>()?;
            assert!((sample - value).abs() < 1e-5);
        }
        Ok(())
    }

    #[test]
    fn fused_filter_matches_grouped_convolution_with_padding() -> Result<()> {
        let dev = &Device::Cpu;
        let x = Tensor::arange(0f32, 32., dev)?.reshape((16, 2))?;
        let weights = Tensor::arange(-9f32, 9., dev)?.reshape((2, 1, 3, 3))?;
        let bias = Tensor::new(&[-1f32, 2.], dev)?;
        let kernel = VarBuilder::from_tensors(
            [
                ("weight".into(), weights.clone()),
                ("bias".into(), bias.clone()),
            ]
            .into(),
            DType::F32,
            dev,
        );
        let conv = x
            .t()?
            .contiguous()?
            .reshape((1, 2, 4, 4))?
            .conv2d(&weights, 1, 1, 1, 2)?
            .reshape((2, 16))?
            .t()?;
        let expected = (&x + conv)?.broadcast_add(&bias)?;
        let actual = Depthwise::new(kernel, 2)?.residual(x, 4)?;
        assert_eq!(actual.to_vec2::<f32>()?, expected.to_vec2::<f32>()?);
        Ok(())
    }

    #[test]
    fn uniform_attention_averages_within_each_window_or_channel_group() -> Result<()> {
        let dev = &Device::Cpu;
        let dtype = DType::F32;
        let c = 2 * HEAD;
        let mut block = Block::new(VarBuilder::zeros(dtype, dev), c, Attention::Window)?;
        // Zero queries and keys give uniform weights. Preserve the values.
        let identity = Tensor::eye(c, dtype, dev)?;
        let zeros = Tensor::zeros((2 * c, c), dtype, dev)?;
        block.qkv = Linear::new(Tensor::cat(&[zeros, identity.clone()], 0)?, None);
        block.projection = Linear::new(identity, None);
        let side = 2 * WINDOW;
        let input: Vec<f32> = (0..side * side)
            .flat_map(|i| {
                let window = 2 * (i / side / WINDOW) + (i % side) / WINDOW;
                (0..c).map(move |j| (10 * window + j) as f32)
            })
            .collect();
        let x = Tensor::from_vec(input, (side * side, c), dev)?;
        let spatial = block.attend(x.clone(), side)?;
        let error = (&spatial - &x)?.abs()?.max_all()?.to_scalar::<f32>()?;
        assert!(error < 0.001);
        block.kind = Attention::Channel;
        let channels = block.attend(x, side)?.to_vec2::<f32>()?;
        assert_eq!(channels[0][0], 15.5);
        assert_eq!(channels[side * side - 1][c - 1], 77.5);
        Ok(())
    }

    #[test]
    fn channel_scores_use_token_count_and_mix_values_in_query_order() -> Result<()> {
        let dev = &Device::Cpu;
        let dtype = DType::F32;
        let mut block = Block::new(VarBuilder::zeros(dtype, dev), HEAD, Attention::Channel)?;
        // Each of four pixels has Q=e0, K=V=e1. Only score (0,1) is
        // nonzero, with value 4/sqrt(4). All other rows mix uniformly.
        let mut bias = vec![0f32; 3 * HEAD];
        bias[0] = 1.;
        bias[HEAD + 1] = 1.;
        bias[2 * HEAD + 1] = 1.;
        block.qkv = Linear::new(
            Tensor::zeros((3 * HEAD, HEAD), dtype, dev)?,
            Some(Tensor::new(bias, dev)?),
        );
        block.projection = Linear::new(Tensor::eye(HEAD, dtype, dev)?, None);
        let mixed = block.attend(Tensor::zeros((4, HEAD), dtype, dev)?, 2)?;
        let expected = 2f32.exp() / (2f32.exp() + 31.);
        for row in mixed.to_vec2::<f32>()? {
            assert!((row[0] - expected).abs() < 1e-6);
            assert_eq!(row[1], 1. / 32.);
        }
        Ok(())
    }
}
