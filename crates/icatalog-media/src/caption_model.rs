//! Model selection and verified local file access for native CPU inference.
pub(crate) mod constants;

use crate::{blip, florence2, smolvlm, MediaError, Result};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Model {
    Blip,
    Florence2,
    #[default]
    SmolVlm,
}

impl Model {
    pub fn parse(key: &str) -> Result<Self> {
        match key {
            "blip" => Ok(Self::Blip),
            "florence2" => Ok(Self::Florence2),
            "smolvlm" => Ok(Self::SmolVlm),
            _ => Err(MediaError::Unsupported(
                "choose model blip, florence2 or smolvlm".into(),
            )),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Blip => "blip",
            Self::Florence2 => "florence2",
            Self::SmolVlm => "smolvlm",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Blip => blip::MODEL_ID,
            Self::Florence2 => florence2::MODEL_ID,
            Self::SmolVlm => smolvlm::MODEL_ID,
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
            Self::SmolVlm => "ICATALOG_SMOLVLM_DIR",
        }
    }

    pub fn files(self) -> [ModelFile; 2] {
        match self {
            Self::Blip => [blip::TOKENIZER, blip::WEIGHTS],
            Self::Florence2 => [florence2::TOKENIZER, florence2::WEIGHTS],
            Self::SmolVlm => [smolvlm::TOKENIZER, smolvlm::WEIGHTS],
        }
    }

    pub fn download_base(self) -> &'static str {
        match self {
            Self::Blip => "https://huggingface.co/Salesforce/blip-image-captioning-base/resolve/82a37760796d32b1411fe092ab5d4e227313294b",
            Self::Florence2 => "https://huggingface.co/microsoft/Florence-2-base-ft/resolve/f6c1a25888ffc1d945ee8a1a77ac833c7303d46e",
            Self::SmolVlm => "https://huggingface.co/HuggingFaceTB/SmolVLM-500M-Instruct/resolve/753c1752602b5e739af7a7fa6947a635051897a3",
        }
    }

    pub fn load(self) -> Result<Captioner> {
        match self {
            Self::Blip => Ok(Captioner::Blip(Box::new(blip::Blip::load()?))),
            Self::Florence2 => Ok(Captioner::Florence2(Box::new(florence2::Florence::load()?))),
            Self::SmolVlm => Ok(Captioner::SmolVlm(Box::new(smolvlm::SmolVlm::load()?))),
        }
    }
}

pub enum Captioner {
    Blip(Box<blip::Blip>),
    Florence2(Box<florence2::Florence>),
    SmolVlm(Box<smolvlm::SmolVlm>),
}

impl Captioner {
    pub fn caption(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<String> {
        match self {
            Self::Blip(model) => model.caption(width, height, rgba),
            Self::Florence2(model) => model.caption(width, height, rgba),
            Self::SmolVlm(model) => model.caption(width, height, rgba),
        }
    }
}

/// Strip only complete opening phrases. A phrase inside the description
/// may describe a real object, such as a framed photo on a wall.
pub(crate) fn clean_caption(raw: &str) -> Option<String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut subject = text.as_str();
    while let Some(rest) = constants::CAPTION_PREFIXES.iter().find_map(|prefix| {
        let (opening, rest) = subject.split_at_checked(prefix.len())?;
        if !opening.eq_ignore_ascii_case(prefix) || !rest.starts_with([' ', ',', ':']) {
            return None;
        }
        let rest = rest.trim_start_matches([' ', ',', ':']);
        rest.chars().any(char::is_alphanumeric).then_some(rest)
    }) {
        subject = rest;
    }
    let mut chars = subject.chars();
    let first = chars.next()?;
    if subject.len() == text.len() {
        return Some(text);
    }
    Some(first.to_uppercase().chain(chars).collect())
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

    pub(crate) fn copy_verified(&self, path: &Path, mut output: impl Write) -> io::Result<()> {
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
    fn removes_caption_openings_and_preserves_the_subject() {
        for prefix in CAPTION_PREFIXES {
            assert_eq!(
                clean_caption(&format!("{prefix} a horse.")).as_deref(),
                Some("A horse.")
            );
        }
        assert_eq!(
            clean_caption("  IN this image,\nwe can see: a Photo of  two cats. One is asleep.")
                .as_deref(),
            Some("Two cats. One is asleep.")
        );
        assert_eq!(
            clean_caption("An image of été in Paris").as_deref(),
            Some("Été in Paris")
        );
    }

    #[test]
    fn retains_internal_phrases_whole_words_and_nonempty_text() {
        for text in [
            "A wall with a picture of a bird.",
            "A photo office",
            "In this image we can see.",
            "A picture of",
            "A photo of ...",
            "a cat with green eyes",
        ] {
            assert_eq!(clean_caption(text).as_deref(), Some(text));
        }
        assert_eq!(clean_caption(" \n "), None);
    }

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
    #[ignore = "requires the tokenizer from task model:smolvlm"]
    fn smolvlm_prompt_wraps_one_global_image_and_ends_at_the_assistant_turn() {
        let mut bytes = Vec::new();
        smolvlm::TOKENIZER
            .stage(Model::SmolVlm, &mut bytes)
            .unwrap();
        let tokenizer = tokenizers::Tokenizer::from_bytes(bytes).unwrap();
        let before = tokenizer.encode(SMOLVLM_BEFORE_IMAGE, false).unwrap();
        assert_eq!(before.get_ids().first(), Some(&1));
        assert!(before.get_ids().ends_with(&[49_189, 49_152]));
        let text = format!("{SMOLVLM_AFTER_IMAGE}{SMOLVLM_PROMPT}{SMOLVLM_REPLY}");
        let after = tokenizer.encode(text.as_str(), false).unwrap();
        assert_eq!(after.get_ids().first(), Some(&49_189));
        assert_eq!(
            tokenizer.token_to_id("<end_of_utterance>"),
            Some(SMOLVLM_EOS)
        );
        assert!(after.get_ids().contains(&SMOLVLM_EOS));
        assert_eq!(tokenizer.decode(after.get_ids(), false).unwrap(), text);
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
