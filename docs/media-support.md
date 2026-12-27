# Media previews and craft-libs (D105)

iCatalog uses craft-libs commit
[`249a41bd9306a1b34330ac94e596a1a8b881378a`](https://github.com/storytold/craft-libs/tree/249a41bd9306a1b34330ac94e596a1a8b881378a)
(2026-11-23). This is an exact source revision, not the unreleased `v0.1.0`
tag advertised in upstream documentation. Cargo.lock records the resolved graph.

Import, Update and Generate Previews share the same `icatalog-media` adapter.
Saved images are preferred; supported formats can fall back to a basic conversion.
The result is an oriented JPEG: at most 256 pixels for grid thumbnails or 1920
pixels for stored previews, without upscaling saved raster images. New document
previews composite straight-alpha saved images over white; PSD merged colour
planes already carry their saved matte. Original files are never modified. There
are no RAW editing controls or development recipes.

| Family | Available path | Limits of coverage |
|---|---|---|
| JPEG, PNG, GIF, WebP, BMP, TIFF | Existing raster decode and EXIF orientation | TIFF remains a raster unless the catalogued extension identifies RAW |
| HEIC, HEIF, AVIF | [Embedded thumbnail or primary image](#heic-and-avif-stills), metadata and stored JPEG preview | Still images only. Skip files without usable pixels |
| Camera RAW | Existing embedded-JPEG locator, then craft-raw preview extraction; sensor decode, bilinear demosaic, as-shot white balance and basic sRGB conversion if neither image decodes | Camera/container support depends on the pinned decoder; unsupported, oversized or damaged files are skipped. This is a catalogue rendition, not an authoring application's developed image |
| Photoshop PSD/PSB | Saved JPEG thumbnail resource; otherwise the saved merged RGB/grayscale composite (8/16/32-bit, raw/RLE/ZIP/ZIP-prediction compression) | No layer compositor; other colour modes need a usable saved thumbnail. Declared placeholder composites are rejected |
| Krita / OpenRaster | Saved merged PNG, then saved thumbnail | No layer rendering; a saved image must exist |
| Clip Studio Paint `.clip` | Saved `CanvasPreview` PNG from the embedded SQLite database (D106) | Validated with one supplied v1 file; single canvas, observed schema/type/unit only. No layer rendering or animation selection; [format evidence and limits](clip-format.md) |
| Rebelle `.reb` | Saved root `canvas.png` with canvas geometry from `artwork.xml` (D108) | One supplied 8.3.4/format-8 file validated; units 1, zero/absent safe boundary only. No layer rendering; [evidence and limits](reb-format.md) |
| ArtRage Vitae `.ptg` | Saved full-canvas PNG from the observed chunk container (D110) | One supplied Vitae file validated; exact observed producer/header and full-canvas geometry only. No layer rendering or thumbnail fallback; [evidence and limits](ptg-format.md) |
| Moko `.moko` | Saved root `preview.png` and canvas dimensions from `manifest.json` (D174) | One v1 sample validated with manifest version 25 and codec `native-half-v3`. No layer rendering. [Evidence and limits](moko-format.md) |
| Procreate `.procreate` / ProCraft `.procraft` | Saved `QuickLook/Thumbnail.png` with displayed canvas geometry from `Document.archive` (D111) | One private real Procreate document and two owner-authorized ProCraft 0.8.0 saves validated; observed document versions 1/2, units 0 and orientations 1/4 only. No layer rendering; [evidence and limits](procreate-format.md) |
| Affinity `.afphoto`, `.afdesign`, `.afpub`, `.af` | Saved PNG preview recognized by craft-affinity | No layer rendering; acceptance of an extension does not establish coverage of every application generation. Source canvas dimensions remain unknown |
| PDF / PDF-compatible Illustrator | First-page render, including page crop/rotation, onto white | No embedded `/Thumb` extraction yet. Password-protected documents are unsupported. Reported omitted/budget-limited content rejects the result; unreported fidelity loss remains possible |
| EPS / older Illustrator | Saved TIFF or EPSI preview | No PostScript execution; source canvas dimensions remain unknown |
| InDesign `.indd` / `.indt` | [Saved XMP JPEG](#indesign-documents-and-templates) (D237) | One image per document. Requires a usable saved preview. No IDML or page rendering. |
| PhotoCraft / VectorCraft | Saved composite or thumbnail; VectorCraft saved compatible PDF as fallback | Supported upstream envelope versions only; no document/layer renderer |
| EffectCraft | Envelope recognized, but no usable rendition is currently exposed | Skipped; no animation renderer |

Source dimensions are stored only when the source supplies meaningful pixel
dimensions. PDF points and small embedded-preview dimensions are not substituted
for the original document's pixel dimensions. RAW preview colour information is
not attributed to the sensor data. Existing XMP seeding remains first-ingest-only;
Update preserves ratings, labels, keywords and other user annotations.

Import opens discovered originals under the selected directory, including
when it checks a detached asset for reattachment (D195). An alias of the
root is supported. A file or nested directory replaced by a link before
processing causes a per-file error. If the selected or recorded root
changes during Import, the command rolls back its catalogue changes.

## InDesign documents and templates

Import, Update, Refresh and Generate Previews use the first usable saved
JPEG in `xmp:Thumbnails`, then try `xmp:PageInfo`. The same image supplies
the grid and the offline preview. The JPEG determines the aspect ratio.
Page dimensions remain unknown. This reader uses XMP for pixels only and
does not seed annotations or retain the packet in the catalogue.

Following [Adobe XMP Part 3, pages 38–42](https://dl.photoprism.app/pdf/specifications/20080101-Adobe_XMP_Specification_Part_3.pdf#page=38),
the reader selects the current master page and checks up to 4,096 contiguous
objects. It skips the paged database, which can hold old copies. The packet
length must match the framed payload in either byte order. XML is limited to
16 MiB and 32 levels. Each property gets up to four candidates, with at most
4 MiB of encoded text per [thumbnail](https://developer.adobe.com/xmp/docs/xmp-namespaces/xmp-data-types/thumbnails/).
The JPEG reader limits each edge to 1,920 pixels and allocation to 64 MiB.

The [CC0 fixtures in the upstream manifest](https://github.com/storytold/indd-utils/blob/main/tests/fixtures/manifest.json)
were checked locally. The InDesign 20.3 mini-zine supplied a 512 × 396 JPEG
in PageInfo despite declaring a 512 × 512 box. Its grid image was 256 × 198.
The InDesign 3.0 flyer had no supported XMP preview and was skipped.
Template and multi-page coverage is synthetic. The samples stay outside Git.

The owner-supplied InDesign 21.0 document also passed CLI import, preview
generation, cache reuse and offline viewing. Its first PageInfo JPEG measured
362 × 512 and produced a 181 × 256 grid image. The 612 × 859 PNG export
showed the same layout with a different red. A sample inside the band was
RGB (186, 56, 40) in the embedded JPEG and both catalogue images, and
(205, 23, 25) in the export. The [pinned corpus](media-corpus.md#verification)
records this as a manual comparison.

## HEIC and AVIF stills

Import, Update and Refresh accept `.heic`, `.heif` and `.avif` regardless of case
(D232). The primary image determines the catalogue format, `heic` or `avif`.
Use these values in Smart Collection format rules. A JPEG named `photo.heic`
still imports as `jpeg`.

For the grid, iCatalog first tries a single linked HEVC or AV1 thumbnail
whose displayed aspect matches the primary and whose long edge reaches the
requested size. Otherwise it decodes the primary image, including tiled grids.
Generate Previews prefers the primary at up to 1920 pixels. Both paths can
fall back to the linked thumbnail at its own resolution. A file with no
usable pixels is skipped. A failed replacement preserves the previous asset.
Run **Update** to replace grid labels from the early development build.

The reader follows primary image properties for dimensions, integer clean
aperture, rotation, mirroring and embedded ICC profiles. Container transforms
take precedence over EXIF orientation. Heifer applies the crop and transforms
during decoding. It attempts sRGB conversion and falls back to the coded
colours when conversion is unsupported. Before resizing, iCatalog composites
transparent pixels over white so hidden colours cannot darken edges. It
decodes large transparent grids in horizontal strips. Movie tracks and
sequence brands are excluded.
See the [AVIF specification](https://aomediacodec.github.io/av1-avif/) and
[HEIF grid examples](https://github.com/nokiatech/heif/wiki/II.-HEIF-Writer-Executable-and-Configuration-Examples).

In conventional files the reader limits each box list and the item table to
8,192 entries, with 32,768 extents and 32,768 image and metadata references.
It reads only local data. A zero or omitted extent length runs to the end of
the file for file offsets, or the end of `idat` for offsets within that box.
File extents must fit entirely inside one `mdat`. The same checks cover
linked alpha masks and their tiles. Invalid mask locations disqualify the
affected image. A bad thumbnail mask still permits primary decoding.
EXIF can retain the JPEG `Exif\0\0` prefix at the indicated TIFF offset.

Compact `mif3` stills store the image, properties and metadata together in
one `mini` box. Heifer unpacks this layout but skips compact files with gain
maps. Both layouts support up to 4 MiB each of uncompressed EXIF and UTF-8
RDF XMP. Bad optional payloads can leave metadata unavailable while retaining
a valid still.

[Heifer 1.11.0](https://crates.io/crates/heifer/1.11.0) runs with one decoding
thread and a 192 MiB pixel buffer budget. Codec scratch space is additional.
The limits are 4 million pixels for embedded thumbnails, 24 million for
single images or individual tiles and 64 million for streamed grid canvases.
The workspace tests use synthetic opaque and transparent images. Local CLI checks also
covered compact HEIC and AVIF files and an Apple-encoded tiled HEIC. Broader
camera libraries and browser builds remain unqualified.

## Existing catalogues

Run **Update** on the machine with access to originals. Generator 4 renews
HEIC and AVIF thumbnails and metadata from earlier builds, including missed
EXIF fields. Other formats stay on generator 3 (D233). Older thumbnails are
rebuilt even when file size, time and content hash are unchanged.
**Update** and **Refresh** also check the stored JPEG before
reuse (D200). Missing, oversized (over 8 MiB), incomplete or undecodable grid
images and mismatched dimensions trigger a rebuild. A valid thumbnail and
unchanged source can still skip decoding the original. Asset identities and
user annotations survive. Failed decoding of the original preserves the last
good asset metadata and thumbnail.

### Preview cache checks

Opening an original, refreshing an asset and generating a new preview require
an absolute local path without unresolved legacy path bytes (D199). Generate
also needs a stored content hash. For an unambiguous path without a hash,
run **Refresh** first. Existing verified previews remain available offline.

**Update** excludes ambiguous rows when choosing folders and checking for
missing originals. If **Import** or **Update** encounters a file matching
such a row by its display path, it reports `skipped: ambiguous catalogue path`
and leaves the row untouched.

Run **Generate Previews** separately to refresh stored previews. Generate
compares the recorded source hash with the asset's catalogue hash and checks
the `preview_generator/jpeg` marker in `metadata_raw` against
`<generator-version>:<preview-hash>`. It verifies the cached bytes against
their SHA-256 hash and checks the JPEG header against the stored dimensions.

A cache hit skips reading the original and decoding the full JPEG. The viewer
can therefore report a pixel decoding failure even after Generate counted the
preview as cached. A missing or stale marker, missing bytes, a failed checksum
or an invalid header triggers a rebuild attempt. The original must be readable
and match its recorded hash. If it has changed, run Update first.

Replicas receive stored thumbnails and preview references through sync. They
can fetch external previews explicitly. Generate previews on the server or
in a standalone catalogue.

## Dependency and resource policy

Only `icatalog-media` depends on the Craft media crates. The desktop uses
`craft-ui` icon buttons and section layout, plus `craft-dialogs` queued native
pickers. All catalogue actions still dispatch commands. The UI and test tools
use egui 0.37 with the coordinated egui/winit revisions in root Cargo.toml.
Optional Craft system-font discovery and upstream downloaded font assets are
disabled; egui bundled monochrome glyphs retain rating stars and the native font
fallback remains available.

PDF uses the same pinned hayro, hayro-syntax, hayro-interpret, hayro-jbig2,
hayro-cmap, hayro-postscript, vello_common and vello_cpu sources as upstream's
tested workspace. Consumer root patches are essential: dependency manifests do
not propagate their own workspace patches. Licensing and bundled font/profile
notices are retained in [the notice bundle](../licenses/craft-libs/README.md)
and included in release packages and container images.

REB uses bounded Craft ZIP/XML reads: 1 MiB XML, 64 MiB saved PNG, 10,000 ZIP entries and 24 million preview pixels; see [REB limits](reb-format.md).

Procreate/ProCraft use bounded Craft ZIP/plist reads: 4 MiB metadata, 64 MiB saved
PNG, 10,000 ZIP entries and 24 million preview pixels; see [Procreate limits](procreate-format.md).

Moko shares these ZIP and PNG limits and caps its JSON manifest at 1 MiB.

For RAW embedded previews, the fallback JPEG search advances through the input
once. All attempted segment walks share up to two marker, fill-byte or entropy
loop iterations per input byte (D204). Exhaustion stops the search and keeps
earlier candidates for validation. The CR3 box parser confines each declared
preview walk to its box.

The adapter caps source bytes at 512 MiB. PDF/Craft documents have a stricter
64 MiB input cap; Craft JSON is capped at 16 MiB, entries at 32 MiB, total decoded
data per read at 64 MiB, nesting at 64 and listed items at 100,000. RAW sensor
decode and PSD composite work are limited to 24 million samples/pixels; PSD
decoded channels are capped at 96 MiB. KRA/ORA saved-image entries have a 64 MiB cap. Raster decode also uses image allocation
limits. PDF limits ordinary decoded streams to 8 MiB, image expansion to 96 MiB,
individual images to 24 million pixels, and coverage/JBIG2 work to 16 million.
Before rendering, PDF resource preflight caps reachable objects at 4,096, nesting
at 32, font references at 16, individual font programs at 8 MiB and visited font
program bytes at 32 MiB. The reference cap also bounds repeated retained copies
of a shared font program (at most 16 × 8 MiB of program copies, plus parser/font structures);
the 32 MiB figure is not a total cache-memory cap. It follows parent/page
references conservatively, so related pages can cause an otherwise simple first
page to exceed the budget. Native escaped
decoder panics become normal per-file failures.

These are component limits, not process memory isolation or a total execution
deadline. Upstream PDF parsing/rendering has additional internal budgets and can
omit content without a diagnostic. High-resolution RAWs without a reduced decode
path may exceed the budget and need an embedded preview. A failed conversion does
not certify that the source is corrupt or unsupported by its authoring app.

Tests use generated synthetic documents: extraction preference, missing/damaged
preview fallbacks, RAW conversion, orientation, truncation/oversized inputs,
annotation-preserving Update, cache invalidation and offline stored-preview use.
Real-camera and application-version coverage remains to be expanded. D121
passed native Linux x86-64/ARM64 musl build and synthetic media test suites,
plus container lifecycle tests with generated media. Representative RAW-library
benchmarks and browser runtime qualification remain open; RAW's Rayon use needs
particular browser review. This does not establish wasm support.
