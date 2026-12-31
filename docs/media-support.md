# Supported Media Formats

Use **Import** to scan a folder or **Update** to rescan it. iCatalog recognises
60 file extensions, including 24 for camera RAW. It ignores letter case
and checks the file contents when decoding. A recognised extension alone
does not guarantee a usable image. The scan results report skipped files.

- [Standard images](#standard-images) include JPEG, TIFF, HEIC and AVIF.
- [Creative documents](#creative-documents) often need a preview saved by the authoring app.
- [Camera RAW](#camera-raw) lists extensions by manufacturer.
- [XMP sidecars](#xmp-sidecars) can supply annotations alongside supported files.
- [Unsupported formats](#unsupported-formats) lists common examples.
- [iView MediaPro comparison](iview-formats.md) covers legacy formats and
  the planned import of catalogue entries with unavailable originals.

Grid thumbnails are JPEGs up to 256 pixels on the long edge. **Generate Previews**
creates JPEGs up to 1,920 pixels for offline viewing. A smaller saved image
stays at its original size. These operations leave the original files untouched.
[Contact sheets](development.md#export-a-contact-sheet-d254) reuse verified
stored previews and grid images. Export applies outstanding EXIF orientation
to older thumbnails and re-encodes pixels as JPEG for the PDF. It fits each
image without cropping and targets 300 dpi along the longer cell dimension,
limited by the available pixels.
The general input limit is 512 MiB. Some formats have
[lower limits](#dependency-and-resource-policy).

## Standard images

| Format | Extensions | How iCatalog obtains the image |
|---|---|---|
| JPEG | `.jpg` `.jpeg` | Decodes the image and applies EXIF orientation when available |
| PNG | `.png` | Decodes a still image |
| GIF | `.gif` | Uses a still frame |
| WebP | `.webp` | Uses a still frame |
| Windows bitmap | `.bmp` | Decodes the bitmap |
| TIFF | `.tif` `.tiff` | Treats the file as a raster image |
| HEIC / HEIF | `.heic` `.heif` | Uses a [linked thumbnail or primary still](#heic-and-avif-stills) |
| AVIF | `.avif` | Uses a [linked thumbnail or primary still](#heic-and-avif-stills) |

## Creative documents

iCatalog produces one image per document. It can use a saved thumbnail,
a composite that the original app made by merging layers, a rendered SVG
drawing or the first page of a PDF. It does not reconstruct layers. If a
document needs a saved image and none is usable, iCatalog skips it. A failed
update preserves the last good catalogue entry.

| Application or format | Extensions | Preview and limits |
|---|---|---|
| Scalable Vector Graphics | `.svg` | Static artwork rendered at the requested size with bundled fonts. See [SVG and Inkscape limitations](#svg-and-inkscape). |
| CorelDRAW | `.cdr` | [Saved drawing thumbnail](#coreldraw) in RIFF or ZIP documents |
| Macromedia FreeHand MX | `.fh11` | [Saved JPEG thumbnail](#freehand-mx) in the document’s IPTC records |
| Adobe Photoshop | `.psd` `.psb` | Saved JPEG thumbnail, then a merged RGB or greyscale composite. Supports 8, 16 and 32 bits with raw, RLE, ZIP or ZIP prediction compression. Other colour modes need a thumbnail. Declared placeholders are rejected. |
| Adobe Illustrator | `.ai` | Renders the first page of a PDF-compatible file. Older files need a saved TIFF or EPSI preview. |
| Adobe InDesign | `.indd` `.indt` | [Saved XMP JPEG](#indesign-documents-and-templates) from a document or template. No page rendering. |
| PDF | `.pdf` | Renders the first page on white with crop and rotation. No password support or embedded `/Thumb` extraction. |
| Encapsulated PostScript | `.eps` | Saved TIFF or EPSI preview. No PostScript execution. |
| Affinity Photo | `.afphoto` | Saved PNG preview |
| Affinity Designer | `.afdesign` | Saved PNG preview |
| Affinity Publisher | `.afpub` | Saved PNG preview |
| Affinity | `.af` | Saved PNG preview where recognised. Coverage varies by application generation. |
| Krita | `.kra` | Saved merged PNG, then a thumbnail |
| OpenRaster | `.ora` | Saved merged PNG, then a thumbnail |
| Clip Studio Paint | `.clip` | Saved `CanvasPreview` PNG from the embedded SQLite database. [Single-canvas v1 sample](clip-format.md) only. |
| Rebelle | `.reb` | Saved `canvas.png` and geometry from `artwork.xml`. [Rebelle 8.3.4, format 8](reb-format.md), with `units=1` and zero or absent safe boundary. |
| ArtRage Vitae | `.ptg` | Saved full-canvas PNG in the [observed Vitae layout](ptg-format.md). No thumbnail fallback. |
| Moko | `.moko` | Saved `preview.png` and dimensions from `manifest.json`. [Moko v1](moko-format.md), manifest version 25 and codec `native-half-v3`. |
| Procreate | `.procreate` | Saved QuickLook PNG and geometry from `Document.archive`. [Observed versions 1 and 2](procreate-format.md) with units 0 and orientations 1 and 4. |
| ProCraft | `.procraft` | Same QuickLook path as Procreate. [Tested with ProCraft 0.8.0](procreate-format.md). |
| PhotoCraft | `.pcraft` | Saved composite or thumbnail in a supported document version |
| VectorCraft | `.vectorcraft` | Saved composite or thumbnail, then a compatible PDF if present |
| EffectCraft | `.ecproj` | **Recognised and skipped.** The reader currently exposes no usable preview. |

PDF rendering can omit content. iCatalog rejects a render when the renderer
reports omissions or exceeded limits. For saved images with straight alpha,
iCatalog composites transparent pixels over white. Photoshop merged colour
planes already include their saved matte.

## Camera RAW

iCatalog looks for an embedded JPEG first. If no saved image decodes, it
tries basic sensor conversion with bilinear demosaicing, as-shot white balance
and sRGB output. Camera model, file variant and image size affect which path
works. The catalogue preview can differ from a camera or RAW editor's rendering.
iCatalog has no interactive RAW development controls.

The [optional camera samples](media-corpus.md#on-demand-camera-raw-samples)
include a Canon EOS D60 CRW with a 2,048 × 1,360 saved JPEG and a Canon EOS R
CR3 with three JPEGs. iCatalog uses the 6,720 × 4,480 JPEG in that CR3.
Both produce offline previews with a 1,920-pixel long edge (D251).
The Samsung SM-S901E DNG rotates clockwise for display. The Canon EOS 60D
and Sigma fp DNGs exercise sensor conversion without a saved JPEG (D252).
The OM-1 ORF supplies 5,220 × 3,912 original dimensions from its `IIRO`
directory, independent of the saved preview. The checks cover individual files.

The manufacturer names follow common [RAW file associations](https://github.com/exiftool/exiftool/blob/master/lib/Image/ExifTool.pm).
Several camera makers use DNG.

| Manufacturer or format | Extensions |
|---|---|
| Adobe Digital Negative | `.dng` |
| Canon | `.cr2` `.cr3` `.crw` |
| Epson | `.erf` |
| Fujifilm | `.raf` |
| Hasselblad | `.3fr` `.fff` |
| Kodak | `.dcr` `.kdc` |
| Leaf | `.mos` |
| Leica | `.rwl` |
| Mamiya | `.mef` |
| Minolta | `.mrw` |
| Nikon | `.nef` `.nrw` |
| Olympus | `.orf` |
| Panasonic | `.rw2` |
| Pentax | `.pef` |
| Samsung | `.srw` |
| Sony | `.arw` `.sr2` `.srf` |
| Generic RAW | `.raw` |

## XMP sidecars

Put a UTF-8 XMP file of up to 4 MiB beside the original before import.
For `photo.dng`, iCatalog looks for `photo.dng.xmp` first, then `photo.xmp`.
A RAW and JPEG with the same stem can share `photo.xmp`. Give either file
its own companion to override the shared one. The extension can use any
letter case. Sidecars never count as scanned assets, even when orphaned.

When Import or Update adds an asset, it reads the following fields from
the selected sidecar and fills missing values from embedded XMP (D253).

| Catalogue field | XMP property |
|---|---|
| Rating | `xmp:Rating` from 0 to 5. Zero explicitly means unrated. |
| Colour category | `xmp:Label` using the existing colour-name mapping |
| Caption | `dc:description`, preferring the `x-default` translation |
| Keywords | A nonempty `dc:subject` list replaces the embedded list |

For an existing asset, **Update** or **Refresh** records a changed sidecar
or removes its stored packet if the file is gone. Catalogue values stay
as you left them, including cleared ratings and keywords. A malformed,
oversized, linked or unreadable companion reports a metadata error. The
original can still import using embedded XMP. An existing asset keeps its
last good packet until a successful read or removal.

iCatalog reads sidecars without writing to them. When you move an individual
original, move its companion separately if you want to keep the association.

## Unsupported formats

Import counts these files as scanned and skips them as unsupported file types.

| Family | Extensions |
|---|---|
| Video | `.mp4` `.mov` `.avi` `.mkv` |
| Audio | `.mp3` `.wav` `.flac` |
| Compressed SVG | `.svgz` |
| JPEG XL, JPEG 2000, OpenEXR, Radiance HDR and Targa | `.jxl` `.jp2` `.j2k` `.exr` `.hdr` `.tga` |
| InDesign Markup and QuarkXPress | `.idml` `.qxp` |
| Word, Excel and PowerPoint | `.doc` `.docx` `.xls` `.xlsx` `.ppt` `.pptx` |
| Legacy catalogues | `.ivc` `.mpcatalog` |

## Metadata and original files

Source dimensions are stored only when the source supplies meaningful pixel
dimensions. PDF points and small embedded-preview dimensions are not substituted
for the original document's pixel dimensions. RAW preview colour information is
not attributed to the sensor data.

Import opens discovered originals under the selected directory, including
when it checks a detached asset for reattachment (D195). An alias of the
root is supported. A file or nested directory replaced by a link before
processing causes a per-file error. If the selected or recorded root
changes during Import, the command rolls back its catalogue changes.

## Vector graphics

### SVG and Inkscape

Drawings that use the supported features below can be saved as **Inkscape SVG**
(the default) or **Plain SVG**. You can keep Inkscape’s
[layer and editing metadata](https://wiki.inkscape.org/wiki/Inkscape_SVG_vs._plain_SVG).
Save as an uncompressed UTF-8 `.svg`. iCatalog skips compressed `.svgz` files.

iCatalog renders the original separately for the grid and for
Generate Previews. A small drawing can therefore produce a sharp 1,920-pixel
preview. The catalogue stores JPEGs and keeps the original SVG on disk.
Only explicit whole-pixel width and height values (unitless or `px`) supply
source dimensions. A `viewBox` alone gives the aspect ratio.

Static paths, shapes, gradients, transforms and text are supported. iCatalog
skips the **whole drawing** if it contains any of these unsupported features,
even in unused definitions.

- **Effects** including blur and drop shadows implemented as SVG filters,
  masks, patterns and markers such as arrowheads.
- **Images** linked from another file or embedded in the SVG.
- **Complex clones** such as a clone of a group or another clone. A local
  `use` reference can point to a single path or basic shape without children.
- **Complex clipping** including nested, stylesheet or object-relative clips.
  Use an explicit `clip-path` attribute and user coordinates.
- **Scripts and animation** such as `script`, `animate` and `animateTransform`.

**Fonts can change the appearance of a successful preview.** iCatalog uses
only Inter and JetBrains Mono. Other fonts may be substituted and some glyphs
may be missing. To preserve lettering, convert text to paths in a copy.
For drawings that rely on unsupported effects, export a PNG from Inkscape
and import that alongside your original. Empty or fully transparent SVGs
are skipped.

The SVG reader limits source text to 8 MiB, XML to 24 levels and 50,000
nodes, and text and stylesheets to 32 KiB each. It also limits repeated
shapes, gradient stops, inherited styles and CSS matching work. Intermediate
layers have a combined 192 MiB budget. External files are never loaded.

A synthetic SVG with Inkscape layer metadata, a gradient, a path and text
passed CLI import and preview generation. Files saved by Inkscape itself
still need verification.

### CorelDRAW

iCatalog reads the saved drawing thumbnail. RIFF drawings
can supply an uncompressed `DISP` bitmap. ZIP documents can supply
`previews/thumbnail.png` or `metadata/thumbnails/thumbnail.bmp`.
The thumbnail determines the aspect ratio and maximum preview resolution.
The document's pixel dimensions stay unknown. Drawings without a usable
thumbnail are skipped. The reader limits RIFF scans to 65,536 chunks, ZIP
packages to 4,096 members and saved images to 64 MiB and 24 million pixels.

The automated tests use synthetic RIFF and ZIP drawings. Real CorelDRAW
files still need verification.

### FreeHand MX

Import and Update recognise `.fh11` drawings with a saved JPEG in the
FreeHand MX IPTC wrapper. The grid and Generate Previews use the same
thumbnail, including any margins. A small thumbnail stays small, even
when the original artwork is scalable. Document pixel dimensions remain
unknown. The PNG export is useful for comparison and is never required
for import.

iCatalog skips files without a usable JPEG, older FreeHand versions and
unwrapped drawings. It does not render the vector objects. An unsuccessful
Update preserves the last good catalogue entry. See the
[sample comparison](media-corpus.md#freehand-mx) for the tested layout.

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
EXIF fields (D233), CRW and CR3 thumbnails and metadata (D251), and ORF
entries that may be missing original dimensions (D252).
Run **Generate Previews** to replace older stored previews.
Other formats stay on generator 3. Older thumbnails are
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

iCatalog uses craft-libs commit
[`249a41bd9306a1b34330ac94e596a1a8b881378a`](https://github.com/storytold/craft-libs/tree/249a41bd9306a1b34330ac94e596a1a8b881378a)
(2026-11-23, D105). Cargo.lock records the resolved dependencies.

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
earlier candidates for validation. The CR3 box parser confines JPEG walks
to individual `THMB`, `PRVW` and top-level `mdat` boxes. It recognises
the eight-byte prefix before `PRVW` in Canon's preview UUID. Up to 64
candidates compete by pixel area, then encoded length. The adapter tries
up to three in order so a decode failure can fall back to a smaller image.

For little-endian Canon CRW, iCatalog reads the JPEG in CIFF record
`0x2007` (up to 64 MiB). Each directory has a limit of 4,096 records.
Offsets are relative to the enclosing heap and the JPEG must end inside
its record. Fixed paths to ImageInfo and MakeModel supply original dimensions,
zero rotation and camera names when present. Other CIFF rotations remain
unverified. See the [CanonRaw tag tables](https://exiftool.org/TagNames.pdf#page=432).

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
