//! Caption prompts and special tokens for the pinned checkpoints.
//! When changing model inputs, bump the affected MODEL_ID pipeline suffix
//! so generation can distinguish existing captions from new results.

/// BLIP Base starts with the decoder token alone, without a text prefix.
pub(crate) const BLIP_DECODER_START: u32 = 30_522;
pub(crate) const BLIP_SEP: u32 = 102;

/// The Florence-2 processor expands `<DETAILED_CAPTION>` to this instruction.
pub(crate) const FLORENCE2_DETAILED_CAPTION_PROMPT: &str =
    "Describe in detail what is shown in the image.";

/// Florence-2 seeds the decoder with EOS and forces BOS as its first token.
pub(crate) const FLORENCE2_EOS: u32 = 2;
pub(crate) const FLORENCE2_BOS: u32 = 0;
