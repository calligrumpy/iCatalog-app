//! Model selection and verified local file access for native CPU inference.
pub(crate) mod constants;

use crate::{blip, florence2, MediaError, Result};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Blip,
    Florence2,
}

impl Model {
    pub fn parse(key: &str) -> Result<Self> {
        match key {
            "blip" => Ok(Self::Blip),
            "florence2" => Ok(Self::Florence2),
            _ => Err(MediaError::Unsupported(
                "choose model blip or florence2".into(),
            )),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Blip => "blip",
            Self::Florence2 => "florence2",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Blip => blip::MODEL_ID,
            Self::Florence2 => florence2::MODEL_ID,
        }
    }

    pub fn directory(self) -> PathBuf {
        std::env::var_os(self.directory_variable())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target")
                    .join(self.key())
            })
    }

    pub fn directory_variable(self) -> &'static str {
        match self {
            Self::Blip => "ICATALOG_BLIP_DIR",
            Self::Florence2 => "ICATALOG_FLORENCE2_DIR",
        }
    }

    pub fn files(self) -> [ModelFile; 2] {
        match self {
            Self::Blip => [blip::TOKENIZER, blip::WEIGHTS],
            Self::Florence2 => [florence2::TOKENIZER, florence2::WEIGHTS],
        }
    }

    pub fn download_base(self) -> &'static str {
        match self {
            Self::Blip => "https://huggingface.co/Salesforce/blip-image-captioning-base/resolve/82a37760796d32b1411fe092ab5d4e227313294b",
            Self::Florence2 => "https://huggingface.co/microsoft/Florence-2-base-ft/resolve/f6c1a25888ffc1d945ee8a1a77ac833c7303d46e",
        }
    }

    pub fn load(self) -> Result<Captioner> {
        match self {
            Self::Blip => Ok(Captioner::Blip(Box::new(blip::Blip::load()?))),
            Self::Florence2 => Ok(Captioner::Florence2(Box::new(florence2::Florence::load()?))),
        }
    }
}

pub enum Captioner {
    Blip(Box<blip::Blip>),
    Florence2(Box<florence2::Florence>),
}

impl Captioner {
    pub fn caption(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<String> {
        match self {
            Self::Blip(model) => model.caption(width, height, rgba),
            Self::Florence2(model) => model.caption(width, height, rgba),
        }
    }
}

/// The downloader and the offline loader enforce the same revision and digests.
pub struct ModelFile {
    pub name: &'static str,
    pub size: u64,
    pub(crate) sha256: &'static str,
}

impl ModelFile {
    pub fn verify(&self, path: &Path) -> io::Result<()> {
        self.copy_verified(path, io::sink())
    }

    fn copy_verified(&self, path: &Path, mut output: impl Write) -> io::Result<()> {
        let metadata = path.symlink_metadata()?;
        if !metadata.is_file() || metadata.len() != self.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected model file type or size",
            ));
        }
        let mut digest = Sha256::new();
        let input = File::open(path)?.take(self.size.saturating_add(1));
        let mut reader = BufReader::with_capacity(128 * 1024, input);
        loop {
            let bytes = reader.fill_buf()?;
            if bytes.is_empty() {
                break;
            }
            digest.update(bytes);
            output.write_all(bytes)?;
            let count = bytes.len();
            reader.consume(count);
        }
        if reader.get_ref().limit() != 1 || format!("{:x}", digest.finalize()) != self.sha256 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "model checksum mismatch",
            ));
        }
        Ok(())
    }

    pub(crate) fn stage(&self, model: Model, output: impl Write) -> Result<()> {
        let path = model.directory().join(self.name);
        self.copy_verified(&path, output).map_err(|e| {
            MediaError::Unsupported(format!(
                "Model file {}: {e}. Run `task model:{}` to verify the cache and install missing files.",
                path.display(), model.key()
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use constants::*;

    #[test]
    #[ignore = "requires the tokenizers from task model:blip and task model:florence2"]
    fn caption_inputs_match_the_pinned_tokenizers() {
        let tokenizer = |model: Model| {
            let mut bytes = Vec::new();
            let [file, _] = model.files();
            file.stage(model, &mut bytes).unwrap();
            tokenizers::Tokenizer::from_bytes(bytes).unwrap()
        };
        let blip = tokenizer(Model::Blip);
        // The decoder token is the first extra ID after the BERT vocabulary.
        assert_eq!(BLIP_DECODER_START as usize, blip.get_vocab_size(false));
        assert_eq!(blip.token_to_id("[SEP]"), Some(BLIP_SEP));

        let florence = tokenizer(Model::Florence2);
        let prompt = florence
            .encode(FLORENCE2_DETAILED_CAPTION_PROMPT, true)
            .unwrap();
        let ids = prompt.get_ids();
        assert_eq!(ids.first(), Some(&FLORENCE2_BOS));
        assert_eq!(ids.last(), Some(&FLORENCE2_EOS));
        assert_eq!(
            florence.decode(ids, true).unwrap(),
            FLORENCE2_DETAILED_CAPTION_PROMPT
        );
    }

    #[test]
    fn checks_size_and_digest_before_reading_model_data() {
        let dir = tempfile::tempdir().unwrap();
        let file = ModelFile {
            name: "fixture",
            size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let path = dir.path().join(file.name);
        for bytes in ["", "ab", "abcd", "abd"] {
            std::fs::write(&path, bytes).unwrap();
            assert!(file.verify(&path).is_err());
        }
        std::fs::write(&path, "abc").unwrap();
        let mut staged = Vec::new();
        file.copy_verified(&path, &mut staged).unwrap();
        std::fs::write(path, "xyz").unwrap();
        assert_eq!(staged, b"abc");
    }
}
