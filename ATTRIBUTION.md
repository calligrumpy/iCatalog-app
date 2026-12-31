# Third-party source attribution

iCatalog's legacy catalogue research remains clean-room. No iView, Expression
Media or Phase One source code or assets are included.

| Component | Origin | Licence | Local use |
|---|---|---|---|
| `ttf-parser` 0.25.1 | [crates.io](https://crates.io/crates/ttf-parser/0.25.1) | MIT OR Apache-2.0 | Read bundled JetBrains Mono glyphs and metrics for contact sheets (D254). |
| `base64` 0.22.1 | [crates.io](https://crates.io/crates/base64/0.22.1) | MIT OR Apache-2.0 | Decode InDesign JPEG data read with the existing `craft-xml` pin and encode synthetic test data (D237). |
| `resvg` and `usvg` 0.48.1 | [resvg](https://github.com/linebender/resvg) | MIT OR Apache-2.0 | Render the bundled iCatalog SVG (D234) and static SVG catalogue previews with bundled fonts (D247). |
| `embed-resource` 3.0.12 | [embed-resource](https://crates.io/crates/embed-resource/3.0.12) | MIT | Build helper for the Windows executable icon (D234). |
| `heifer`, `heifer-isobmff` and `heifer-hevc-dec` 1.11.0, `heifer-av1-dec` 1.10.0 and `heifer-core` 1.1.0 | [Heifer](https://github.com/HarpeLm/Heifer), [crates.io](https://crates.io/crates/heifer/1.11.0) | MIT OR Apache-2.0. iCatalog uses the [shared MIT licence](licenses/heifer/LICENSE-MIT) and retains the [HEVC decoder notice](licenses/heifer/NOTICE). | HEIC and AVIF thumbnail and preview decoding. |
| `rcgen` 0.13.2, `getrandom` 0.3.4 and `time` 0.3.55 | [rcgen](https://crates.io/crates/rcgen), [getrandom](https://crates.io/crates/getrandom), [time](https://crates.io/crates/time) | MIT OR Apache-2.0 | Optional private HTTPS certificate issuance, random sync token generation and validity dates (D226). |
| `tiny_http` 0.12.0 | [tiny-http/tiny-http](https://github.com/tiny-http/tiny-http), crates.io release 0.12.0 | MIT OR Apache-2.0; both licence texts retained in `vendor/tiny_http/` | Vendored HTTP server dependency, patched for bounded rejected-request handling and fallible Rustls TLS configuration. See [patch notes](vendor/tiny_http/ICATALOG-PATCH.md). |
| `renamore` 0.3.2 | [indianakernick/renamore](https://github.com/indianakernick/renamore), crates.io release 0.3.2 | MIT OR Apache-2.0 | Windows-only exclusive rename API for original media and folders (D146). |
| Craft media and GUI crates | [storytold/craft-libs](https://github.com/storytold/craft-libs/tree/249a41bd9306a1b34330ac94e596a1a8b881378a), exact revision `249a41bd9306a1b34330ac94e596a1a8b881378a` | MIT OR Apache-2.0; texts and upstream notices retained in `licenses/craft-libs/` | RAW preview/sensor decode and basic development, metadata/TIFF, PSD/KRA/ORA/Affinity/EPS/PDF/Craft document renditions; native docking/workspace components, widget palettes, toolbar fitting/overflow, icon buttons, section layout and queued pickers. See [coverage](docs/media-support.md). |
| Coordinated egui and winit forks | [storytold/egui](https://github.com/storytold/egui/tree/6d518fc799681571963842f95b55a6b68431b15a), [storytold/winit](https://github.com/storytold/winit/tree/a517b3846ee8457d84ee4975110bfda6797c44dc) | egui MIT OR Apache-2.0; winit Apache-2.0 | Root patches for the native egui 0.37 stack. Default/monochrome font notices are retained. |
| Patched Hayro and Vello PDF backends | craft-libs revision above, root Cargo patches | MIT OR Apache-2.0; retained backend notices | First-page CPU rasterization; embedded Foxit/PDFium fonts and Adobe CMaps use BSD notices, the CMYK profile is CC0. No Poppler/system PDF renderer. |
| Inter and JetBrains Mono fonts | [Pinned sources and SHA-256 hashes](licenses/ui-fonts/README.md); Inter and JetBrains Mono Project Authors | SIL OFL 1.1; copyright/licence texts retained in `licenses/ui-fonts/` | Contact sheets embed unmodified JetBrains Mono (D254). Unmodified fonts shared by SVG rendering (D247) and the desktop UI, with Inter regular body/buttons, Inter semibold headings and JetBrains Mono monospace (D119). Notices included in desktop/NAS/container packages. |
| Unicode/ICU data | `icu_locale_core` 2.3.0, through craft-i18n | Unicode License v3, retained | Shared UI locale support. |
| `craft-cdr` and `craft-svg` | Same exact craft-libs revision above | MIT OR Apache-2.0 under the retained Craft licence texts | CorelDRAW saved thumbnail extraction and bounded SVG XML preflight (D247). |
| `craft-sqlite` wire helpers | Same exact craft-libs revision above | MIT OR Apache-2.0; covered by the retained Craft licence texts | Bounded SQLite byte primitives for saved `.clip` canvas PNG extraction (D106); no SQL execution. |
| `craft-zip` and `craft-xml` | Same exact craft-libs revision above | MIT OR Apache-2.0; covered by the retained Craft licence texts | Bounded ZIP/XML reads for saved `.reb` canvas PNG extraction (D108); no layer rendering or external file access. |
| `craft-plist` | Same exact craft-libs revision above | MIT OR Apache-2.0; covered by the retained Craft licence texts and upstream attribution | Bounded binary property-list reading for Procreate/ProCraft document geometry; existing craft-zip reads the saved QuickLook PNG (D111). No application code copied. |

D232 test fixtures in `crates/icatalog-engine/tests/heif/` and
`crates/icatalog-media/tests/heif/` use original public-domain patterns of
red and blue halves and alternating transparent and opaque columns (white
or red and blue). The small files were encoded once with heif-enc
1.23.4. Builds and tests need no external encoder.

D174 uses the same `craft-zip` pin and generated Rust fixtures. The supplied
Moko document and export stay in the optional sample corpus. See
[Moko evidence](docs/moko-format.md).

D111 normal tests generate original binary plist/ZIP/PNG fixtures. Only the
owner-authorized ProCraft examples belong in the optional corpus; the private
third-party Procreate document, reference image and extracted artwork are excluded.

D108 fixtures in `crates/icatalog-media/tests/documents/reb.rs` and `crates/icatalog-engine/tests/document_import/reb.rs` generate original synthetic pixels/XML/ZIP bytes under this repository’s MIT licence. The supplied REB/export pair stays in the optional sample corpus with unresolved provenance/licensing; see [REB evidence](docs/reb-format.md).

D106 test images and database fixtures in `crates/icatalog-media/tests/documents/clip.rs` and
`crates/icatalog-engine/tests/document_import/clip.rs` are generated in Rust from original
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
