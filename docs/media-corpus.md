# Optional media sample repository (D107)

Real application documents and reference exports live in the separate
`media-format-samples` Git repository. iCatalog uses a pinned checkout under
`samples/` as an optional submodule. Generated fixtures remain in the normal
workspace tests; `task ci` does not download or require the real sample corpus.
The small, already licensed legacy oracle corpus under `ivc-file-research/samples/`
remains in iCatalog (D9).

For legacy formats, follow [Making iView MediaPro samples](iview-samples.md)
to prepare originals, reference images and small test catalogues.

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
