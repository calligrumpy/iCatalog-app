# Third-party source attribution

iCatalog's legacy catalogue research remains clean-room. No iView, Expression
Media or Phase One source code or assets are included.

| Component | Origin | Licence | Local use |
|---|---|---|---|
| BLIP Base weights and tokenizer | [Salesforce BLIP Base](https://huggingface.co/Salesforce/blip-image-captioning-base/tree/82a37760796d32b1411fe092ab5d4e227313294b) | BSD-3-Clause per model card | Optional download for local descriptions. Only digests and the model revision are in the repository. |
| Florence-2 Base FT | [Microsoft checkpoint and model definition](https://huggingface.co/microsoft/Florence-2-base-ft/tree/f6c1a25888ffc1d945ee8a1a77ac833c7303d46e) | MIT per model card | Optional weights and tokenizer download. Native Rust implementation of the detailed caption task. |
| SmolVLM-500M-Instruct | [Hugging Face checkpoint and configuration](https://huggingface.co/HuggingFaceTB/SmolVLM-500M-Instruct/tree/753c1752602b5e739af7a7fa6947a635051897a3) | Apache-2.0 per model card | Optional weights and tokenizer download. Native CPU captioning from a single full-frame preview. |
| Extended description benchmark | [Image credits and source links](docs/description-samples.md) | CC0 | 41 additional Wikimedia Commons photographs downloaded on demand. |
| Candle and Tokenizers | [Candle](https://github.com/huggingface/candle), [Tokenizers](https://github.com/huggingface/tokenizers) | Candle MIT OR Apache-2.0, Tokenizers Apache-2.0 | Native CPU inference and English decoding under the optional `descriptions` feature. |
| Description benchmark | [scikit-image sample credits](https://scikit-image.org/docs/stable/api/skimage.data.html), [v0.24.0 data](https://github.com/scikit-image/scikit-image/tree/v0.24.0/skimage/data) | Public domain or CC0 | Astronaut and Hubble Deep Field (NASA), camera (Lav Varshney), Chelsea and clock (Stefan van der Walt), coffee (Rachel Michetti), horse (Andreas Preuss), rocket (SpaceX). Downloaded for the opt-in benchmark. |
| Landscape benchmark | [Tetons reflected in String Lake](https://commons.wikimedia.org/wiki/File:Tetons_reflected_in_String_Lake_(48877043197).jpg) | Public domain, National Park Service | NPS/Adams, Grand Teton National Park. Downloaded for the opt-in benchmark. |
| `tiny_http` 0.12.0 | [tiny-http/tiny-http](https://github.com/tiny-http/tiny-http), crates.io release 0.12.0 | MIT OR Apache-2.0; both licence texts retained in `vendor/tiny_http/` | Vendored HTTP server dependency, patched for bounded rejected-request handling and fallible Rustls TLS configuration. See [patch notes](vendor/tiny_http/ICATALOG-PATCH.md). |
| `renamore` 0.3.2 | [indianakernick/renamore](https://github.com/indianakernick/renamore), crates.io release 0.3.2 | MIT OR Apache-2.0 | Windows-only exclusive rename API for original media and folders (D146). |
| Craft media and GUI crates | [storytold/craft-libs](https://github.com/storytold/craft-libs/tree/249a41bd9306a1b34330ac94e596a1a8b881378a), exact revision `249a41bd9306a1b34330ac94e596a1a8b881378a` | MIT OR Apache-2.0; texts and upstream notices retained in `licenses/craft-libs/` | RAW preview/sensor decode and basic development, metadata/TIFF, PSD/KRA/ORA/Affinity/EPS/PDF/Craft document renditions; native docking/workspace components, widget palettes, toolbar fitting/overflow, icon buttons, section layout and queued pickers. See [coverage](docs/media-support.md). |
| Coordinated egui and winit forks | [storytold/egui](https://github.com/storytold/egui/tree/6d518fc799681571963842f95b55a6b68431b15a), [storytold/winit](https://github.com/storytold/winit/tree/a517b3846ee8457d84ee4975110bfda6797c44dc) | egui MIT OR Apache-2.0; winit Apache-2.0 | Root patches for the native egui 0.37 stack. Default/monochrome font notices are retained. |
| Patched Hayro and Vello PDF backends | craft-libs revision above, root Cargo patches | MIT OR Apache-2.0; retained backend notices | First-page CPU rasterization; embedded Foxit/PDFium fonts and Adobe CMaps use BSD notices, the CMYK profile is CC0. No Poppler/system PDF renderer. |
| Inter and JetBrains Mono fonts | [Pinned sources and SHA-256 hashes](licenses/ui-fonts/README.md); Inter and JetBrains Mono Project Authors | SIL OFL 1.1; copyright/licence texts retained in `licenses/ui-fonts/` | Unmodified fonts embedded only in the desktop UI: Inter regular body/buttons, Inter semibold headings and JetBrains Mono monospace (D119). Notices included in desktop/NAS/container packages. |
| Unicode/ICU data | `icu_locale_core` 2.3.0, through craft-i18n | Unicode License v3, retained | Shared UI locale support. |
| `craft-sqlite` wire helpers | Same exact craft-libs revision above | MIT OR Apache-2.0; covered by the retained Craft licence texts | Bounded SQLite byte primitives for saved `.clip` canvas PNG extraction (D106); no SQL execution. |
| `craft-zip` and `craft-xml` | Same exact craft-libs revision above | MIT OR Apache-2.0; covered by the retained Craft licence texts | Bounded ZIP/XML reads for saved `.reb` canvas PNG extraction (D108); no layer rendering or external file access. |
| `craft-plist` | Same exact craft-libs revision above | MIT OR Apache-2.0; covered by the retained Craft licence texts and upstream attribution | Bounded binary property-list reading for Procreate/ProCraft document geometry; existing craft-zip reads the saved QuickLook PNG (D111). No application code copied. |

D111 normal tests generate original binary plist/ZIP/PNG fixtures. Only the
owner-authorized ProCraft examples belong in the optional corpus; the private
third-party Procreate document, reference image and extracted artwork are excluded.

D108 fixtures in `crates/icatalog-media/tests/craft/reb.rs` and `crates/icatalog-engine/tests/craft_import/reb.rs` generate original synthetic pixels/XML/ZIP bytes under this repository’s MIT licence. The supplied REB/export pair stays in the optional sample corpus with unresolved provenance/licensing; see [REB evidence](docs/reb-format.md).

D106 test images and database fixtures in `crates/icatalog-media/tests/craft/clip.rs` and
`crates/icatalog-engine/tests/craft_import/clip.rs` are generated in Rust from original
synthetic pixels/schema data, under this repository's MIT licence. The owner's
local `.clip`/PNG pair lives in the optional separate sample repository (D107).
It is not published or embedded in normal tests; its manifest records unresolved
licensing/provenance and opt-in corpus expectations. See [evidence and hashes](docs/clip-format.md)
and [corpus setup](docs/media-corpus.md).

Other Rust dependencies are resolved by Cargo and retain their respective package
licences. This is not a complete software bill of materials. The
[Craft notice bundle](licenses/craft-libs/README.md) records source paths and
hashes and is included in desktop/NAS packages and Docker images. Upstream's full
attribution is retained for provenance; it lists optional assets and test corpora
that iCatalog does not ship. Embedded fonts, CMaps and colour profiles are used;
no third-party photographs or authoring-application artwork are included.
