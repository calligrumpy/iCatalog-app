# Making iView MediaPro samples

For each [format in the comparison](iview-formats.md), try to collect the
**original**, an **independent reference** and a **small iView catalogue**
that contains it. You can make the first two without iView. A file that
iView lists with a generic icon is useful evidence too.

**For a first session with iView**, make the starter set below and copy
`card.jpg`, `card.pict`, `motion.mov`, `noise.wav` and `card.doc` to the
test machine. Save one mixed catalogue and note any rejected files. Even
one accepted movie or document would extend our current sample coverage.

- [Generate a starter set on macOS](#generate-a-starter-set-on-macos)
- [Make native and specialist files](#make-native-and-specialist-files)
- [Save a test catalogue in iView](#save-a-test-catalogue-in-iview)
- [Check and hand off a case](#check-and-hand-off-a-case)

## Generate a starter set on macOS

Run these blocks in order in one zsh or Bash session at the iCatalog repo
root. They use ImageMagick 7 (`magick`), FFmpeg (`ffmpeg` and `ffprobe`)
and macOS tools. These utilities are for preparing samples only. The
application and test suite don't require them. If you only have a legacy
machine, [draw the card by hand](#make-native-and-specialist-files).

Use a fresh folder for each run. Copy anything worth keeping out of
`target/` before cleaning the build. Leave the pinned `samples/` checkout
and the read-only `ivc-file-research/samples/` untouched.

```sh
mkdir -p target
work=$(mktemp -d target/iview.XXXXXXXX) &&
  media="$work/originals" &&
  mkdir "$media" "$work/reference" "$work/catalogues" &&
  printf 'Working folder: %s\n' "$work"
```

Continue only if the working folder was printed.

### Still images and animation

The red rectangle at top left and navy circle at bottom right make rotation,
mirroring and cropping easy to spot. Keep the reference PNG outside the
import folder. The GIF flips horizontally every half second.

```sh
magick -size 320x200 xc:white \
  -fill red -draw 'rectangle 0,0 79,39' \
  -fill navy -draw 'circle 240,145 270,145' \
  -depth 8 -strip "PNG24:$work/reference/card.png"
for ext in jpg png bmp tif gif tga sgi psd eps ps; do
  magick "$work/reference/card.png" -type TrueColor -strip "$media/card.$ext"
done
magick "$media/card.png" -resize 768x512 -background white -gravity center \
  -extent 768x512 "$media/card.pcd"
magick "$media/card.png" "EPSI:$media/saved-preview.eps"
magick "$media/card.png" -resize 160 -type TrueColor "$media/card.pict"
magick "$media/card.pict" "$work/reference/pict-roundtrip.png"
magick "$work/reference/card.png" -resize 128x128 -gravity center \
  -background white -extent 128x128 "$work/reference/square.png"
magick "$work/reference/square.png" "$media/card.ico"
magick -delay 50 "$media/card.png" \( "$media/card.png" -flop \) \
  -loop 0 "$media/flip.gif"
ffmpeg -v error -n -i "$media/card.png" -c:v jpeg2000 -format jp2 -frames:v 1 "$media/card.jp2"
sips -s format icns "$work/reference/square.png" --out "$media/card.icns"
sips -s format pdf "$media/card.png" --out "$media/card.pdf"
```

Check both EPS files. Only `saved-preview.eps` should have an EPSI preview.
The PICT is a standalone 160 × 100 file. Compare its decoded PNG with the
card. The PCD is a generated Photo CD image with white padding. Neither
establishes how a vintage application or scanner wrote the format.

### Text, web and a legacy Word file

```sh
printf 'Card 01\nRed above blue.\n' > "$media/card.txt"
printf '<card id="01">Red above blue</card>\n' > "$media/card.xml"
printf '<!doctype html><title>Card</title><p>Red above blue</p>\n' > "$media/card.html"
for ext in asp php; do
  cp "$media/card.html" "$media/card.$ext"
done
for ext in rtf rtfd doc; do
  textutil -convert "$ext" -output "$media/card.$ext" "$media/card.txt"
done
```

Keep the entire RTFD package. The ASP and PHP files contain static markup
only. They test filename handling without a server. Use Word itself for
a separate native DOC comparison.

### Audio

Two seconds of quiet, seeded noise give a known duration without using a
recording. The second WAV includes a broadcast extension.

```sh
iview_noise_sample() {
  ffmpeg -v error -n -f lavfi -i 'anoisesrc=r=44100:d=2:a=0.02:seed=42' "$@"
}
iview_noise_sample -c:a pcm_s16le "$media/noise.wav"
iview_noise_sample -c:a pcm_s16le -write_bext 1 "$media/broadcast.wav"
iview_noise_sample -c:a pcm_s16be "$media/noise.aiff"
iview_noise_sample -c:a adpcm_ima_qt -f aiff "$media/noise.aifc"
iview_noise_sample -c:a pcm_s16le "$media/noise.caf"
iview_noise_sample -ar 8000 -c:a pcm_mulaw "$media/noise.au"
iview_noise_sample -c:a libmp3lame "$media/noise.mp3"
iview_noise_sample -c:a aac "$media/noise.m4a"
iview_noise_sample -c:a aac -f adts "$media/noise.aac"
iview_noise_sample -c:a wmav2 "$media/noise.wma"
```

### Movies

The moving pattern makes a frame selected halfway through visibly different
from the opening frame. These files are silent. The AVI uses MPEG-4 Part 2
with a DIVX tag. The SWF contains video only. Neither proves compatibility
with an original DivX encoder or interactive Flash content.

```sh
iview_motion_sample() {
  ffmpeg -v error -n -f lavfi -i 'testsrc2=size=320x240:rate=25:duration=2' "$@"
}
iview_motion_sample -c:v mjpeg "$media/motion.mov"
iview_motion_sample -c:v mpeg4 -vtag DIVX "$media/motion.avi"
iview_motion_sample -c:v mpeg4 "$media/motion.mp4"
iview_motion_sample -c:v mpeg4 -f ipod "$media/motion.m4v"
iview_motion_sample -c:v mpeg1video "$media/motion.mpg"
iview_motion_sample -c:v mpeg2video -f vob "$media/motion.vob"
iview_motion_sample -c:v wmv2 "$media/motion.wmv"
iview_motion_sample -vf scale=176:144 -c:v h263 "$media/motion.3gp"
iview_motion_sample -vf scale=176:144 -c:v h263 "$media/motion.3g2"
iview_motion_sample -vf scale=720:576 -c:v dvvideo -pix_fmt yuv420p "$media/motion.dv"
iview_motion_sample -c:v flv -f swf "$media/motion.swf"
ffmpeg -v error -n -ss 1 -i "$media/motion.mov" -frames:v 1 "$work/reference/one-second.png"
```

If a writer is missing, check `magick -list format` for write support,
`ffmpeg -encoders` and `ffmpeg -muxers`. Keep a note of failed conversions
and skip that case. A renamed file cannot stand in for a different encoding.
See [ImageMagick formats](https://imagemagick.org/formats/),
[FFmpeg test sources](https://ffmpeg.org/ffmpeg-filters.html) and
[container options](https://ffmpeg.org/ffmpeg-formats.html).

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

Back in the original Terminal session, check dimensions, frame counts,
codecs and hashes. Repeat for each file as appropriate.

```sh
magick identify "$media/card.pict" "$media/card.pcd" "$media/flip.gif"
ffprobe -v error -show_entries stream=codec_name,width,height,duration "$media/motion.mov"
shasum -a 256 "$media/card.pict" "$work/reference/pict-roundtrip.png"
```

For a fresh iCatalog comparison, scan only the original files.

```sh
task cli:run -- init "$work/test.icatalog"
task cli:run -- import "$work/test.icatalog" --path "$media"
task cli:run -- previews "$work/test.icatalog" generate
task cli:run -- list "$work/test.icatalog"
```

On macOS with ImageMagick 7.1.2-31 and FFmpeg 9.0.2 the starter blocks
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
