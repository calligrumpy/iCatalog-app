//! Native Florence-2 Base FT detailed captioning with a fixed, verified checkpoint.
//! Architecture and task definitions: https://huggingface.co/microsoft/Florence-2-base-ft
mod text;
mod vision;

use crate::caption_model::{Model, ModelFile};
use crate::{MediaError, Result};
use candle_core::{DType, Device};
use candle_nn::VarBuilder;
use tokenizers::Tokenizer;

pub const MODEL_ID: &str =
    "microsoft/Florence-2-base-ft@f6c1a25888ffc1d945ee8a1a77ac833c7303d46e:detailed-cpu-v1";

pub(crate) const WEIGHTS: ModelFile = ModelFile {
    name: "model.safetensors",
    size: 463_221_266,
    sha256: "58757d657ff44051314c8030b68e04cb1bb618ca9a4885418f111f6fb708185a",
};
pub(crate) const TOKENIZER: ModelFile = ModelFile {
    name: "tokenizer.json",
    size: 1_355_863,
    sha256: "847bbeab6174d66a88898f729d52fa8d355fafe1bea101cf960dd404581df70e",
};

fn model_error(error: impl std::fmt::Display) -> MediaError {
    MediaError::Decode(format!("Florence-2: {error}"))
}

pub struct Florence {
    vision: vision::Vision,
    language: text::Language,
    tokenizer: Tokenizer,
    prompt: Vec<u32>,
}

impl Florence {
    pub fn load() -> Result<Self> {
        let mut bytes = Vec::new();
        TOKENIZER.stage(Model::Florence2, &mut bytes)?;
        let tokenizer = Tokenizer::from_bytes(bytes).map_err(model_error)?;
        // The processor expands <DETAILED_CAPTION> before BART tokenization.
        let prompt = tokenizer
            .encode("Describe in detail what is shown in the image.", true)
            .map_err(model_error)?
            .get_ids()
            .to_vec();
        let mut weights = Vec::new();
        weights
            .try_reserve_exact(WEIGHTS.size as usize)
            .map_err(model_error)?;
        WEIGHTS.stage(Model::Florence2, &mut weights)?;
        let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &Device::Cpu)
            .map_err(model_error)?;
        Ok(Self {
            vision: vision::Vision::new(vb.clone()).map_err(model_error)?,
            language: text::Language::new(vb.pp("language_model")).map_err(model_error)?,
            tokenizer,
            prompt,
        })
    }

    pub fn caption(&self, width: u32, height: u32, rgba: &[u8]) -> Result<String> {
        let image = self
            .vision
            .encode(width, height, rgba)
            .map_err(model_error)?;
        let ids = self
            .language
            .generate(&image, &self.prompt)
            .map_err(model_error)?;
        let raw = self.tokenizer.decode(&ids, true).map_err(model_error)?;
        let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            return Err(model_error("empty description"));
        }
        Ok(text)
    }
}
