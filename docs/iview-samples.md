# Making iView MediaPro samples

For each [format in the comparison](iview-formats.md), try to collect the
**original**, an **independent reference** and a **small iView catalogue**
that contains it. You can make the first two without iView. A file that
iView lists with a generic icon is useful evidence too.

**Start with `task samples:generate -- starter`** at the iCatalog repo
root on macOS. This builds a five-file ZIP for a first iView session.
The JPEG, PICT, QuickTime movie, WAV and Word document are enough to test
a mixed catalogue. Record rejections too.

- [Generate synthetic samples](#generate-synthetic-samples)
- [Try a Windows VM](#try-a-windows-vm)
- [Plan UTM automation](#plan-utm-automation)
- [Make native and specialist files](#make-native-and-specialist-files)
- [Save a test catalogue in iView](#save-a-test-catalogue-in-iview)
- [Check and hand off a case](#check-and-hand-off-a-case)

## Generate synthetic samples

```sh
task samples:list
task samples:generate
task samples:generate -- portable
task samples:generate -- audio video
task samples:generate -- jpg pict noise.wav motion.mov
task samples:generate -- eps
task test:samples
```

Each generate command creates a separate, ignored `target/iview-…/` folder.
The default is all 47 entries on macOS and the 42 portable recipes elsewhere.
Use `all` to request every writer explicitly. `starter` includes a DOC and
needs macOS. Selectors can also be groups, extensions without the dot or
exact filenames. They are case-insensitive and overlapping selections run
once. For example, `eps` selects both drawings and `saved-preview.eps` selects
just one. Pass the same selectors to `samples:list` to see the writers.

| Group | Samples | Requirements |
|---|---|---|
| `images` | JPEG, PNG, BMP, TIFF, GIF still and animation, Targa, SGI, PSD, EPS with and without a preview, PS, Photo CD, PICT, ICO, JP2, ICNS and PDF | ImageMagick 7 (`magick`), FFmpeg for JP2 and macOS `sips` for ICNS and PDF |
| `text` | TXT, XML, HTML, ASP, PHP, RTF, RTFD and DOC | The first five use Rust alone. The last three use macOS `textutil`. |
| `audio` | WAV, broadcast WAV, AIFF, AIFC, CAF, AU, MP3, M4A, AAC and WMA | FFmpeg including `libmp3lame` |
| `video` | MOV, AVI, MP4, M4V, MPEG, VOB, WMV, 3GP, 3G2, DV and SWF | FFmpeg |

Only selected writers run. A missing tool or failed conversion ends the run
without publishing a partial set. Check `magick -list format`, `ffmpeg -encoders`
and `ffmpeg -muxers` if a writer is missing. Some ImageMagick installations
disable PostScript output. Select other formats individually if necessary.
See the [Rust recipes](../crates/icatalog-media/examples/iview_samples/generate.rs),
[ImageMagick formats](https://imagemagick.org/formats/) and
[FFmpeg test sources](https://ffmpeg.org/ffmpeg-filters.html).

### What to copy

Copy `iview-samples.zip` to the test machine before cleaning the build.
It contains the following files and directories.

- `originals/` holds just the selected items. Import only this folder.
  Keep the RTFD package together. Windows may show it as a directory.
- `reference/` holds any source cards, decoded PICT comparison or
  one-second movie frame needed for these cases.
- `SHA256SUMS` covers the original and reference files for this run.
  Writers can embed timestamps, so hashes can change between runs.
- `cases.tsv` lists the writer and has columns for recording iView results.

The local working folder also has an empty `catalogues/` directory for
returned catalogues. The generator never writes to either sample repository.
`task test:samples` runs in a temporary directory and also checks the
current readers at grid and preview sizes. Normal CI tests selection,
isolation, hashes and packaging without external tools.

### Interpreting the fixtures

The 320 × 200 card has a red rectangle at top left and a navy circle at
bottom right. The GIF flips horizontally every half second. The 160 × 100
PICT is a standalone image. The PCD is padded to 768 × 512. Only
`saved-preview.eps` should contain an EPSI preview. ASP and PHP contain
static HTML for filename tests. Audio is two seconds of quiet seeded noise.
Movies are silent moving patterns. The DIVX-tagged AVI uses MPEG-4 Part 2
and the SWF contains video only. FFmpeg decodes each of its outputs as a
check. Use native saves to test authoring application behaviour.

## Try a Windows VM

For an Apple Silicon Mac, a first experiment is an offline UTM guest with
32-bit Windows XP and iView MediaPro 3. Use licensed installation media.
[UTM's QEMU guide](https://docs.getutm.app/settings-qemu/system/) describes
x86 emulation and the older i440FX PC model. The
[MediaPro 3 manual](https://manualzz.com/doc/31481202/iview-3-mediapro-user-manual)
lists Windows XP and covers QuickTime requirements. Record the versions
actually installed. This configuration still needs testing.

1. Keep a clean snapshot and transfer a copy of the starter ZIP. Extract the
   files to a short path such as `C:\IVTEST`. For the offline check, put the
   originals on a separate ejectable volume and the catalogue on the guest disk.
2. Complete the [catalogue checks](#save-a-test-catalogue-in-iview) before
   installing more applications. Record the results in `cases.tsv`.
3. Add one authoring suite at a time. Start with native DOC, XLS and PPT,
   then try older FreeHand, CorelDRAW, Adobe and QuarkXPress versions.
   Compare saved previews with the synthetic controls. Use a Mac environment
   for Finder types, resource forks and classic Mac-only applications.

## Plan UTM automation

**Proposed.** The sample generator works on the Mac. We inspected the
scripting dictionary in UTM 5.0.9, but have yet to test a Windows guest.
iCatalog has no `vm:*` tasks. The first goal is to bring back a readable
`mixed.ivc` and a completed `cases.tsv` for the five starter files.

| Operation | Interface | What to verify |
|---|---|---|
| Identify, start, stop and snapshot the test VM | [UTM command line](https://docs.getutm.app/scripting/scripting/) | Match the VM UUID and check its state before acting. Record the clean snapshot ID. |
| Transfer files and run guest commands | `utmctl file push`, `file pull` and `exec` | These require the QEMU guest agent. Install the [Windows Guest Tools](https://docs.getutm.app/guest-support/windows/) for 32-bit XP and test a file round trip. |
| Operate the visible iView desktop | [UTM Input Automation Suite](https://docs.getutm.app/scripting/reference/) | Test screen capture, keyboard input and mouse clicks separately. These use the VM display and input devices and can be tried before the agent is available. |

On the Mac, check the installed version and identify the dedicated test
guest. Replace the placeholder with its UUID from the list.

```sh
utmctl version
utmctl list
vm='REPLACE-WITH-TEST-VM-UUID'
utmctl status "$vm"
utmctl snapshot list "$vm" --json
```

### First trial

1. Run `task samples:generate -- starter` on the host. Keep the printed
   working path. Boot the guest and wait for the logged-in Windows desktop.
2. Transfer the ZIP. If the agent is unavailable, use a removable disk
   image with a copy of the ZIP. Test that a file can also be copied back
   to a fresh host path before spending time on the catalogue.
3. Open iView in the interactive session. Confirm the expected window before
   sending input. Follow the [catalogue checks](#save-a-test-catalogue-in-iview)
   using just the starter files. Log rejected items too. On an unexpected
   dialog or timeout, stop sending input and record the last confirmed step.
4. Close the catalogue and copy `mixed.ivc` and the completed `cases.tsv`
   into this run's empty `$work/catalogues/` on the Mac.
   [Inspect the returned catalogue](#check-and-hand-off-a-case)
   and compare accepted items, order and thumbnail flags with the sheet.
   Keep any parsing failure for investigation. Review paths and metadata
   before sharing.
5. Verify and preserve the host copies **before restoring any snapshot**.
   A restore replaces guest state and can erase the only copy of a result.
   Repeat the starter run from the same baseline before automating a batch.

## Make native and specialist files

Start with a 320 × 200 white canvas. Draw an 80 × 40 red block in the upper
left and a navy circle centred at (240, 145) with radius 30. Save the native
document, close and reopen it, then export a PNG from the authoring app.
For two pages or layers, put a different shape on each. If the app offers a
preview setting, save two independent copies with it on and off. Change one
setting at a time. Record the exact application, version, OS and save options.

### Photography and graphics

For existing camera files start with the [on-demand RAW cache](media-corpus.md#on-demand-camera-raw-samples).
Keep those downloads outside both repositories. Use the camera recipe below
for missing formats, variants and paired JPEGs.

| Target | How to make the case |
|---|---|
| JPEG, BMP, TIFF, PNG, GIF and Mac names | Save RGB and indexed variants where offered. Try JPEG with a real `.jpe` alias, a DIB writer for `.dib` and fax-compressed bilevel TIFF. On a classic Mac save a copy without an extension and record its Finder type and creator. Keep aliases in separate runs to avoid content deduplication. |
| Camera RAW | Photograph the test card with the matching camera in RAW + JPEG. Use a blank background, disable location tagging and check embedded owner and serial fields. Retain the untouched RAW and matching camera JPEG. Seek CRW, CR2, Canon RAW TIF, RAF, DCR, MOS, Leica/Panasonic RAW, MRW, NEF, ORF, PEF, SRF, Sigma X3F and Sinar/Mamiya STI individually. |
| DNG and XMP | Keep a native camera DNG if available. Also [convert a supported RAW to DNG](https://helpx.adobe.com/camera-raw/desktop/dng-and-file-formats/adobe-dng-converter.html) and record compatibility and preview size. In a RAW editor set a keyword on a copy and save a same-stem XMP sidecar. Test with and without the sidecar. |
| Photoshop, Illustrator, EPS and PDF | Save a layered PSD with and without a merged composite where possible. Toggle PDF compatibility for AI. Choose TIFF, PICT or no EPS preview where offered. Make a two-page PDF and export each page separately. |
| FreeHand and CorelDRAW | Save in each available native version, including FH5–9, FHX and MX. In MX vary the FreeHand JPEG, Portfolio and bitmap PICT preview settings individually. For CDR record the save version and thumbnail setting. Seek both RIFF and ZIP files. |
| Painter, Canvas, PowerCADD and AppleWorks | Draw the shapes with native tools. Save Painter RIFF, Canvas CNV/CVX and PowerCADD drawings. In AppleWorks create separate paint, drawing and word-processing documents. |
| WMF, EMF and 3DS | Export the selected shapes from a drawing app offering each Windows metafile type. Export two coloured objects from a 3D editor with a 3D Studio exporter. Keep a render from a recorded viewpoint. |
| Classic Mac graphics | Paint the pattern in MacPaint using black and white. Use a classic Mac editor for a startup screen and an icon editor for an icon resource. Drag selected text and a selected picture to the desktop in a compatible Mac app to make separate clippings. Preserve resource forks and Finder information using a Mac disk image. |
| FlashPix, Alias Pix, Genuine Fractals and Live Picture | Use an exporter explicitly offering FPX, Alias PIX, STN or FIT2 respectively. For plug-ins record both host and plug-in versions. Reopen the file with a second reader if possible. |
| Seattle FilmWorks, GE Medical CRI, JacqCAD and Photo Mechanic/AP | Request a synthetic test scan, medical phantom, simple weave pattern or test image from someone with the original system. For Photo Mechanic/AP record the actual type code, including `DCBa` when present. Never use patient or personal material. |

### Publishing, text and fonts

| Target | How to make the case |
|---|---|
| InDesign, QuarkXPress, PageMaker and MultiAd Creator | Create a two-page layout with native shapes and no linked files. Save in the target version. For InDesign compare 2.0/CS bitmap previews with CS2 saved document previews. Include a template where offered. For Quark seek an actual QXD. |
| Office and WordPerfect | Use one paragraph, a 2 × 2 table of numbers and two slides. Save binary DOC, XLS and PPT, plus DOT, XLT and POT templates if available. [LibreOffice Save As](https://help.libreoffice.org/latest/en-US/text/shared/guide/ms_user.html) can supply comparison files. Record the writer. Save WPD from WordPerfect. |
| Web archives | Open the local HTML in a browser that can save a web archive. Save MHT and a Mac web archive using their respective writers. Repeat with the card linked locally. Reopen offline and check for the embedded image. |
| Fonts | Draw an original geometric glyph in a blank font with a unique family name. Use [FontForge](https://fontforge.org/docs/ui/dialogs/generate.html) to generate TTF and OTF. Use a collection writer for a two-face TTC and a Mac font tool for a suitcase. Keep a specimen image. Avoid redistributing installed fonts. |

### Sound, video and custom types

| Target | How to make the case |
|---|---|
| GSM, AMR, CD audio, Sound Designer II and Mac system sound | Convert the noise WAV with a writer offering GSM or AMR narrowband at 8 kHz mono. For CD audio use stereo 44.1 kHz, 16-bit PCM on a test audio disc and catalogue the mounted track. For SDII and system sounds use a period Mac sound editor and retain the resource forks. |
| MIDI and karaoke | In a sequencer create a short original percussion test with two isolated hits. Export a standard MIDI file and a karaoke file with timed text “one” and “two” from a KAR writer. Record duration and track count. |
| QuickTime VR, AMC, OGM, Electric Image and ASF | Use a panorama tool with QTVR export on a synthetic panorama. For AMC use a compatible mobile encoder. Mux a test clip with an OGM writer. Render the two-object scene as an Electric Image movie. Save a Windows Media clip in an ASF container. Record the actual audio and video codecs. |
| Autodesk Animator, Flash and Quartz Composer | Animate the block moving left to right. Save FLI/FLC and a CEL frame where available, a timeline SWF without scripts, or a self-contained QTZ composition. Export the first and last frames. |
| Custom type | In a disposable Windows iView profile, create a plain file named `card.ZZ01`. Quit iView, back up the user Plug-ins/Importers/Custom file and add the example line below, choosing a valid media ID from its header. Restart, import and record the icon or rejection. Restore the profile afterwards. On Mac the four characters refer to a Finder type code. |

Example Custom entry using media ID 6 from the MediaPro 3 manual

```text
ZZ01|6|Test card
```

If you lack the original writer, mark the case **wanted** and record the
format, version and settings needed. A sample saved by a compatible third-party
tool is useful comparison evidence. Label it with its actual writer.

## Save a test catalogue in iView

Use a copy of the originals in a neutral location such as a test volume
named `IVTEST`. Catalogue paths can disclose account names. Use an offline
test installation and record the iView version, platform, QuickTime version
and installed importers. See the [MediaPro 3 manual](https://manualzz.com/doc/31481202/iview-3-mediapro-user-manual),
pp. 12–13 and 39–43, for custom types, importing and preview options.

1. Save an **empty** catalogue. Make a new catalogue containing only
   `card.jpg` and save it as a control. Then make a single-item catalogue for
   each new type. Use **File → Import Items from Files/Folders** with the
   relevant media groups enabled. Record rejections separately.
2. Make `mixed.ivc` with a JPEG, a PICT, a movie, audio, a document, a font
   and a custom type where available. Record the accepted filenames in order,
   whether each has a thumbnail or generic icon and what opens in Media View.
   Save a copy before adding annotations.
3. In another copy, add keyword `card-test`, a caption, a label, a rating and
   a catalogue set where supported. Pause the movie one second in and choose
   **Rebuild Item**. Save and close. Avoid writing annotations to originals.
   If investigating a single field, save one separate copy per change.
4. Keep the catalogue on a different volume from the media. Eject the media,
   reopen the catalogue and record what survives offline. Reconnect and
   verify the originals. Keep the unmodified baseline for comparison.

## Check and hand off a case

Paste the `work=target/iview-…` line printed by the generator into the
shell at the repo root. For the full macOS set, check dimensions, frame
counts, codecs and hashes. For subsets, choose files in the set.

```sh
media="$work/originals"
(cd "$work" && shasum -a 256 -c SHA256SUMS)
magick identify "$media/card.pict" "$media/card.pcd" "$media/flip.gif"
ffprobe -v error -show_entries stream=codec_name,width,height,duration "$media/motion.mov"
```

For a fresh iCatalog comparison, scan only the original files.

```sh
task cli:run -- init "$work/test.icatalog"
task cli:run -- import "$work/test.icatalog" --path "$media"
task cli:run -- previews "$work/test.icatalog" generate
task cli:run -- list "$work/test.icatalog"
```

On macOS with ImageMagick 7.1.2-31 and FFmpeg 9.0.2 the full generator
produced 47 entries including one RTFD package. iCatalog imported nine and
generated nine previews. It skipped 37 unsupported files and one EPS without
a usable preview. This is a baseline for the current readers. Results can
change with the tool versions and installed encoders.

If you made a catalogue, copy it to the working folder's `catalogues/`
directory and inspect it separately from the repo root.

```sh
cargo run -q -p ivc --example dump -- "$work/catalogues/mixed.ivc"
```

Compare the item count, order, type codes and `jpeg=` flags with the iView
notes. A false flag means the parser found no embedded JPEG. Other thumbnail
data may still exist. Save any parser error with the smallest catalogue that
reproduces it. The dump cannot verify annotation fidelity or import into
iCatalog.

Keep a short note alongside the original, reference exports and catalogue.

```text
Case ID and relative filenames
Writer, version, OS, save settings and installed plug-ins
Source, creator, public-domain status and any third-party material
SHA-256 of each file, dimensions or duration, codecs and page or layer count
iView version, import result, thumbnail, media view and offline result
iCatalog result, parser result and any unexpected difference
```

Use public-domain test material only. Check metadata, paths and linked assets
before sharing. Keep private material out of both repositories. Follow the
[corpus workflow](media-corpus.md#reorganise-or-add-samples) for approved
originals and references. Use `manual_cases` for unsupported cases and keep
catalogue experiments separate from the committed parser samples.
`task test:corpus` checks only the supported automated `cases` entries.
