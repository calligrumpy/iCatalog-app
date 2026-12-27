//! Paired CPU encoders for semantic search using Immich's SigLIP 2 export.
//! Both encoders produce unit vectors in the same 768-dimensional space.
use crate::{caption_model::ModelFile, MediaError, Result};
use image::imageops::{resize, FilterType};
use ort::{
    session::{Session, SessionOutputs},
    value::Tensor,
};
use std::path::{Path, PathBuf};
use tokenizers::Tokenizer;

pub const MODEL_ID: &str =
    "immich-app/ViT-B-16-SigLIP2__webli@5f3fc29104ebcf51e9d893af57604badd51a3ea6:cpu-v1";
pub const DOWNLOAD_BASE: &str =
    "https://huggingface.co/immich-app/ViT-B-16-SigLIP2__webli/resolve/5f3fc29104ebcf51e9d893af57604badd51a3ea6";
pub const DIRECTORY_VARIABLE: &str = "ICATALOG_SIGLIP2_DIR";
pub const DIMENSIONS: usize = 768;
const SIDE: u32 = 224;
const CONTEXT: usize = 64;

const TOKENIZER: ModelFile = ModelFile {
    name: "textual-tokenizer.json",
    size: 34_362_885,
    sha256: "220c63d496e0c14e63eb656c91e0215e926202e4c74b1f089e09f1920d779b04",
};
const TEXT: ModelFile = ModelFile {
    name: "textual-model.onnx",
    size: 1_129_435_819,
    sha256: "fc9991b415d7d0fac7ed540e875fd08a647c8a1abba99f12542531b004c4b68f",
};
const IMAGE: ModelFile = ModelFile {
    name: "visual-model.onnx",
    size: 371_674_292,
    sha256: "fee10c729875dd203d94f396ac3d664e301d39c977ef6d92e7f467a2a716f0b0",
};
pub const FILES: [(&str, ModelFile); 3] = [
    ("textual/tokenizer.json", TOKENIZER),
    ("textual/model.onnx", TEXT),
    ("visual/model.onnx", IMAGE),
];

pub fn directory() -> PathBuf {
    std::env::var_os(DIRECTORY_VARIABLE)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/siglip2"))
}

/// Fast availability hint only. Loading independently verifies each file.
pub fn text_installed() -> bool {
    let dir = directory();
    [TOKENIZER, TEXT].iter().all(|file| {
        dir.join(file.name)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == file.size)
    })
}

fn error(e: impl std::fmt::Display) -> MediaError {
    MediaError::Decode(format!("SigLIP 2: {e}"))
}

// Give the runtime exactly the verified bytes, even if the cache is replaced
// after verification. Reserve space for the checksum reader's extra byte.
fn read_file(file: &ModelFile) -> Result<Vec<u8>> {
    let path = directory().join(file.name);
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(usize::try_from(file.size).map_err(error)?.saturating_add(1))
        .map_err(error)?;
    file.copy_verified(&path, &mut bytes).map_err(|e| {
        MediaError::Unsupported(format!(
            "SigLIP 2 model file {}: {e}. Run `task model:siglip2` to verify the cache and install missing files.",
            path.display()
        ))
    })?;
    Ok(bytes)
}

fn load(file: &ModelFile) -> Result<Session> {
    let model = read_file(file)?;
    Session::builder()
        .map_err(error)?
        .with_intra_threads(4)
        .map_err(error)?
        .commit_from_memory(&model)
        .map_err(error)
}

fn normalise(vector: &[f32]) -> Result<Vec<f32>> {
    if vector.len() != DIMENSIONS {
        return Err(error("unexpected embedding length"));
    }
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !norm.is_finite() || norm <= 0.0 {
        return Err(error("invalid embedding"));
    }
    Ok(vector.iter().map(|v| v / norm).collect())
}

fn embedding(outputs: SessionOutputs<'_>) -> Result<Vec<f32>> {
    let output = outputs
        .get("embedding")
        .ok_or_else(|| error("missing embedding"))?;
    let (_, values) = output.try_extract_tensor::<f32>().map_err(error)?;
    normalise(values)
}

fn image_input(jpeg: &[u8]) -> Result<Vec<f32>> {
    let image = crate::preview_reader(jpeg).decode()?.into_rgb8();
    crate::check_preview_dimensions(image.width(), image.height())?;
    let resized = resize(&image, SIDE, SIDE, FilterType::CatmullRom);
    // The export specifies a full-frame stretch and RGB channels first.
    let mut pixels = Vec::with_capacity(resized.as_raw().len());
    for channel in 0..3 {
        pixels.extend(
            resized
                .as_raw()
                .iter()
                .skip(channel)
                .step_by(3)
                .map(|v| (f32::from(*v) / 255.0 - 0.5) / 0.5),
        );
    }
    Ok(pixels)
}

pub struct ImageEncoder(Session);

impl ImageEncoder {
    pub fn load() -> Result<Self> {
        load(&IMAGE).map(Self)
    }

    /// Pass a verified, already oriented stored JPEG preview.
    pub fn encode(&mut self, jpeg: &[u8]) -> Result<Vec<f32>> {
        let image = Tensor::from_array(([1, 3, SIDE as usize, SIDE as usize], image_input(jpeg)?))
            .map_err(error)?;
        embedding(self.0.run(ort::inputs![image]).map_err(error)?)
    }
}

fn clean(query: &str) -> Result<String> {
    if query.len() > 4096 {
        return Err(error("search text exceeds 4096 bytes"));
    }
    let mut text = query.to_lowercase();
    text.retain(|c| !c.is_ascii_punctuation());
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(error("enter words to search for"));
    }
    Ok(text)
}

pub struct TextEncoder {
    session: Session,
    tokenizer: Tokenizer,
}

impl TextEncoder {
    pub fn load() -> Result<Self> {
        let tokenizer = Tokenizer::from_bytes(read_file(&TOKENIZER)?).map_err(error)?;
        Ok(Self {
            session: load(&TEXT)?,
            tokenizer,
        })
    }

    pub fn encode(&mut self, query: &str) -> Result<Vec<f32>> {
        let tokens = self.tokenizer.encode(clean(query)?, true).map_err(error)?;
        // The pinned tokenizer adds EOS (1). Right-pad with <pad> (0).
        if tokens.len() > CONTEXT {
            return Err(error(
                "search text exceeds 64 tokens including the end marker",
            ));
        }
        let mut ids: Vec<i32> = tokens
            .get_ids()
            .iter()
            .copied()
            .map(i32::try_from)
            .collect::<std::result::Result<_, _>>()
            .map_err(error)?;
        ids.resize(CONTEXT, 0);
        let text = Tensor::from_array(([1, CONTEXT], ids)).map_err(error)?;
        embedding(self.session.run(ort::inputs![text]).map_err(error)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red_preview() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100)
            .encode(&[255, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        bytes
    }

    #[test]
    fn encoders_can_move_to_a_worker() {
        fn send<T: Send>() {}
        send::<ImageEncoder>();
        send::<TextEncoder>();
    }

    #[test]
    fn preprocessing_uses_stored_jpeg_and_channel_planes() {
        assert!(image_input(b"bad jpeg").is_err());
        let mut preview = red_preview();
        let input = image_input(&preview).unwrap();
        assert_eq!(input.len(), 3 * 224 * 224);
        assert!(input[..224 * 224].iter().all(|v| *v > 0.95));
        assert!(input[224 * 224..].iter().all(|v| *v < -0.95));
        let sof = preview.windows(2).position(|m| m == [0xff, 0xc0]).unwrap();
        preview[sof + 5..sof + 7].copy_from_slice(&1921u16.to_be_bytes());
        assert!(image_input(&preview).is_err());
    }

    #[test]
    fn canonical_queries_are_bounded_and_keep_non_ascii_text() {
        assert_eq!(clean("  TASSE  de\nCAFÉ! ").unwrap(), "tasse de café");
        assert_eq!(clean("自転車").unwrap(), "自転車");
        assert!(clean(" \t!").is_err());
        assert!(clean(&"a".repeat(4097)).is_err());
    }

    #[test]
    fn cosine_inputs_require_finite_nonzero_vectors_of_the_expected_length() {
        for invalid in [0.0, f32::NAN, f32::INFINITY, f32::MAX] {
            assert!(normalise(&[invalid; DIMENSIONS]).is_err());
        }
        assert!(normalise(&[1.0; DIMENSIONS - 1]).is_err());
        let mut values = [0.0; DIMENSIONS];
        values[0] = 3.0;
        values[1] = 4.0;
        assert_eq!(&normalise(&values).unwrap()[..2], &[0.6, 0.8]);
    }

    #[test]
    #[ignore = "requires task model:siglip2"]
    fn installed_pair_encodes_a_stored_preview_and_reuses_the_text_model() {
        assert!(text_installed());
        let red = ImageEncoder::load()
            .unwrap()
            .encode(&red_preview())
            .unwrap();
        let mut text = TextEncoder::load().unwrap();
        assert!(text.encode(&"blue ".repeat(100)).is_err());
        let query = text.encode("red").unwrap();
        assert_eq!(query, text.encode(" RED! ").unwrap());
        let score = |v: &[f32]| red.iter().zip(v).map(|(a, b)| a * b).sum::<f32>();
        assert!(score(&query) > score(&text.encode("blue").unwrap()));
    }
}
