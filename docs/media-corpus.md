# Optional media sample repository (D107)

Real application documents and reference exports live in the separate
`media-format-samples` Git repository. iCatalog uses a pinned checkout under
`samples/` as an optional submodule. Generated fixtures remain in the normal
workspace tests; `task ci` does not download or require the real sample corpus.
The small, already licensed legacy oracle corpus under `ivc-file-research/samples/`
remains in iCatalog (D9).

For synthetic files run `task samples:generate`. The [iView sample guide](iview-samples.md)
covers selecting formats, transferring the ZIP and making small test
catalogues. Keep generated files out of the sample repositories.

## On-demand camera RAW samples

From the iCatalog root, choose a camera or format and fetch just those files.
Keep the RAWs in the ignored `target/raw-samples/` cache. Neither Git
repository needs the photos, and normal CI never requests them.

```sh
task raw:list
task raw:fetch -- cr2
task test:raw
task raw:fetch -- canon
task test:raw -- canon
task raw:fetch -- dng
task test:raw -- dng
task raw:clean -- crw
```

Selectors are case-insensitive. Use a brand prefix from the filename
(`canon`, `sony`, `om`), an extension without a dot, a filename with or
without its extension, or `all`. Fetch requires one selector. The
15 files total 347,106,945 bytes. `task raw:fetch -- all` selects only those
pins. A missing format such as X3F reports an error before any download.

- **List** shows presence and expected byte counts. Fetch and test check
  size and SHA-256 on every use. A cache hit needs no sample server.
- **Fetch** uses `curl` over HTTPS for individual files. The first 12 come from
  [RevelRAW v1](https://github.com/tellodaniel/revelraw-sample-raw-files/releases/tag/v1).
  We omitted the two files flagged for GPS and use the replacement Z6III file.
  The Samsung, Canon and Sigma DNGs use a fixed revision of
  [Sdcb.LibRaw.TestData](https://github.com/sdcb/Sdcb.LibRaw.TestData/tree/3126723f0f79aa9dd7333fe0a46503d36ada78cf/files).
  All 15 SHA-256 digests match individual CC0 records in the
  [archived raw.pixls.us index](https://github.com/pch/rawmakase-dataset/blob/2b2f830e69ad684d0e377c6a15f445bd6895f105/index/repository-2026-10-26.json).
  Check the per-file licence even when a mirror describes a collection as CC0.
  Only verified bytes enter the cache under the pinned filename. If a cached file fails
  verification, inspect it, move it aside or clean that entry, then refetch.
- **Test** uses the release build of the media adapter. With no selector it
  tests all cached pins and fails on an empty cache. An explicit selector
  requires every match to be present. For example, `task test:raw -- all`
  requires all 15. It never fetches photos. Cargo still needs its normal
  build dependencies. Both grid and preview JPEGs are decoded and checked
  against expected dimensions, original dimensions, camera model, orientation,
  applied rotation flag and preview source. Metadata errors fail the test.
  A known rejection must match the exact decode error at both sizes.
  A changed result, including unexpected success, requires review.
- **Clean** removes selected regular files by manifest name, including bad
  downloads at those names. With no selector it removes all pinned files.
  Other files stay put. A full Cargo clean also clears this cache.

### Using rsync

`task raw:fetch -- --rsync canon` selects the original archive explicitly.
For missing files it requests `filelist.sha256` once from
`rsync://raw.pixls.us/data/`, looks up each pinned digest and passes the
matching path to [rsync](https://rsync.samba.org/ftp/rsync/rsync.1.html)
with `--files-from=-` and `-L`. The mirror uses different filenames.
If the server refuses connections or the digest is absent, retry without
`--rsync`. Local selective transfer with symlinks was tested on macOS.
Live rsync was unavailable during qualification.

To check the rsync workflow with a temporary synthetic archive, run
`cargo test -p icatalog-media --test raw_corpus -- --include-ignored`.

### Coverage and adding cases

The [manifest](../crates/icatalog-media/examples/raw_corpus/manifest.toml)
records 13 embedded-preview and two sensor conversion cases. The three
DNGs below also check mean RGB values in the four corners at both output
sizes. Each patch spans a quarter of the width and height. A tolerance of
five levels allows small JPEG differences.

| Camera and archive ID | Path | Original | Grid | Stored preview |
|---|---|---|---|---|
| Samsung SM-S901E #7783 | Embedded JPEG, orientation 6 | 4,000 × 3,000 | 192 × 256 | 1,440 × 1,920 |
| Canon EOS 60D #2671 | Sensor, lossless compressed | 960 × 540 | 256 × 144 | 960 × 540 |
| Sigma fp #7280 | Sensor, 8-bit | 1,936 × 1,090 | 256 × 144 | 1,920 × 1,080 |

The last two files have no usable saved JPEG. Both are unchanged camera
samples. Synthetic tests exercise orientations 6 and 8 with and without
a saved JPEG. A macOS check also applied explicit rotations to both sensor
samples and compared pixels with the unrotated render at both sizes.
Files with camera-recorded orientation 8, sensor files with camera-recorded
rotation and colour accuracy remain unverified.

The macOS CLI imported these three files along with the OM-1 ORF, X-T4 RAF
and G9 RW2 without errors. All six previews reopened offline. A second
generation pass reused all six.

The two [Canon fixes](media-support.md#camera-raw) have these pinned results.

| Sample | Embedded JPEG used | Grid | Stored preview |
|---|---|---|---|
| Canon EOS D60 CRW | 2,048 × 1,360 | 256 × 170 | 1,920 × 1,275 |
| Canon EOS R CR3 | 6,720 × 4,480 | 256 × 171 | 1,920 × 1,280 |

For a new pin, verify public-domain provenance, review metadata, record the
archive ID, mirror filename, byte count and SHA-256, then check the observed
results at 256 and 1,920 pixels before updating expectations. Review any
change to an existing hash against the source. Never commit the photo.

## Application document checkout

Current local layout:

```text
iCatalog-Project/
  iCatalog/
    samples/                # Separate checkout pinned by iCatalog
  media-format-samples/      # Standalone repository; edit/reorganise here
```

In this layout the submodule's `origin` points to the sibling checkout.
The sibling can have its own publishing remote. Check both remotes before
transferring samples. Git resolves the tracked `../media-format-samples` URL
relative to the parent repository's remote. Use the local override below for
commits available only in the sibling checkout, including the Moko case.

## Initialise from a local sibling repository

Run from iCatalog with `media-format-samples` next to it:

```sh
git config submodule.samples.url "$(pwd)/../media-format-samples"
git -c protocol.file.allow=always submodule update --init samples
task test:corpus
```

The file-transport allowance applies to that one Git command. No global Git
security setting is changed. `git submodule sync` resets local URL overrides to
the tracked URL. Restore the override afterwards when using local samples.

## Reorganise or add samples

Work in the sibling repository. Its initial files keep their supplied names;
create whatever format/application/version folders are useful. Update each
case's `source` and `reference` paths in `manifest.toml` in the same commit.
Paths are relative to the corpus root; renaming a file does not change its hash.
The manifest records provenance and licence information separately from tests.
Unknown facts are explicitly marked; iCatalog's licence does not assign a
redistribution licence to the artwork.

Commit the corpus changes, then run from iCatalog:

```sh
git -C samples fetch origin
git -C samples merge --ff-only origin/main
task test:corpus
git add samples
```

Commit the updated submodule pointer with the associated iCatalog changes.
Each iCatalog commit then selects an exact corpus commit. Changes to the sibling
repository do not automatically alter iCatalog's checked-out samples. Avoid
editing both checkouts independently unless intentionally working with branches.

## Verification

`task test:corpus` reads `samples/manifest.toml` without downloads or writes.
It checks source/export SHA-256 hashes, byte-exact extracted PNG hash, canvas and
preview dimensions, full image decoding and the allowed mean RGBA difference
against a Lanczos3-resized export. Missing corpus data, invalid paths, unknown
formats and failed expectations return an error. Supported cases are the supplied
CLIP v1, Rebelle 8.3.4/format-8, ArtRage Vitae, Moko v1 and ProCraft 0.8.0 files.
See [CLIP](clip-format.md), [REB](reb-format.md), [PTG](ptg-format.md),
[Moko](moko-format.md) and
[Procreate/ProCraft](procreate-format.md) for sample-specific evidence.

The manifest also records [InDesign 21.0](media-support.md#indesign-documents-and-templates)
under `manual_cases`. Its saved image is a JPEG and the PNG export has different
dimensions. The automated checker reads only `cases`. To repeat the manual check,
import the document, generate a stored preview and compare it with the export.

Only `ProCraft v080.png`, `ProCraft_v080.procreate` and
`ProCraft_v080.procraft` are authorized for committing from the Procreate research
set. The private third-party `Procreate.procreate` and reference `Procreate.jpg`
(also guard `Procreate.png`) are ignored and must never be staged or copied into
fixtures. Extracted private artwork stays outside both repositories. The ProCraft
commit authorization does not assign a public redistribution licence.

The corpus can be absent for builds and normal tests. Publishing the sample
repository, choosing an artwork licence and adding real-corpus CI are separate
steps; none is performed by this local setup.

### FreeHand MX

The pinned manifest records the owner-supplied `Freehand MX.FH11` and
`Freehand MX.png` under `manual_cases` as `freehand-mx`. The document
has a 3,695-byte JPEG starting at byte offset 92
in IPTC dataset 2:202. Its 112 × 112 pixels include white margins. The
595 × 563 PNG export fills the frame. After resizing the export to 112 × 106
with Lanczos3 and comparing it to the JPEG from row 3 through row 108
(zero-based), the mean absolute RGB difference was 7.112 out of 255.
This comparison excludes the margins only for verification.

CLI Import, Refresh and Generate Previews produced byte-identical 112 × 112
JPEGs for the grid and offline viewer. After re-encoding, the same comparison
gave a mean absolute RGB difference of 7.488 out of 255. Update rejected
a copy missing its last byte and retained the previous preview. With the
original offline, Generate Previews reused the cache and the viewer
returned the same hash.
This is a manual check. The automated corpus cases require PNG previews
and known canvas dimensions.
