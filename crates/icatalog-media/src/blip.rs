//! Local, CPU-only image descriptions from verified, oriented RGBA previews.
use crate::caption_model::constants::{BLIP_DECODER_START, BLIP_SEP};
pub use crate::caption_model::ModelFile;
use std::path::PathBuf;

use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::blip::{BlipForConditionalGeneration, Config};
use image::{imageops, ImageBuffer, Rgba};
use tokenizers::Tokenizer;

use crate::{MediaError, Result};

/// Bump the pipeline suffix when changing preprocessing or decoding.
pub const MODEL_ID: &str =
    "Salesforce/blip-image-captioning-base@82a37760796d32b1411fe092ab5d4e227313294b:cpu-v1";

pub fn model_dir() -> PathBuf {
    crate::caption_model::Model::Blip.directory()
}

pub const WEIGHTS: ModelFile = ModelFile {
    name: "pytorch_model.bin",
    size: 989_820_849,
    sha256: "d6638651a5526cc2ede56f2b5104d6851b0755816d220e5e046870430180c767",
};

pub const TOKENIZER: ModelFile = ModelFile {
    name: "tokenizer.json",
    size: 711_396,
    sha256: "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66",
};

fn model_error(error: impl std::fmt::Display) -> MediaError {
    MediaError::Decode(format!("BLIP: {error}"))
}

pub struct Blip {
    model: BlipForConditionalGeneration,
    tokenizer: Tokenizer,
}

impl Blip {
    /// Load only the pinned model from the local cache. Never contacts the network.
    pub fn load() -> Result<Self> {
        let model = crate::caption_model::Model::Blip;
        let mut tokenizer_bytes = Vec::new();
        TOKENIZER.stage(model, &mut tokenizer_bytes)?;
        let tokenizer = Tokenizer::from_bytes(tokenizer_bytes).map_err(model_error)?;
        // Candle reopens the path for each tensor. Only give it the private
        // copy whose bytes were hashed while streaming from the shared cache.
        let mut staged = tempfile::NamedTempFile::new().map_err(model_error)?;
        WEIGHTS.stage(model, &mut staged)?;
        let weights =
            VarBuilder::from_pth(staged.path(), DType::F32, &Device::Cpu).map_err(model_error)?;
        // Base shares the text architecture and patch size of Large, but uses
        // a 12-layer ViT-B encoder with narrower cross-attention inputs.
        let mut config = Config::image_captioning_large();
        config.vision_config.hidden_size = 768;
        config.vision_config.intermediate_size = 3072;
        config.vision_config.num_hidden_layers = 12;
        config.vision_config.num_attention_heads = 12;
        config.text_config.encoder_hidden_size = 768;
        let model = BlipForConditionalGeneration::new(&config, weights).map_err(model_error)?;
        Ok(Self { model, tokenizer })
    }

    pub fn caption(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<String> {
        let image = prepare_input(width, height, rgba)?;
        self.model.reset_kv_cache();
        let ids = self.generate(&image).map_err(model_error)?;
        let caption = self.tokenizer.decode(&ids, true).map_err(model_error)?;
        if caption.trim().is_empty() {
            return Err(model_error("empty description"));
        }
        Ok(caption.trim().to_owned())
    }

    fn generate(&mut self, image: &Tensor) -> candle_core::Result<Vec<u32>> {
        let features = image.apply(self.model.vision_model())?;
        let mut ids = Vec::new();
        let mut token = BLIP_DECODER_START;
        for _ in 0..32 {
            let input = Tensor::new(&[[token]], &Device::Cpu)?;
            let logits = self.model.text_decoder().forward(&input, &features)?;
            token = logits.flatten_all()?.argmax(0)?.to_scalar::<u32>()?;
            if token == BLIP_SEP {
                break;
            }
            ids.push(token);
        }
        Ok(ids)
    }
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
    // BLIP Base expects the whole frame resized to a square, in RGB channel order.
    let square = imageops::resize(&source, 384, 384, imageops::FilterType::CatmullRom);
    let mut values = Vec::with_capacity(3 * 384 * 384);
    for (channel, mean, std_dev) in [
        (0, 0.48145466_f32, 0.26862954_f32),
        (1, 0.4578275, 0.2613026),
        (2, 0.40821073, 0.2757771),
    ] {
        values.extend(
            square
                .pixels()
                .map(|pixel| (f32::from(pixel[channel]) / 255.0 - mean) / std_dev),
        );
    }
    Tensor::from_vec(values, (1, 3, 384, 384), &Device::Cpu).map_err(model_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires task model:blip and release-mode CPU inference"]
    fn repeated_inference_starts_with_fresh_decoder_state() {
        let mut model = Blip::load().unwrap();
        let first = model.caption(1, 1, &[255, 0, 0, 255]).unwrap();
        model.caption(1, 1, &[0, 0, 255, 255]).unwrap();
        assert_eq!(model.caption(1, 1, &[255, 0, 0, 255]).unwrap(), first);
    }

    #[test]
    fn accepts_only_bounded_rgba_and_normalizes_rgb_planes() {
        for (w, h) in [(0, 1), (1, 0), (1921, 1), (1, u32::MAX), (2, 1)] {
            assert!(prepare_input(w, h, &[0; 4]).is_err());
        }
        assert!(prepare_input(1, 1, &[0; 5]).is_err());
        let input = prepare_input(1, 1, &[255, 0, 0, 255]).unwrap();
        assert_eq!(input.dims(), &[1, 3, 384, 384]);
        let pixels = input.flatten_all().unwrap().to_vec1::<f32>().unwrap();
        assert!((pixels[0] - 1.9303).abs() < 0.001);
        assert!((pixels[384 * 384] + 1.7521).abs() < 0.001);
        assert!((pixels[2 * 384 * 384] + 1.4802).abs() < 0.001);
    }
}
