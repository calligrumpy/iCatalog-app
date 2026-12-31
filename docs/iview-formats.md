# iView MediaPro format coverage

**iCatalog cannot import an `.ivc` catalogue yet.** The goal is to keep
every valid entry, including those with an offline original, an unknown
type or no usable thumbnail. Opening the original and reproducing iView's
preview or playback are separate parts of compatibility.

See [Making iView MediaPro samples](iview-samples.md) for tested generation
commands, native application recipes and an offline catalogue checklist.

## What iView could catalogue

The baseline is the Mac and Windows import lists in the
[MediaPro 3 manual](https://manualzz.com/doc/31481202/iview-3-mediapro-user-manual)
(pp. 12, 39–43, 145–146 and 149), cross-checked against Appendix B in
[MediaPro 2.6](https://manualzilla.com/doc/5663285/iview-mediapro-2.6-manual)
and [MediaPro 2](https://manualzz.com/doc/6582300/iview-2-mediapro-user-manual).
These cover over 100 formats. Some needed QuickTime, OS support or plug-ins.
Some provided only a saved preview. Users could also register arbitrary types
for cataloguing with a generic icon. No fixed list covers every catalogue.

The tables compare those families with today's [folder import](media-support.md).
The [scanner](../crates/icatalog-engine/src/commands/scan.rs) checks
[extensions](../crates/icatalog-media/src/extensions.rs) before the
[media reader](../crates/icatalog-media/src/prepare.rs) checks the contents.
The manuals mix extensions and classic Mac type codes. Counting those codes
as extensions would inflate the comparison.

## Where iCatalog already has a reader

| iView family | What works today | Gaps to check or close |
|---|---|---|
| JPEG, PNG, BMP, TIFF | Still images with the [listed suffixes](media-support.md#standard-images) | Other names such as `.jpe`, `.dib` and `.fax`, extensionless Mac files and historical variants |
| GIF | Still frame | Animation |
| Camera RAW | The RAW reader recognises CRW, CR2, DNG, RAF, DCR, MOS, RAW, MRW, NEF, ORF, PEF and SRF | Sigma X3F and Sinar/Mamiya STI are missing. Canon RAW stored as TIF goes through the raster path. Test by camera and variant. iCatalog reads [XMP sidecars](media-support.md#xmp-sidecars) on import. |
| Photoshop | PSD thumbnail or supported composite | Layer browsing and colour modes without a usable composite or thumbnail |
| PDF, Illustrator, EPS | First PDF page, PDF-compatible AI or saved TIFF/EPSI preview | Multi-page viewing, Illustrator bitmap PICT previews, older files without previews and standalone PostScript |
| InDesign | Saved XMP JPEG | Bitmap PICT thumbnails in InDesign 2.0 and CS, documents without usable saved images |
| CorelDRAW | Saved RIFF or ZIP thumbnail | Real-version testing and drawings without saved thumbnails |
| FreeHand | MX `.fh11` with a specific saved JPEG | Earlier versions including FH5–FH9 and FHX, bitmap PICT previews, other wrappers and missing thumbnails |

## Where folder import has no reader

| Family | Missing iView coverage |
|---|---|
| Still images | PICT, JPEG 2000, Targa, SGI, FlashPix, Kodak Photo CD, QuickTime Image, Alias Pix, Seattle FilmWorks, MacPaint, Mac and Windows icons, startup screens and picture clippings |
| Specialist images | Painter RIFF, Live Picture, Genuine Fractals, GE Medical CRI, JacqCAD, Photo Mechanic/AP and AppleWorks paint files |
| Drawing and 3D | Canvas, PowerCADD, AppleWorks drawings, WMF, EMF and 3D Studio |
| Publishing and office | QuarkXPress, PageMaker, MultiAd Creator, legacy Word, Excel and PowerPoint documents and templates, WordPerfect and AppleWorks documents |
| Text and web | Plain text, text clippings, RTF/RTFD, HTML, MHT, web archives, XML, ASP and PHP |
| Fonts | TrueType, collections, OpenType and classic Mac font suitcases |
| Audio and music | AIFF/AIFC, WAV/BWF, MP3, MPEG-4 audio, AAC/ADTS, WMA, AU/µ-law, CAF, AMR, GSM, CD audio, Sound Designer II, Mac system sounds, MIDI and karaoke |
| Movies | QuickTime including QTVR, AVI/DivX, MPEG-1/2/4, M4V, DV, VOB, 3GPP/3GPP2, AMC, Windows Media/ASF, OGM and Electric Image movies |
| Animation and interactive media | Autodesk Animator, Flash and Quartz Composer |
| Custom importers | User-defined types such as the manuals' FileMaker example |

These are import targets. File extensions alone cannot establish codec,
camera, font or document-version coverage. The comparison excludes export
formats and additions specific to Expression Media or Phase One.

## Proposed checks for legacy import

1. **Preserve records offline.** Import a mixed catalogue with originals
   disconnected. Account for each item without filtering on the folder
   scanner's extension list. Check raw names and paths, type codes, annotations,
   grouping and order. Report any unmapped data. Never resolve a file using
   a lossy path or treat a type code as proof of content.
2. **Recover saved images.** Validate embedded JPEGs and decode classic
   PICT pixmaps. Show a fallback icon if an image is absent or unusable.
   Test a non-image record, a custom type and a damaged thumbnail alongside
   a good one. Check for a user-selected movie frame before rebuilding
   a thumbnail. Test standalone PICT files and PICT previews inside
   design documents separately from thumbnails stored in the catalogue.
3. **Check originals independently.** Reconnect known files and test
   metadata, thumbnail regeneration, viewing and playback against the
   relevant iView behaviour. Preserve existing annotations and the last
   good thumbnail if the original cannot be decoded.

The standalone [parser](../ivc-file-research/docs/ivc-format.md) exposes
item fields, PICT data and optional JPEG bytes. Path decoding is lossy and
folder mapping and classic pixmap decoding remain open. Running its `dump`
example over the [16 sample catalogues](../ivc-file-research/crates/ivc/tests/samples.rs)
found eight populated catalogues with 27 items (20 GIF, six JPEG, one TIFF).
Of those, 22 have embedded JPEGs and five use classic PICT pixmaps. These
samples leave all other media families and custom types unverified.
