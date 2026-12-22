# Saved Moko previews (D174)

The supplied `Moko v1.moko` is a ZIP archive. Its root `preview.png` is the
saved rendition. The root `manifest.json` gives both its dimensions and the
original canvas size. The reader needs neither the layer packs nor the
separately exported PNG.

## Extract and check

From iCatalog with the [optional samples](media-corpus.md) available, choose
a new output path and run

```sh
task media:moko-preview -- 'samples/Moko v1.moko' /tmp/moko-preview.png 'samples/Moko v1.png'
```

Omit the last argument to extract without comparing an export. The tool
decodes the saved PNG before writing its original bytes and refuses existing
outputs. Import, Update and Generate Previews use the same reader. In a
disposable catalogue, the CLI recorded the 2339 × 1653 canvas, produced a
256 × 182 grid thumbnail and reopened the 320 × 227 stored JPEG offline.

## Observed layout

One owner-supplied document and export, checked 2026-12-22. The name says
v1. The manifest says `version: 25`. The exact application build is unknown.
The 432,473-byte file has four ZIP entries. Offsets are decimal bytes from
the start of this file to each local ZIP header.

| Header offset | Entry | ZIP method | Stored bytes | Uncompressed bytes |
|---:|---|---|---:|---:|
| 0 | `packs/0.br` | Store | 396,534 | 396,534 |
| 396,574 | `packs/1.br` | Store | 5,341 | 5,341 |
| 401,955 | `preview.png` | Deflate | 28,916 | 28,906 |
| 430,912 | `manifest.json` | Deflate | 1,268 | 5,322 |

Both pack payloads begin with `MPK1`. Their encoding and the mapping of
layer tile names to pack data remain unverified. The manifest contains
these fields among others.

```json
{
  "app": "mokobrush", "version": 25, "codec": "native-half-v3",
  "w": 2339, "h": 1653,
  "preview": { "file": "preview.png", "w": 320, "h": 227 }
}
```

Both PNGs are 8-bit RGBA. The saved image differs from the full-size
export resized with Lanczos3 by a mean absolute **1.3125/255** over RGBA
channels. The corpus test allows 1.4/255 and checks these SHA-256 values.

| File | SHA-256 |
|---|---|
| `Moko v1.moko` | `0e10ba721682e9fb593280f224c874ca9d333ed083a3dad11cb9b486b972c750` |
| `Moko v1.png` | `4b8884fdc6fcc4d9896656131c0752039e9bf1189a05a43d079b502499ddbdea` |
| Saved `preview.png` | `5d1a031d002b8a8ebe26856709e491ba3dec9d7672f56b09a76ca3f0a88c0229` |

## Reader limits

- `icatalog_media::moko::extract_preview` accepts the observed app, version
  and codec. It requires JSON objects, rejects duplicate required fields and
  reads two fixed archive names. It never resolves a path from the manifest.
- The shared ZIP reader limits input to 512 MiB, 10,000 entries, an 8 MiB
  central directory and 1,024 bytes per name. It rejects duplicate names and
  overlapping entries and checks the two selected entries' checksums.
  Moko limits the manifest to 1 MiB and the saved PNG to 64 MiB.
- Canvas edges must be integers from 1 to 1,000,000. PNG dimensions must
  match the declared preview exactly, fit the canvas and stay within 24
  million pixels. Aspect ratio allows one pixel of rounding on the short
  edge. The extractor probes geometry. The tool and media adapter fully
  decode the pixels before use.
- No layer rendering, preview freshness test or fallback to a neighbouring
  export. Documents with other versions or missing previews need more
  evidence. A failed update keeps the last good catalogue data.

Normal tests use generated Rust fixtures. The artwork stays in the separate
sample repository with redistribution rights unconfirmed.
