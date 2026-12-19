//! Caption prompts, special tokens and output formatting.
//! When changing model inputs or output, bump the affected MODEL_ID pipeline suffix
//! so generation can distinguish existing captions from new results.

/// Remove these openings from generated captions, ignoring ASCII case.
pub(crate) const CAPTION_PREFIXES: &[&str] = &[
    "A photo of",
    "A picture of",
    "An image of",
    "In this image we can see",
    "In this image I can see",
    "In this image, we can see",
    "In this image, I can see",
];

/// BLIP Base starts with the decoder token alone, without a text prefix.
pub(crate) const BLIP_DECODER_START: u32 = 30_522;
pub(crate) const BLIP_SEP: u32 = 102;

/// The Florence-2 processor expands `<DETAILED_CAPTION>` to this instruction.
pub(crate) const FLORENCE2_DETAILED_CAPTION_PROMPT: &str =
    "Describe in detail what is shown in the image.";

/// Florence-2 seeds the decoder with EOS and forces BOS as its first token.
pub(crate) const FLORENCE2_EOS: u32 = 2;
pub(crate) const FLORENCE2_BOS: u32 = 0;

/// SmolVLM-500M-Instruct, using one global image between the two chat fragments.
pub(crate) const SMOLVLM_PROMPT: &str =
    "Describe the main subject, surroundings, colours and distinctive visible details \
     in one concise sentence. Begin directly with the subject. Avoid speculation.";
pub(crate) const SMOLVLM_BEFORE_IMAGE: &str =
    "<|im_start|>User:<fake_token_around_image><global-img>";
pub(crate) const SMOLVLM_AFTER_IMAGE: &str = "<fake_token_around_image>";
pub(crate) const SMOLVLM_REPLY: &str = "<end_of_utterance>\nAssistant:";
pub(crate) const SMOLVLM_EOS: u32 = 49_279;

/// Keep uncertainty when shortening a qualified description.
pub(crate) const SMOLVLM_OPENINGS: &[(&str, &str)] = &[
    ("The main subject is ", ""),
    ("The image depicts ", ""),
    ("The main subject appears to be ", "Possibly "),
];
