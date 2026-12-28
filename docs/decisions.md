# Decision log (ADR-lite)

Purpose: records why the repo is shaped as it is. Rules live in `AGENTS.md` and `ivc-file-research/AGENTS.md`; paths are repo-root-relative. Entries are accepted unless marked otherwise.

## D1. Hosting model
Context: options were (a) dedicated NAS server owning the catalogue (recommended), (b) local copies + startup sync, (c) SQLite directly on an SMB/NFS share.
Decision: owner chose **(b)**. (c) rejected: SQLite locking over network shares is unreliable and corrupts databases. (a) remains a viable future alternative. See [the sync model](sync.md#model-and-identity) for policy details.
Status: Accepted.

## D2. Sync transport
Context: clients need to sync with the NAS copy.
Decision: **HTTP(S)** API (`icatalog serve`), an explicit owner choice. API shape undecided; future `docs/sync.md`.
Status: Accepted.

## D3. Web/wasm
Context: dropped from the first AGENTS.md draft as it did not fit the local-DB model.
Decision: owner reinstated it as a **goal, like PhotoCraft** (trunk + wasm-bindgen). The browser keeps a local copy and syncs over the same HTTP(S) API. Browser storage (e.g. OPFS) is an open design item.
Status: Accepted.

## D4. Naming
Context: product was called iView.
Decision: renamed **iView -> iCatalog** (owner, Oct 2026). Repo directory was later flattened/renamed: it is now `iCatalog/` (revised Oct 2026); machine names lowercase (`icatalog`, `icatalog-*`, `ivc`).
Note: before the flatten, the old `iView/` tree (excluding `target/`) was archived to `/var/folders/9q/cpq5z8l51x95cflgy3t2kq_00000gn/T/opencode/iView-backup-20261009-174129.tgz` (temporary; safe to delete once the new root is trusted).
Status: Accepted.

## D5. Folder structure
Decision: split into the app (repo root) and `ivc-file-research/` (format work) by owner instruction. [Superseded Oct 2026: the format work lives inside the app tree at `ivc-file-research/`, and the repo was flattened so the root is iCatalog with a single root `AGENTS.md` guide.] one shared Cargo workspace stays rooted at the repo top.
Status: Accepted.

## D6. Location of the `ivc` crate
Decision: `ivc` parser lives in `ivc-file-research/` (format-knowledge crate), consumed by the app via path dependency. Deliberate, reversible call flagged to the owner.
Status: Accepted.

## D7. Format and stack
Decision: own catalogue format = **SQLite**; legacy `.ivc` import-only. Rust only, no Tauri/webviews, egui desktop (PhotoCraft architecture rules adopted by owner).
Status: Accepted.

## D8. Media decoding and metadata extraction: hybrid, isolated in one crate

Later scope update: D104 permits reviewed craft-libs adapters and basic RAW rendering solely as a missing-preview fallback. D105 implements that direction; D17 records the earlier implementation.

Context: iCatalog must extract thumbnails and EXIF/metadata from imported media (legacy `.ivc`, modern photos, RAW, video). Options weighed: hand-roll everything, reuse the ArtCraft sibling projects, or use published crates. Constraints: Rust only, no C/C++ in product code, wasm is a goal, clean-room, permissive licences only (`ATTRIBUTION.md`), never crash, layering.
Decision (owner approved the direction; nothing is built, library choices are planned):
1. **Isolation.** New crate **`icatalog-media`** at **L1** (beside `icatalog-catalog`, no dependency between them) is the **only** crate allowed media/metadata dependencies (`image`, `exif`, `filmcraft-*`, `lightcraft-*`, the optional ffmpeg escape hatch). Bytes or a seekable reader in, plain data out; never a file path (the browser File API yields bytes). See D171 for the engine test fixture exception. Default features must build for `wasm32-unknown-unknown`.
2. **Legacy knowledge is hand-rolled in `ivc`** from public specs and the sample oracles: QuickDraw PICT pixel decode (the classic iView 1.5.7 raw-pixmap case), `ex??` tail blocks, Mac Roman, IPTC-IIM. `ivc` returns plain pixels/bytes and gains no encoder dependency. Embedded JFIF in PICT is already extracted by `ivc`. Flow: `ivc -> icatalog-media -> icatalog-catalog`, wired by the engine (L2).
3. **One pixel stack:** the `image` crate (default features off, explicit codec list, `Limits` required). Never two decoders in the wasm bundle. EXIF read (M2) uses **`kamadak-exif`**. No hand-rolled codecs.
4. **ArtCraft sibling reuse** is approved as a source: study, vendor or git-dep only (nothing is on crates.io), pinned to a **commit** (not a tag) behind feature flags until published.
   - **LightCraft** (`storytold/lightcraft`, MIT OR Apache-2.0, take MIT): planned provider of **XMP** (no permissive pure-Rust XMP crate exists) and **RAW preview + metadata** via its `lightcraft-meta`/`tiff`/`raw` crates only, never its pixel stack (`codecs`/`raster`/`color`).
   - **FilmCraft** (`storytold/filmcraft`, MIT OR Apache-2.0, pure-Rust decoders and containers, `unsafe_code = "forbid"`, no FFmpeg/GPL/LGPL; only `symphonia` MPL-2.0 for audio): planned provider of **video metadata + a single-frame thumbnail** (`filmcraft-media` `MediaSource::video_frame(FrameRequest{time,scale})`, `MediaInfo`).
   - **ffmpeg sidecar is not the default:** an optional, user-installed, native-only escape hatch; never bundled, never auto-downloaded; deferred. Phone/camera H.264/HEVC in MP4/MOV is covered by FilmCraft, keeping us LGPL/GPL-free and wasm-clean.
5. **RAW: preview + metadata only, no demosaic**, deferred past M2. `rawler`/`rawloader` are LGPL-2.1: **banned**. Fallback if LightCraft is not ready (proposed): hand-rolled preview locators for DNG/CR2/NEF/ARW/PEF/RAF/CR3.
6. **HEIC/AVIF** originally called for metadata and a placeholder. D232 supersedes that policy and requires real image pixels. The libheif/libde265 exclusion remains.
7. **Thumbnails:** canonical grid thumbnails live in **SQLite** (the wasm client and sync cannot regenerate them). A LightCraft-style disk preview cache is derived, external, desktop-only, deferred to M4+. Decoded RGBA textures live only in an in-memory UI cache.
8. **Metadata is stored raw-first** plus normalised columns; **user annotations are authoritative** and separate. Display/merge order (iCatalog policy): **EXIF -> IPTC fills gaps -> XMP overrides -> the user's edit wins**.
9. **Enforcement (planned):** cargo-deny licence allow-list + bans (`rawler`, `rawloader`, `ac-ffmpeg`, `ffmpeg-sys*`, libheif, libvips); `ATTRIBUTION.md` generated and diff-checked in CI; a fuzz target per public entry point in `icatalog-media`/`ivc`; `cargo check -p ivc -p icatalog-media --target wasm32-unknown-unknown` joins the gate once the target is installed.
Status: **Accepted (owner, Oct 2026).** Open: exact crate dependency edges; whether the org publishes reusable `lightcraft-*`/`filmcraft-*` crates; `nom-exif` licence (reports `non-standard`) if ever used for video container metadata; RAW fallback effort; whether to replace `kamadak-exif` with a narrow in-house catalogue-EXIF reader (standard IFDs only, no maker notes, fuzzed, with `kamadak-exif` retained as a differential test oracle), only worth it if a TIFF/IFD reader is needed anyway for the legacy `ex??` blocks or RAW preview locators, or if dependency purity / wasm size becomes a concrete problem.

## D9. Legacy sample corpus strategy (revised Oct 2026: now committed)

Context: the 16 oracle samples come from a public research repo; whether to commit them or fetch them was open.

Decision (revised Oct 2026; originally "do not commit, fetch only"): the 16 CC0 sample files (~183 KB) are committed. `ivc-file-research/samples/fetch.sh` plus `SHA256SUMS` are retained as an optional re-fetch/verifier; run `fetch.sh` if the corpus is missing. Samples courtesy of Tyler Thorsted's PRONOM_Research project (https://github.com/thorsted/PRONOM_Research/tree/main/Submissions/iView/Samples), licensed **CC0 1.0** (public domain); fetch.sh pins to commit `2c26686a0577028783b2f24977cdaf78e6ca39fb`.

Status: Accepted (owner, Oct 2026).

## D10. Catalogue encoding, paths and stable ids (Oct 2026)

- **Encoding:** `asset` stores decoded `path`/`name` TEXT plus the original legacy bytes in nullable `path_raw`/`name_raw` BLOBs (raw-first, like `metadata_raw`). `ivc` must expose raw bytes for import (M2).
- **Paths:** `path` is the normalised POSIX form for queries (not UNIQUE); `path_raw` keeps provenance. `folder` + `name` is the canonical location. `asset.mtime` (epoch seconds) supports rescan and `derived_from`.
- **Stable ids:** `id` is the local rowid; `uid TEXT NOT NULL UNIQUE` is assigned by the caller at first import (not generated by `icatalog-catalog`); `content_hash TEXT` is reserved for dedupe/merge.

## D11. User annotations and migration v2 (Oct 2026)

- **Model:** keywords are many-to-many (`keyword` unique by `name`, optional `name_raw` bytes; `asset_keyword` join). `annotation` is one row per asset holding `rating` (0-5), `label` (0-7), and `caption`, `headline`, `creator`, `copyright`, `updated_utc`; CHECK constraints enforce the ranges.
- **Separation:** user annotations are authoritative and stored apart from extracted metadata (`metadata_raw`, `asset_meta`), per D8 merge order (the user's edit wins).
- **Migration:** added as forward-only migration v2 (`v2.sql`) together with `find`/browse indexes on asset folder/name/path/content_hash, folder parent, keyword, rating and label.
Status: Accepted.

## D12. Command registry design (2026-10-10)

Context: AGENTS golden rule 1 says every action is a command; the API shape for the engine (L2) was open.
Decision:
- Every user-visible action is a command registered in `icatalog-engine` with `id`, `label`, params doc, `enabled` and `run`. The registry is a static slice of `&dyn Command`; dispatch is by string id.
- Parameters are a string-keyed `Params` map, validated into typed values per command; invalid or missing input returns `EngineError::BadParam`, never a panic.
- The result is a small `Outcome::{Text, Table}` enum.
- `dispatch_guarded` wraps `dispatch` in `catch_unwind` as the last-resort crash guard.
- Filtered asset queries and aggregate stats live in the L1 `icatalog-catalog` crate (`AssetQuery`, `CatalogStats`, `query_assets`, `stats`), not in the engine.
- The CLI (`icatalog-cli`, binary `icatalog`) is a zero-logic wrapper that dispatches commands by id. Built commands: `init`, `open`, `list`, `find`, `status`.
Consequences: CLI and the future GUI/wasm shell dispatch the same commands. Importing, `sync` and `serve` are not implemented yet.
Status: Accepted.

## D13. First media slice: raster ingest, EXIF and thumbnails (2026-10-10)

Context: M2 needed the first real ingest path; several schema items (thumbnail sizing, provenance, hash form) were Open.
Decision:
- **`icatalog-media` (L1)** has no workspace dependency (bytes in, plain data out, D8). API: `probe(&[u8])`, `read_exif<R: BufRead+Seek>(R)`, `thumbnail_jpeg(&[u8], u32)`, `content_hash(&[u8])`; consts `GRID_LONG_EDGE = 256`, `GENERATOR_VERSION = 1`; types `ImageInfo`, `ExifData`, `Thumbnail`, `MediaError`.
- **Dependencies (D8):** `image` 0.25 (default-features off, explicit codecs jpeg/png/gif/webp/bmp/tiff, decode `Limits`), `kamadak-exif` 0.6.1, `sha2` 0.10.9. Licences are permissive (image MIT OR Apache-2.0, kamadak-exif MIT, sha2 MIT OR Apache-2.0); `ATTRIBUTION.md` and cargo-deny remain backlog.
- **Resolved schema items:** `thumbnail.size_class` = long edge in pixels (grid thumb 256); `source` = `"rendered"` for raster-generated thumbs; `derived_from` = `"<file_size>:<mtime>"`; `orientation_applied` = false for now (pixels not rotated yet); `content_hash` = `"sha256:<lowercase hex>"`; `asset.uid` = that content hash (caller-assigned, D10), giving content-based dedupe across imports/machines.
- **Engine command `import <dir> [--recursive false]`:** bounded walk (max depth 64, symlinks not followed), per-file failures counted and never fatal, extensions jpg/jpeg/png/gif/webp/bmp/tif/tiff, files over 512 MiB skipped, dedupe by `uid` (`Catalog::asset_by_uid`); inserts `asset`, `asset_meta` (from EXIF) and a grid `thumbnail`. Skipped files are reported with per-reason counts in the outcome (`skipped: unsupported file type`, `skipped: larger than 512 MiB`, `skipped: not a recognised image`), so the CLI and GUI say *why* something wasn't imported (e.g. RAW/DNG is off the whitelist today).
Consequences: not built: legacy `.ivc` import (deprioritised), PICT decode, RAW/video/HEIC, disk preview cache, `update`, `sync`, `serve`, UI, the adversarial-params fuzz test; wasm is unchecked (target not installed).
Status: Accepted.

## D14. `update`: rescan for added, changed and missing files (2026-10-10)

Context: M2 needed a way to bring a catalogue back in line with disk.
Decision:
- **Missing is a flag, never a delete:** migration v3 adds `asset.missing INTEGER NOT NULL DEFAULT 0` (+ index). `update` sets it for catalogued files that are gone from disk and clears it when they reappear.
- **`uid` stays stable on content change (D10):** a file at a known path whose bytes changed keeps its `uid`; `content_hash`, size, mtime, dimensions, EXIF metadata and the grid thumbnail are refreshed in place (`insert_thumbnail` now replaces the same `(asset_id, size_class)`). The original size+mtime fast path is superseded by D70.
- **Command `update [--path <dir>] [--recursive false]`:** with `--path`, walk that tree (shared bounded walk with `import`), ingest new files, refresh changed ones, and flag catalogued assets inside the directory that are absent. Without `--path`, the roots are the distinct parent directories of catalogued assets, scanned non-recursively; any catalogued path that no longer exists is flagged. Output: scanned/added/changed/unchanged/skipped/missing/errors plus per-reason skip counts, same as `import`. Per-file failures are counted, never fatal; invalid params return `Err`.
- Catalog API: `asset_by_path`, `update_asset`, `set_asset_missing`. Walk and ingest are shared with `import` in `commands/scan.rs`.
Consequences: a moved file is flagged missing at its old path and is not re-added at the new path (its content hash already exists, so it counts as unchanged); move detection is not built. A new path whose content duplicates an existing asset is likewise left un-added.
Status: Accepted.

## D15. First GUI slice: thin native egui shell (`icatalog-ui`) (2026-10-11)

Context: the owner asked to try the app in a UI while sync (M3) was still unbuilt; the engine, catalogue and media crates were already usable. This pulls M4 ahead of M3 by owner request.

Decision:
- New **`icatalog-ui`** crate at **L4** (binary `icatalog-ui <catalogue>`), **native desktop only for now**; the wasm build stays a later goal (D3). Deps: `eframe`/`egui`, `rfd` and `muda` (the native macOS menu bar), GUI-only and allowed for `icatalog-ui` by the layer rule; no media dependency.
- **Thin and data-driven** (golden rule 4): browsing reads the local catalogue directly (`query_assets`, `thumbnail`, `annotation`, `asset_keywords`), while every action (`init` on a fresh path, `import` via a folder picker, `update`, and per-asset `edit`) is dispatched as an engine command through `dispatch_guarded`, so CLI and GUI behave identically.
- To keep media deps isolated (D8), the only media addition is **`icatalog-media::decode_rgba(&[u8]) -> DecodedImage`** (bytes in, RGBA8 out, `Limits`-bounded); the shell turns that into an egui texture.
- `icatalog-ui` is compiled natively only; the wasm target is not installed and no wasm status is claimed.

Status: Accepted (owner requested the slice, Oct 2026).

## D16. Metadata editing: a dedicated `edit` command (2026-10-12)

Context: the organiser needs iView-style annotations (keywords, rating, label) that the user sets, stored authoritatively in the v2 tables (D11). AGENTS §4 once sketched metadata editing under `update`; since `update` became the rescan command (D14), folding edits into it would mix two unrelated concerns in one command.

Decision:
- New **`edit`** engine command: `edit <catalogue> --id <asset id> [--rating 0-5] [--label 0-7] [--keyword a[,b..]] [--remove-keyword a[,b..]] [--clear-keywords true]`, dispatched by CLI and GUI like every other command (golden rule 1). Scope: keywords, rating and label; caption/headline/creator/copyright are a later slice. It is deliberately separate from `update` (rescan).
- **One asset per invocation, addressed by row id** (ids shown by `list`). Batch edits against a query match set are a later feature.
- **Edit semantics:** keywords and asset links use `INSERT OR IGNORE` (idempotent); removal deletes only the asset link (keyword rows survive). Annotation rows are upserted on `asset_id`, patching touched fields while preserving others, and `updated_utc` is refreshed when a rating/label change lands. User-set values stay authoritative (D11).
- Validation: `rating` 0-5 and `label` 0-7 must parse and be in range; no edits requested, an unknown/absent `id`, or `--clear-keywords` other than `true`/`false` is a `BadParam`; an uninitialised file is `Unsupported`.
Status: Accepted.

## D17. RAW preview + XMP read with zero new dependencies (2026-10-12)

Later scope update: D104 supersedes the no-demosaic/no-new-dependency direction for planned preview generation only. This entry records the earlier implementation; D105 adds the preview fallback, while interactive RAW editing is not planned.

Context: media breadth (D8) promised RAW preview + metadata and XMP, planned via the LightCraft sibling crates (`storytold/lightcraft`). Those are not on crates.io and are not present in this workspace, and the only mature pure-Rust RAW decoders (`rawler`/`rawloader`) are LGPL-2.1, which D8 bans. D8 already anticipated a hand-rolled fallback ("preview locators for DNG/CR2/NEF/ARW/PEF/RAF/CR3"). The schema already reserves the slots this needs: `thumbnail.source = 'raw_preview'` and `metadata_raw.scheme = 'xmp_packet'`. The owner chose to add **no new dependency** rather than a crate or a git dependency, and to cover CR3/RAF in the first slice.

Decision:
- **RAW is embedded preview + metadata only, never demosaic** (D8 stands). `icatalog-media` gains a `raw` module: content sniffing, then extraction of the largest embedded JPEG preview, bounded and hostile-byte-safe. Containers: TIFF-based DNG/CR2/NEF/ARW/PEF (bounded IFD walk to the preview tags), Fuji RAF (header magic) and Canon CR3 (ISO-BMFF box walk to the `PRVW` box), with a bounded JPEG-segment walk as fallback. No demosaic, no RAW pixel decode.
- **The preview bytes are the pivot:** the existing `probe`, `read_exif` and `thumbnail_jpeg` run on them, so RAW metadata comes from the preview's own EXIF and the grid thumbnail is stored with `source = 'raw_preview'` (`GENERATOR_VERSION` unchanged). No new decoder and no new dependency; wasm-safe by construction.
- **XMP read:** locate the embedded packet (JPEG APP1 header `http://ns.adobe.com/xap/1.0/\0`, PNG `iTXt` with keyword `XML:com.adobe.xmp`, TIFF/DNG tag 700) with a bounded, hand-rolled reader (no XML crate). Store the packet verbatim in `metadata_raw` with `scheme = 'xmp_packet'`; a small tolerant parser extracts `dc:subject` (keywords), `xmp:Rating`, `xmp:Label` and `dc:description`.
- **Merge policy (D8): EXIF -> IPTC -> XMP -> the user's edit wins.** XMP-derived rating/label/keywords seed the `annotation`/`keyword` tables only when the asset has no user value, implemented as **seed-on-first-ingest** (a freshly inserted asset); an already-known asset (uid dedupe on re-import or `update`) is never re-seeded, so a user's `edit` (D16) is never overwritten. Per-field provenance is deferred.
- Engine: `EXTS` gains the RAW extensions and a new `SkipReason` reports RAW files that yield no usable preview; an absent XMP packet is normal, not a skip. Sidecar `.xmp` files are out of scope for now (the media crate is path-free, D8).
- **Recorded format and size (RAW):** the asset's `format` is the container (lowercased file extension, e.g. `dng`, `arw`). `width`/`height` are recorded from the raw sub-IFD (`raw_dimensions`: NewSubfileType bit 0 clear or absent, largest by area), else from the embedded EXIF ExifIFD `PixelXDimension`/`PixelYDimension`, and are left UNKNOWN (NULL) when neither is available. They are explicitly never the embedded preview's dimensions (owner decision: that would be misleading); the thumbnail still derives from the preview. The UI shows "dimensions unknown". Open: CR3/RAF dimension extraction (currently NULL).
- Still **banned**: `rawler`/`rawloader`/libraw and any C/C++ RAW stack (D8). No new dependency means no `ATTRIBUTION.md` or cargo-deny row is added by this decision.
Status: Accepted (owner chose zero new dependencies and the CR3/RAF scope, Oct 2026). Implementation: the RAW-preview + XMP read/store/seed slice is IMPLEMENTED (`icatalog-media` `raw`/`xmp` modules wired into the engine ingest path; `metadata_raw` writes are idempotent via `INSERT OR REPLACE`; XMP seeds rating/caption/keywords on first ingest only; the `xmp:Label` colour name is mapped to the numeric label 0-7 in the engine ingest). Open: sidecar `.xmp` is still out of scope.

## D18. Sync transport and where sync commands live

Context: M3 needs the sync client and the NAS-side service (`docs/sync.md`). Two live choices: the HTTP stack, and which crate owns the `sync`/`serve` commands — the engine (`icatalog-engine`, L2) may not depend on `icatalog-sync` (L3), so the commands cannot simply join the engine registry.

Decision:
- **Commands live in `icatalog-sync` (L3)**, not the engine. `icatalog-sync` exposes its own registry (`commands()`, `find_command`, `dispatch_guarded`, with the same panic guard as the engine); the L4 shells (`icatalog-cli`, later `icatalog-ui`) merge it with `icatalog_engine::commands()` and dispatch engine-first. This keeps the layer rule (L2 never depends on L3) while every action stays a command (golden rule 1).
- **Transport: `tiny_http` (server) + `ureq` (client)**, both `MIT OR Apache-2.0`. Chosen over hyper/tokio for a small, blocking, native-only footprint, avoiding a new async runtime in the workspace. The client sits behind a small `Transport` trait so a wasm `fetch` implementation can slot in later (wasm rule). `ureq` is built with `default-features = false`, so this slice is **plain HTTP only**; TLS is Open.
- **Wire protocol (first slice):** `GET /info` (`id`, `generation` as `key=value` lines), `GET /catalogue` (raw SQLite bytes; `X-Catalogue-Id` + `X-Generation` headers), `POST /catalogue?expected=<gen>` (raw bytes; `200` + new `X-Generation` on accept, `409` + current `X-Generation` on refusal). A snapshot body is capped (4 GiB) and verified before it replaces anything (opens as an iCatalog catalogue with the expected id; `PRAGMA integrity_check`).
- **Policy:** server ahead of the client -> back up and pull; level -> push (a refusal is a race: back up, resync, report); client ahead of the server -> refuse. A local copy is backed up (`name.rejected-<UTC>.sqlite`) before any overwrite; downloads land in a temp file and are swapped in atomically after verification.
- **Limit of this slice:** as first landed there was no change marker, so an idle re-sync re-pushed and bumped the generation (fixed by D19). Delta transfer and merge are later work.

Status: D18 shipped the initial whole-snapshot service/client and safety policy. **Superseded by implemented D20/D44:** the transport and command location remain, but uploads now carry revision-checked user edits; whole-snapshot POSTs return 405. See D44 and `docs/sync.md` for current behavior and tests. D98 adds TLS/auth and D162 adds incremental catalogue pulls.

## D19. An idle re-sync is a no-op (local change marker)

Context: D18's first slice pushed whenever the client and server generations were level, whether or not anything had changed locally, so every startup sync bumped the server generation — noise, needless whole-file uploads and needless conflict windows. Local edits do not move the generation counter (D18, `docs/sync.md` section 2), so the client needs another way to tell "unchanged since I last synced". Rejected: setting a dirty flag from every local write (many call sites; forgetting one silently loses a push) and storing the marker in the catalogue itself (writing the marker changes the file, so a fingerprint of the file could never include it without being circular).

Decision: a **local-only change marker** beside the local copy.
- After every successful push or pull the client writes `<catalogue>.sync-state` (e.g. `photos.sqlite.sync-state`) holding `fingerprint=<value>`: a fast, non-cryptographic fingerprint (an FNV-1a-style hash over 8-byte words plus the length) of the local file's bytes at that moment. The marker is never transferred and never read by the server.
- At sync time, with the generations level, the client fingerprints its local file and compares it with the marker. Equal -> **up to date**: nothing is sent and the generation does not move. Different (or no marker at all) -> push, the behaviour of D18.
- The marker is best-effort: missing, unreadable or malformed means "unknown", which is always treated as *changed*, so the failure mode is a redundant push, never a skipped one. Any local writer — CLI, GUI, another tool — marks the copy changed simply by changing its bytes.
- Fingerprint scope: it detects local change only. It is never a security or integrity guarantee; integrity is still the snapshot verification in D18, and cross-client consistency still rests on the generation counter.

Status: shipped with D19, then **retired by D20/D44**. The current client stores a user-state baseline inside SQLite; the fingerprint helpers and marker tests were removed. Existing sidecars are ignored. An unknown baseline triggers a backed-up first pull, never an unconditional upload.

## D20. Sync model: server-authoritative catalogue, annotation-delta push, previews pulled not pushed

Context: D18/D19 shipped a **bidirectional whole-snapshot** sync — a client uploads or downloads the entire SQLite file, guarded by a generation compare, with refuse-and-resync and a rejected-state backup on a lost race. Two owner requirements break that shape. (a) The real model is one writer, many readers: the NAS holds the catalogue and the media; clients (laptop, Surface) consume it — but the owner does want locally made annotations to reach the server (ratings/labels/keywords, never previews). (b) A second, standalone use case: a local catalogue of `~/Pictures`, not necessarily synced, that must be a **single movable file with 1080p previews inside it**. A whole-snapshot push is wrong for (a): a multi-gigabyte upload to save one star rating, and the coarse generation guard cannot merge — if the server moved at all, the client's edits are parked in a backup (`SyncAction::Resynced`) instead of applied.

Decision (owner, Oct 2026) — the target model:
1. **Push is an annotation delta, never a snapshot.** A client pushes only user annotations (rating, label, keyword membership) keyed by stable asset `uid`; never media, thumbnails or previews. The server stays authoritative for media-derived state.
2. **Pull is the catalogue.** Assets, EXIF/`metadata_raw`, annotations and grid thumbnails come from the server; the D18 download path (verify, back up, temp file, atomic swap) is unchanged.
3. **Previews travel server -> client only, content-addressed.** A preview is addressed by `sha256` and fetched on demand (`GET /preview/<sha>`); a client fetches only what it lacks. A preview is always derived from the media by the machine that holds the media, so a client never pushes one.
4. **The preview store is a per-catalogue choice, one format.** A preview row records its content hash; the bytes are either **embedded** in the catalogue file or **external** in `previews/<sha>.jpg` beside it. Embedded gives the standalone single-file portable catalogue; external gives the NAS catalogue (clients pull metadata + grid thumbs, previews arrive lazily). Grid thumbnails stay in the catalogue in both modes (they are the browsing index).
5. **A catalogue may be standalone or a replica.** A standalone catalogue simply never runs `sync`; no new mode flag is needed beyond the preview-store setting. The catalogue id and generation guard still apply when a catalogue is synced.
6. **Single-file portability is a constraint, not an accident.** The catalogue uses a rollback journal (no `PRAGMA journal_mode = WAL`), so there are no `-wal`/`-shm` sidecars to carry. If WAL is ever enabled, a checkpoint on close (or export via `VACUUM INTO`) must be added or "one file" silently becomes three.

Proposed (recommended here; the owner has not accepted the mechanism):
- **Conflict policy: per-item compare-and-swap.** A push carries `{uid, base_rev, rating, label, keywords}`; the server applies a value only where the asset's annotation revision still equals `base_rev`, and reports the rest as conflicts. This replaces the generation guard for annotations and keeps the "no silent last-writer-wins" guarantee per item. Needs a per-asset annotation revision (the next free migration, v7; v4 is D21, v5 is device provenance and v6 is Smart Collections, D35). Open: whole-row versus per-field revision.
- **A client with unpushed edits** runs push-then-pull in one `sync`, so a pull never clobbers unpushed work; conflicts are reported. Alternative: refuse to pull while edits are pending.
- **A `previews --external|--embed` conversion command**, so a standalone catalogue can graduate to a replica and a server catalogue can be shipped as one portable file.
- **Auth:** a shared token (or none on a trusted LAN) on the write endpoint; the blast radius is now annotations, not the whole catalogue.

Open: preview tiers and quality (big tier long edge 1080 or 1920; grid 256 only, or add 512); whether the write endpoint survives at all or only a designated master pushes; how a push names a keyword the server does not yet have; whether preview generation is a per-catalogue default and how it is triggered (at ingest or by an explicit command).

Status: **Implemented by D44 (2026-10-30), including owner-requested Collection edits.** The proposal above records the original design discussion; D44 resolves the mechanism, preview tier and Collection ownership. D18/D19 snapshot uploads are retired.

## D21. Source-rooted folders and device provenance

Context: the format study shows the legacy folder tree (`FSM!`) as a separate virtual hierarchy while every item carries its own native path — the item-to-folder linkage is still undecoded. The owner directed (Oct 2026) that iCatalog's folders should instead be based on **where assets were imported from**: a source may be a local disk, a CD/DVD/Blu-ray, an external HDD or a network share such as a NAS. Sets, albums and other groupings belong to a separate **Collections** concept, which can be manual or **Smart** (rules over metadata such as file type, dates or lens).

Decision:
1. A **source** row records `kind` (`local`, `optical`, `removable`, `network`), `label`, `identity`, `last_mount_path` and `last_seen_utc`. Identity is currently the **absolute import-root path**; `import --kind` declares the kind (default `local`) until volume identity is implemented.
2. `folder` gains `source_id` and `path` (POSIX-relative to the source root; `""` is the root folder), unique per `(source_id, path)`. `parent_id` still gives the tree.
3. `import` makes the import root the source root folder (named after the root) and mirrors the directory tree below it; each asset's `folder_id` points at the folder for its own directory. Re-importing the same root reuses the source and folders.
4. `update` files newly found assets into the same tree and refreshes moved assets' `folder_id`.
5. **Offline is not missing.** A source whose `last_mount_path` is absent (an ejected disc, an unplugged drive, a disconnected share) is skipped by `update`, reported as `offline`, and its assets are never marked `missing`.
6. **Collections stay separate** from folders: `collection` + `collection_asset` is many-to-many and holds manual sets/albums (implemented in D25); Smart Collections store rule definitions (an `AssetQuery`-shaped predicate over format, capture date, lens, etc.). Smart Collections are implemented in D35 (v6).
7. **Device provenance (v5).** A source also records `device_id` (the volume or share root: `/` for the boot volume, `/Volumes/<name>`, `/mnt/<name>`, `/media/<name>`, a Windows drive prefix or UNC share) and `device_label` (`This Mac`, `NAS`, `DVD_01`, ...). Both are derived heuristically from `last_mount_path` with no filesystem call (`device_of`), refreshed by `ensure_source`/`touch_source`, and `Source::device()` falls back to the same derivation for pre-v5 rows. The UI groups source roots under one header per device, so an import from this Mac is visibly "This Mac" rather than an unqualified top-level folder. The header is an accordion: its arrow collapses the section, and clicking the device name selects every asset from every source on that device (`AssetQuery::source_ids`).

Rejected: mirroring the filesystem for every catalogued path with no source concept (unstable across mounts, and it cannot tell an offline disc from deleted files); and reusing `folder` as a many-to-many grouping (that is what collections are for). Also rejected for now: making the source the device itself with the chosen folder as a path inside it. The import root stays the source identity until stable volume identity exists, so a second import from the same device creates a second source under the same device header.

Status: **schema v4/v5 and the import/update wiring are implemented and tested** (`source` with `device_id`/`device_label`, `folder.source_id`, `folder.path`; `import --kind`; offline sources in `update`; the UI groups source roots by device). D143 adds the source command and desktop management. D146 adds subfolder commands. Open: volume UUID/hardware identity. Manual Collections are implemented in D25 and Smart Collections in D35. Legacy `.ivc` import must map `FSM!` into the same tree or keep it as a separate unsourced hierarchy.

## D22. Native macOS menu bar via `muda` (2026-10-23)

Context: The owner asked to move the Import/Update actions out of the in-app egui menu bar and into a real OS menu. On macOS that means installing an `NSMenu` on `NSApp.mainMenu`. eframe/egui has no built-in native menu installation API in the version used; `rfd` covers file pickers but not menus.

Decision:
- Add `muda` (Apache-2.0/MIT) as a GUI dependency to `icatalog-ui` only. It is allowed for L4 per the layer rules (added to `GUI` list in `crates/icatalog-cli/tests/layers.rs`). No other crate may depend on it.
- On **macOS only**, build an `NSMenu` with an app menu (Quit) and a **File** menu containing **Import…** and **Update**, install it via `menu.init_for_nsapp()`, and forward clicks through `muda::MenuEvent` to the UI thread with `egui::Context::request_repaint()`. Menu item ids are `file.import` / `file.update`.
- Keep the existing in-app egui `MenuBar` as a fallback when the native menu cannot be installed or on non-macOS platforms.
- The actions remain engine commands (`import`/`update`) dispatched the same way as before; only the menu host changes.
- After installation, set both the top-level application menu item's title and its submenu title to **iCatalog**, using `icatalog_catalog::APP_NAME` shared with the window title and runtime messages. AppKit may replace the item title with `icatalog-ui`; changing only the submenu title leaves that executable name visible. The native smoke test checks the visible application menu name against the same constant.

Status: Accepted (macOS native menu installed; other platforms fall back to in-app menu).

## D23. Atomic engine commands and bounded desktop work (2026-10-24)

Decision: each engine command runs in a deferred SQLite transaction. Success commits; a returned error, escaped panic, or failed commit rolls back. This covers earlier writes in the same command (including keyword changes before rating validation). Import/update still report recoverable per-file skips in a successful outcome; a fatal command error rolls back the whole command. `update` propagates catalogue write errors instead of counting them as skips. It also prepares a replacement thumbnail before changing the asset and retries thumbnails whose stored size/time marker is stale, closing two routes that previously paired a new asset hash with an old thumbnail. Sync keeps its separate backup/verify/swap protocol, not this transaction wrapper. Shell panic messages no longer claim that every previously completed action was undone.

Desktop import/update/edit run one at a time on a worker with its own engine context. The UI polls completion, shows a busy indicator, disables overlapping edits, and defers window close while work runs. Database refreshes wait until completion. Grid/list drawing uses visible rows; only visible and selected thumbnails stay cached, including failed/missing-thumbnail attempts to avoid retrying every frame. Catalogue refresh failures preserve prior results and report the error. Invalid catalogue startup returns failure.

Validation: regressions for panic-after-write, commit failure, invalid rating after keyword writes, startup/refresh errors, background outcomes, and viewport thumbnail bounds. `task test:scale` checks 10,000 generated PNGs through import/browse/search/edit/update/reopen/integrity validation, plus a separate 10,000-asset HTTP snapshot round trip. Synthetic sync thumbnail blobs test transport size, not decoding.

Limits: asset rows are still fetched together; visible thumbnail decoding stays on the UI thread; progress is a busy indicator, not per-file progress or cancellation. No new schema or sync protocol; D20, legacy import and wasm remain pending (manual Collections landed in D25; Smart Collections in D35).

## D24. Automated UI verification (2026-10-24)

Use the matching `egui_kittest` 0.36.2 dev dependency to drive the real eframe App with pointer/key events and render deterministic image comparisons. Keep ordinary interactions in the workspace gate; GPU snapshots and native macOS smoke tests are separately named tasks. Tests generate their own catalogue/media and validate persistent results, not just button state. Screenshot baselines require explicit regeneration and visual review; CI never updates them.

Native coverage launches the production binary and uses macOS System Events through a Rust test driver for menu Update, picker cancellation and Command-Q. It runs on a logged-in Mac with explicit OS permissions, separate from headless PR CI. Current coverage does not include choosing a folder in the native picker or Windows/Linux native shells. Custom tiles, rating/label choices and text fields now expose accessible names. Native Import/Update menu items disable while a worker is running, matching the in-app fallback.

The native driver isolates a copy of that binary in a temporary app bundle with a unique executable name and bundle identifier, and guards its PID reference. This addresses an Update smoke timeout when another unbundled iCatalog was running: System Events reported that instance's old application-menu title and the smoke child received no Update event. The driver waits for foreground/menu readiness, opens File before selecting items, retries Escape while the picker opens/dismisses, and saves stage diagnostics on success, failure and timeout. SQLite checks verify the added asset and reopen the catalogue after quitting.

Linux CI's first visual run found two failing pixels in each of `catalogue-narrow` and `catalogue-collection-counts`: the same clipped green-thumbnail locations had a red-channel difference of 2/255 between Mesa and Metal; all other channel differences were at most 1/255. The measured YIQ distance passes at 1.0. Use 1.0 only for these two snapshots on Linux, retaining 0.6 everywhere else and a zero failed-pixel allowance. The screenshots and difference images were inspected; no baselines were replaced or geometry changes accepted.

Status: local headless interactions, current 17 visual baselines and native macOS smoke verified (later native Update timeout remains recorded in the devlog). Hosted workspace and Linux visual checks passed with the measured tolerance adjustment (run 40751633405). Self-hosted execution remains unverified. No schema or command-engine changes.

## D25. Manual Collections across engine, CLI and desktop (2026-10-26)

Manual albums use the existing v1 `collection`/`collection_asset` tables; no schema migration or dependency is needed. One engine command, `collection`, declares an `action` parameter (`list`, `create`, `show`, `add`, `remove`), plus `name`, collection `id` and asset `asset` as appropriate. The CLI follows the existing catalogue-first convention: `icatalog collection <catalogue> <action> [options]`. The CLI parses the action; all validation and writes stay in the engine's atomic dispatcher.

Collection ids are authoritative; display names may repeat, matching the existing schema. New names are trimmed, limited to 1-1024 UTF-8 bytes and reject control characters. Membership is many-to-many and add/remove are idempotent; missing collection/asset ids return actionable errors. Membership changes preserve assets, paths and source/folder assignments. `list`/`find --collection <id>` compose membership with existing search/annotation filters and limits through `AssetQuery::collection_id`.

The desktop sidebar creates collections through a modal (D26) and selects collections; membership uses drag-and-drop and asset context-menu actions (D27). Search applies within the selected collection. All writes use the same background worker and engine command as other edits; controls disable while busy and failed writes are reported. Removing a selected asset from the active collection refreshes the view and clears that selection. Tests cover persistence/reopen, overlapping membership, idempotency, invalid inputs, filter composition, failed writes and real-widget interactions.

Status: implemented. Delete and collection-specific conflict merging remain future work; renaming landed in D36, multiple-asset selection landed in D29 and Smart Collections in D35. Collection writes now use the D20/D44 revision-checked user-edit protocol.

## D26. Create Collection modal (2026-10-26)

The sidebar's **New Collection…** button opens egui's built-in `Modal` with a focused Name field and Create/Cancel buttons. Enter submits, while Cancel, Escape or a backdrop click dismisses without writing. Create disables for blank names. A pending creation keeps the modal open with controls disabled until the engine worker finishes. Success closes and clears the dialog; an error keeps the entered name and displays an inline error for retry. Native menu actions are disabled and queued Import/Update events ignored while the modal is open.

This is shell state only: creation still dispatches the D25 `collection` command with `action=create` through the existing background worker and atomic transaction. Tests cover modal dismissal, background input blocking, Enter submission, pending controls and error recovery; the visual suite includes a populated creation modal. No new dependency or schema change.

Status: implemented.

## D27. Collection drag-and-drop and asset context menus (2026-10-26)

Grid tiles and list rows support dragging one asset onto a sidebar collection. The drag selects the source asset and carries a typed asset-id/name payload; the target highlights with a copy cursor and release dispatches `collection action=add`. Membership is added without moving folders or removing other memberships. Escape or release outside a collection cancels without writing. A filename follows the pointer as drag feedback. Collection rows and their selection/drop highlights span the sidebar's available width; names stay left-aligned and truncate. Clicking the sole selected collection clears the collection filter and returns to All while preserving search text; D28 adds modifier-based selection of several collections. Each collection is a single row without per-row membership buttons; add/remove uses drag-and-drop and the asset context menu (updated 2026-10-27).

Right-clicking a grid/list asset selects it and opens the Collections menu. Each collection offers Add to or Remove from according to membership (updated to tri-state checkboxes across the current selection in D29). Actions identify the right-clicked asset, including when a different asset was previously selected; removing from the active collection refreshes the view and selection. An empty catalogue offers a hint to create a collection first. The menu scrolls when needed.

Both gestures dispatch the D25 engine command on the same atomic background worker. Membership actions disable while busy or while the creation modal is open; a new worker/modal clears any active drag payload. Command failures surface in the status bar. Tests drive real pointer events in both views, repeated drops, invalid/cancelled drops, right-click targeting, active-collection removal, blocked writes and failed drops. Visual baselines cover the context menu and hovered drop target. No schema or dependency change.

Status: implemented.

## D28. Select multiple collections (2026-10-27)

The collection sidebar supports Shift-click ranges and Ctrl-click individual toggles, with ⌘-click supported on macOS. Shift uses the most recent plain/Ctrl/⌘ click as its anchor and selects the inclusive range in displayed name/id order; repeated Shift-click can extend or shrink it. Ctrl/⌘+Shift-click adds a range to the existing selection. With no valid anchor, Shift selects the clicked collection. A plain click focuses one collection, including from a multiple selection; clicking the sole selected collection again or toggling off the last collection returns to All. Folder/device/All browsing clears the collection range anchor. Search text is preserved.

Selection is pure shell state. The catalogue query adds `AssetQuery::collection_ids`, matching membership in any selected collection with EXISTS so shared assets appear once, with normal filtering and paging. An empty list matches nothing and no list leaves the query unrestricted. The existing single-id filter and CLI remain unchanged; multiple query fields are ANDed. Lists larger than 32,000 ids return an actionable InvalidQuery error to bound SQL/parameter allocation. No schema migration or dependency is needed.

Dropping still adds to the one target collection. Context-menu removal affects only the named collection; an asset remains visible when it belongs to another selected collection. Tests cover duplicate-free/filterable/paged query results and hostile/excessive ids, real grid/list modifier gestures, range shrink/extension, anchor reset, search, empty collections, targeted drops and overlapping membership removal. A ninth visual baseline shows multiple selected collections.

Status: implemented.

## D29. Collection membership checkboxes for asset selections (2026-10-27)

The asset context menu contains a **Collections** submenu with one checkbox per manual collection. Its state summarizes membership across the current asset selection: checked when every selected asset is a member, unchecked when none are, and indeterminate when membership is mixed. Right-clicking an already selected asset preserves that selection; right-clicking an unselected asset makes it the sole target.

Clicking an unchecked collection adds all selected assets. Clicking a checked collection removes all selected assets. Clicking an indeterminate collection adds only the missing assets, making the selection fully checked. Changes use the existing atomic `collection` command's batched `assets` parameter and background worker. No schema or dependency change.

Membership reads use one bounded catalogue query and are cached by the selected asset ids until a catalogue refresh or command invalidates them. Open-menu redraws reuse the cache, and a running worker blocks membership reads. Read errors disable the actions; explicitly reopening the menu retries a failed read.

Tests cover all three membership states and actions in grid and list views, right-click targeting, disabled/busy states and failed writes. The context-menu visual baseline shows the nested menu and mixed state.

Status: implemented.

## D30. Collection asset counts in the sidebar (2026-10-27)

Each manual Collection row in the left panel shows its number of member assets at the trailing edge. Counts cover the whole catalogue rather than the current view, and empty collections show zero. The count is display-only and does not change the row's accessible name or the context submenu. A grouped catalogue query supplies counts and the normal UI refresh keeps them current after membership changes. No schema change or dependency is needed.

Rows reserve the count's measured width before truncating the name, keeping a gap even for long names. Both use the same selectable-button font and resolved text color for normal, hovered and selected states. Layout regression tests cover narrow rows, long names and multiple-digit counts; a visual baseline covers selected and empty long-name collections.

Status: implemented.

## D31. Apply asset orientation to thumbnails (2026-10-27)

Thumbnail transforms live in `icatalog-media` and use the existing `image` dependency. All eight EXIF orientation values are supported, including mirror transforms. Invalid or absent values leave pixels unchanged. `thumbnail_jpeg_with_orientation` resizes first and transforms the small image before encoding; generator version 2 records oriented geometry and sets `orientation_applied` for valid values, including identity. Source files, asset dimensions and the stored EXIF orientation retain their original values.

The existing import/update commands pass the orientation from the metadata they store, including the selected RAW container/preview metadata. On changed files, absent or unreadable EXIF clears stale extracted metadata so a previous orientation cannot be applied to a replacement thumbnail; user annotations are preserved. Unchanged files retain their existing thumbnails.

Desktop texture loading uses `decode_rgba_with_orientation` with stored asset orientation only when `orientation_applied` is false. This makes older catalogues display correctly without source media, a rescan, a database rewrite or a schema migration. Already oriented thumbnails bypass the fallback. Grid and details reuse the same texture. No new command, dependency, Taskfile task or sync protocol is needed.

Synthetic tests verify pixel positions for all eight transforms, encoded geometry and resize bounds, hostile orientation values, JPEG import/update/reopen and lost/malformed EXIF, RAW metadata selection, and old/new thumbnail display in the real UI without double rotation or catalogue writes.

Status: implemented.

## D32. Metadata rows in List view (2026-10-27)

Each List asset is a row with a left thumbnail and three aligned columns: filename/rating/capture and modification dates/filesize; document type/camera/lens/focal length; dimensions/colour model/ICC profile description. Missing metadata is explicit; long text truncates with tooltips. Modified timestamps use UTC and capture timestamps retain the stored local value. List uses the browsing width with an optional Details inspector; narrow windows and an open inspector scroll horizontally. Existing selection, rectangle selection, drag/drop and context actions apply to the whole row. Visible/selected thumbnail and metadata caches stay bounded and refresh after commands.

The existing media stack reads source colour headers and embedded ICC descriptions (v2 `desc`, v4 `mluc`, with bounded offsets/counts/text). Import and changed-file Update store UTF-8 display strings in `metadata_raw` under scheme `image_info`, keys `color_model` and `icc_profile`, sequence zero. Empty values mean unavailable and clear stale data. Update backfills absent entries even when file size/mtime are unchanged; matching content hashes preserve thumbnail bytes. RAW preview colour does not describe the source RAW and is left unavailable. No new schema, dependency, CLI command or Taskfile task is needed.

Tests cover populated/missing metadata, layout, edit refresh, source colour/profile import/update/backfill/reopen, profile removal, malformed/truncated ICC data and existing grid/list gestures/viewport bounds. Visual baselines include populated and narrow List rows.

Status: implemented.

## D33. Readable desktop typography (2026-10-27)

The desktop used default small, subdued text plus hard-coded 11 pt grid captions and 12 pt dimmed List metadata. Use one UI-only typography configuration for both themes: 15 pt body/buttons/captions, 14 pt metadata/monospace, 13 pt small text and 20 pt headings. Normal, secondary and selected text use tested contrast of at least 4.5:1 against their relevant backgrounds; disabled controls retain egui's disabled treatment. List metadata no longer receives an extra dimming multiplier. Grid captions reserve their resolved line height; List rows use 136 logical points and a minimum content width of 840 points, with more width assigned to dates.

Keep egui's bundled fonts and theme-specific atlas gamma. Enable font hinting and disable subpixel binning (fractional glyph variants), which egui documents as a possible source of blur. Leave physical display scaling to eframe; never force 1 pixel per point on Retina displays. No new assets, dependencies, engine commands, schema or Taskfile tasks are needed for this presentation change.

Tests cover contrast, non-overlapping metadata/caption bounds and selection in dark/light themes at 1×/1.5×/2×. Existing interaction and screenshot checks remain the gate, supplemented with light and Retina List baselines. Native monitor transitions and Windows/Linux appearance remain manual validation work.

Status: implemented.

## D34. Build and attach native desktop packages on release publication (2026-10-28)

The owner requested release-triggered builds for Windows 64-bit, Windows ARM, macOS ARM only, and Debian/Fedora/Arch Linux. Interpret Windows ARM as ARM64 and Linux as x86-64. Package both existing interfaces: the `icatalog` CLI and `icatalog-ui` desktop app. macOS Intel/universal release builds are no longer targeted.

Use GitHub Actions `release: published`, covering stable releases and prereleases published from drafts. A manual dispatch builds the selected ref and retains workflow artifacts without publishing by default. An optional existing `release_tag` enables recovery uploads: validate the tag and existing release, resolve its exact commit, and use that application source for every build/install job while overlaying `packaging/` and `Taskfile.yml` from the dispatched workflow revision. This applies package fixes without moving tags or deleting releases. Validate the tag against matching CLI/UI Cargo versions, then use the pinned Rust toolchain and locked dependencies. Native runners build Windows x64/ARM64 ZIPs and a macOS ARM64 `.app` + CLI tarball. Explicitly install Go 1.25.10 before compiling Task 3.53.1 on every runner; runner images need not include Go. Ubuntu 22.04 builds the Linux binaries with a glibc 2.35 baseline; FPM 1.17.0 creates Debian, RPM and Arch packages with explicit runtime dependencies and a desktop launcher. Arch dependency constraints contain no whitespace (`glibc>=2.35`); generated `.PKGINFO` is checked before upload, with synthetic archive regressions for malformed or missing constraints. No new application crate or engine command is needed.

Windows links the MSVC runtime statically. The macOS app is ad-hoc signed; Developer ID signing/notarization and Windows publisher signing remain open. Only the final upload job gets repository write access. After all builds and clean Debian 12/Fedora 43/Arch package installation checks pass, it attaches all six assets and SHA-256 checksums to the existing release. Reruns replace same-named assets.

`task release:build`, `release:package` and `release:test` are the documented command surface. Regression tests verify tag matching, unsupported targets/missing binaries and executable contents of extracted desktop archives. Workflow smoke checks run the installed/extracted CLI against a synthetic catalogue and check Linux ELF dependencies; graphical desktop operation is not claimed. NAS musl/Docker packaging and wasm were separate planned work at D34; D58 adds musl CLI tooling.

Status: local workspace, visual, archive/version and Arch metadata regression checks passed. After correcting missing Go and Arch's spaced dependency, hosted recovery run 40751654218 passed all four builds, Debian/Fedora/Arch installations and final upload to v0.1.0. All six published asset digests were checked against SHA256SUMS; the checksum manifest's own digest also matches GitHub's recorded value.

## D35. Smart Collections with typed, live AND rules (2026-10-28)

The owner requested Smart Collections next after resolving the native smoke timeout. Extend the existing `collection` command with `create-smart`, `rules` and `set-rules`; keep `show` and `list`/`find --collection` shared with manual collections. `collection list` identifies the kind. Rule replacement is explicit and clears omitted rules; an empty predicate is rejected. Manual collections keep their existing behavior and cannot be converted through these commands.

Schema v6 adds a `smart_collection` row keyed by collection id with optional typed fields: format, inclusive local capture-date bounds, camera make/model substring, lens substring, minimum rating, exact label, exact keyword and filename/path substring. All filled fields must match. SQLite's ASCII case folding applies except for exact case-sensitive keyword names. Dates use real `YYYY-MM-DD` calendar dates; rule strings are bounded to 1024 bytes and reject controls. Missing metadata does not satisfy its rule; absent annotations count as rating/label zero. There is no stored SQL, recursion, OR grouping, media-file access or materialized smart membership. Existing manual memberships and asset identity survive migration; v6 is no longer available for the proposed D20 annotation revision.

Catalogue SQL evaluates membership consistently for browsing, selected-asset memberships, counts and deduplicated mixed manual/smart unions before paging. Manual counts retain indexed membership counts. Triggers guard manual membership insert/update against Smart Collections; catalogue and engine add/remove reject computed membership. Atomic engine dispatch covers creation and rule replacement, including rollback on failed rule storage.

The existing creation modal offers a Smart Collection checkbox and rule fields. Sidebar rows use a (Smart) suffix and live counts; right-click Edit Rules… opens the same modal (the name is editable as of D38). The background worker handles all writes, preserving inputs/errors for retry and blocking cancellation while pending. Search/modifier selection remain shared. Smart rows accept no membership drops and are omitted from manual membership checkboxes. Rules now travel through D20/D44 Collection deltas and catalogue downloads.

Tests cover migration/reopen, every rule type and missing data, literal hostile text, invalid dates/ranges/bounds, live annotation changes, counts, mixed unions/paging, failed-create/rule rollback, engine/CLI browsing, whole-snapshot sync, real-widget create/edit/cancel/failure/retry/busy behavior and membership gesture restrictions. Visual checks cover the creation modal and Smart Collection browsing/editing.

## D36. Rename manual and Smart Collections (2026-10-28)

The owner requested that all collections be renameable. Add `rename --id <collection> --name <name>` to the existing `collection` command and expose Rename… on every sidebar row's context menu. The standalone Rename action applies to either kind; D38 also allows renaming from the Smart Collection editor. Reuse creation-name validation (trimmed, 1–1024 UTF-8 bytes, no control characters); repeated names and renaming to the same name remain valid.

The catalogue updates only `collection.name`; the engine's existing transaction rolls back failed writes. IDs, manual memberships, smart rules, counts and active selection remain unchanged. The sidebar reorders by name on refresh. No migration, dependency or new command id is needed.

Reuse the collection modal/worker, with the current name focused and selected for replacement. Rename/Enter submits; Cancel/Escape/backdrop dismisses without writing. Empty names disable Rename. Pending controls/cancellation are disabled. Errors preserve the entered name and select it again for retry. Native Import/Update remain blocked while the modal is open.

Tests cover both kinds, persistence/identity/membership/rule preservation, duplicate names, invalid input, failed-write rollback, CLI invocation, and real-widget grid/list rename, selection/count preservation, context-menu refresh, cancellation, invalid UTF-8-byte length, failure/retry and blocked writes. Reviewed screenshots cover the sidebar menu and rename modal. Collection names now travel with D20/D44 Collection deltas, using per-Collection revisions.

## D37. Preview unsaved Smart Collection rules (2026-10-29)

The owner requested live match counts and readable rule summaries after a rated photo was excluded by a higher minimum combined with a camera rule. Preserve D35's AND semantics and add the read-only `collection preview-smart` action, accepting the same nine rule options without a collection name/id. Return a catalogue-wide count and a plain-language AND summary. Validation is shared with create/set-rules; empty or invalid predicates return an error.

`count_smart_matches` binds an unsaved rule row through a CTE and reuses the saved membership SQL predicate. It performs COUNT(*) without loading assets, writing temporary collections or changing the schema. CLI and GUI dispatch the same collection command.

The desktop Create/Edit Rules modal previews after a 200 ms typing pause on a separate background worker. A changed draft immediately hides its previous result; one query runs at a time and stale responses are discarded. The count explicitly covers the whole catalogue, independent of sidebar/search filters. Invalid rules/read errors show an unavailable message rather than zero matches. Long summaries scroll in a bounded region so all fields and buttons fit 800×600. Save/cancel and pending-write safeguards remain shared with the existing collection modal.

Tests cover preview/saved-count parity across every rule, read-only engine/CLI previews, validation, real-widget live changes, zero results, long-summary layout, cancellation and stale in-flight responses. No schema, sync protocol, dependency or command id changes.

## D38. Edit Smart Collection names and open rules with a double-click (2026-10-30)

The owner requested editable names in the Smart Collection editor and double-click access to its rules. Enable Name in the shared Edit Smart Collection modal and use Save (or Enter from Name) to submit the name and complete rule set together. Extend `collection set-rules --id …` with optional `--name …`, preserving the current name when omitted. Reuse creation/rename name validation and the existing per-command transaction; a validation/storage failure preserves both the old name and rules. IDs, asset identity and selection stay stable; membership/counts reflect the saved rules. No schema or dependency change.

A double-click on a Smart Collection sidebar row selects that collection and opens the same editor as right-click Edit Rules…. It takes precedence over the second single-click toggle; D40 also defers deselection from the first click on an already selected Smart Collection. D41 later adds Rename on manual-collection double-click; opening an editor is blocked during a pending command or another modal. Controls and dismissal disable while saving; errors preserve both name and rules for retry. Existing standalone Rename remains available for both kinds.

Tests cover atomic name/rule rollback and optional-name compatibility, CLI invocation, real-widget double-clicks in grid/list with native-like timing, manual rows, save/Enter/cancel/reopen, blank/invalid names, failed-save retry and busy controls/opening. The editable-name and Save-button screenshots are reviewed.

## D39. Respect macOS double-click timing (2026-10-30)

A reported Smart Collection double-click still selected/deselected the row. Fast native double-clicks and the existing 60 Hz widget test worked, but egui used its fixed 300 ms interval instead of the macOS preference. Initialize shell input options from the safe AppKit `NSEvent::doubleClickInterval` API. If AppKit returns an invalid/zero interval (as in headless initialization), use 500 ms. Other platforms retain their existing input settings. This applies consistently to egui double-clicks, including Smart Collection rows and text editing. No dependency, engine, schema or command changes.

Tests cover application/fallback of the native preference, invalid values, 400 ms-separated collection clicks with a 600 ms preference, and native-style press/release events batched into the same frame. Existing grid/list, selection, busy and modal guards remain in place.

## D40. Keep Smart Collection selection stable during double-clicks (2026-10-30)

The owner observed that the editor opened but an already selected collection briefly deselected between the two clicks. A regression test reproduced the first click switching to All. Defer only the plain-click deselection of an already solely selected Smart Collection until the configured double-click interval expires. Selecting a different collection and modifier gestures remain immediate; D41 extends the delayed deselection to manual rows as well. The double-click cancels the pending toggle and opens the editor with the collection and asset selection intact.

This is pure shell gesture state, using egui's event clock and D39's interval. A later pointer press, keyboard/scroll action, navigation, modal or pending command cancels obsolete deselection; a completed single click still returns to All. Request a repaint when the timer commits so the row and asset view refresh together. No engine, schema, dependency or command change.

The grid/list regression checks the state between clicks, asset selection, editor opening/cancellation, actual single-click deselection, navigation cancellation, immediate modifier toggles and Escape cancellation. It failed before the fix.

## D41. Open Rename by double-clicking normal Collections (2026-10-30)

The owner requested double-click access to Rename for normal (manual) Collections. Route their sidebar double-clicks to the existing Rename modal/command, while Smart Collections retain Edit Rules. Select the targeted collection, focus/select its current name, and preserve D36's validation, Rename/Enter, cancellation and pending/error safeguards.

Extend D40's delayed plain-click deselection to both kinds so an already selected normal Collection does not flash through All between clicks. New selections and modifier gestures remain immediate; opening dialogs remains blocked by pending commands or another modal. Reuse the existing command/worker; no engine, schema, dependency, CLI or Taskfile surface changes.

Grid/list real-widget tests use native-like click timing and cover unselected/selected targets, stable asset selection, focused replacement, Rename/Enter/persistence, Cancel/Escape and busy opening. Existing drag/drop, modifiers and rename failure/retry tests stay green.

## D42. Full-width Folders navigation (2026-10-30)

The owner requested full-width accordion headers and All/Unassigned buttons. Use selectable rows filling the available sidebar content width, with names aligned left. Device and folder names fill the remaining width after their existing disclosure arrows and indentation; selection highlights and click targets extend to the right edge. Long names truncate and expose their full text on hover. Disclosure arrows still only expand/collapse, and selecting a device still opens its section.

This is shell layout only; no engine, schema, dependency or command/gate surface changes. Real-widget tests cover right-edge selection, long-name bounds, nested folders and independent disclosure behavior at narrow/normal sizes, both themes and 1×/2× scales. Reviewed screenshots cover the wider rows and device sections.

## D43. Browse selected folders recursively (2026-10-30)

The owner requested recursive folder browsing. Selecting any folder in the desktop shows assets directly assigned to it and all descendants in grid/list, including collapsed branches and descendants of folders with no direct assets. Search narrows that subtree; selecting a child narrows the scope again. Disclosure arrows change only expansion state, preserving the current asset view and selection. All, Unassigned, device and collection scopes retain their behavior.

Add an opt-in `AssetQuery::folder_recursive` boolean and enable it in desktop browsing. The catalogue SQL follows `folder.parent_id` in a recursive CTE with `UNION` over folder ids as its seen-set, preventing cycles and duplicate assets. It uses the existing parent index and applies subtree membership alongside other filters before ordering/paging. Folder names and path prefixes are not hierarchy tests; browsing needs no original media. Exact-folder queries remain the API default, Unassigned takes precedence and recursion without a folder id has no effect.

This extends the existing read-only browsing query; the shell holds selection/expansion state only. No new command, CLI surface, schema, dependency or Taskfile gate is needed. Synthetic catalogue tests cover direct/child/grandchild membership, unrelated roots/sources and similar paths, empty/missing folders, filter composition/paging, self/multi-folder cycles and a 2,000-level tree. Real-widget grid/list tests cover collapsed descendants, search/clear, annotation edit persistence, child navigation, stable asset selection while expanding/collapsing, empty parents/leaves and existing navigation scopes.

## D44. Implement D20 with Collection edits and pull-only previews (2026-10-30)

The owner requested D20 and explicitly chose to sync Collection edits as well as annotations. Schema v7 implements server-authoritative media/metadata with user-edit deltas keyed by stable asset/Collection UIDs. Existing Collection UIDs derive deterministically from catalogue ID and numeric ID; new Collections use random 128-bit UIDs. Local numeric IDs are never wire identities.

Choose whole-asset rating/label/keyword revisions and whole-Collection name/rule/manual-membership revisions. Compare-and-swap rejects stale entities while applying independent entities in the same atomic batch. Missing assets/members conflict. Already-present desired values are successful no-ops, making lost-response retries idempotent. The initial sync scope covered Collection creation, rename, rules and membership. D125 added deletion and D231 added conversion. New keyword names are sent directly. Captions and other annotation text fields are not part of this upload surface.

A bounded user-state baseline lives inside the replica database. First v2 sync (including upgrade from D18/D19) downloads the server state and backs up the previous local copy without uploading unknown edits. Subsequent sync pushes pending edits before pulling; conflicts print stable keys and preserve drafts in a timestamped backup. Idle sync makes no upload or generation change. Baseline bookkeeping replaces the old best-effort fingerprint sidecar. Triggers advance generation on catalogue-data writes and track revisions transactionally; overflow aborts writes. Established replicas reject media-derived writes, while Collection and annotation editing remains available. `set_annotation` updates existing rows before trying an insert, so replica rating/label edits preserve server-owned annotation text without firing the insert guard. Desktop Import/Update controls follow those restrictions.

Protocol v2 uses bounded length-prefixed binary messages through the existing transport, with no new dependencies. `/info` advertises the version; `/annotations` accepts user edits, `/catalogue` is GET-only (POST returns 405), and `/preview/<sha>` serves referenced JPEG bytes only. Both peers must be upgraded. Discovery, snapshots and previews have distinct size caps; requests have bounded timeouts and no redirects. SQLite `VACUUM INTO` produces consistent snapshots; download checks include foreign keys and header/database-generation agreement. The client reserves the local SQLite writer during sync, flushes verified temp files and distinct backups, then uses the existing close/rename/reopen replacement.

Choose explicit `previews status|generate|external|embed` engine/CLI actions. The preview tier is oriented JPEG, quality 80, maximum long edge 1920 without upscaling, using existing raster/RAW-preview media code. Embedded storage is the default; external NAS storage is `previews/<sha>.jpg`. Conversion verifies all referenced bytes before committing and never removes source/external files. Source content-hash changes invalidate old preview references. `sync --preview <sha>` fetches/cache-checks one referenced preview on demand using GET only and verifies SHA-256 before storing it. GUI full-size viewing and GUI/startup sync remain unbuilt.

Tests cover v6 migration/identity, revision/generation rollback and overflow, media-write restrictions, binary hostility, independent/conflicting replicas, Collection identity collisions, lost-response retry, atomic batch failure, corrupt downloads, first-sync backups, local writer exclusion, preview generation/orientation/portability/conversion failure, HTTP hash checks and cache reuse. The normal workspace gate, opt-in screenshots and `task test:scale` remain the validation surface. No crate, dependency, media codec or packaging target is added. TLS/auth, incremental pulls, per-field merges, preview garbage collection, GUI sync/viewing, wasm and NAS packaging remain separate work.

## D45. Clone a server catalogue directly into a new replica (2026-10-31)

The owner requested a connect/clone command in addition to manual copying. Choose `icatalog clone <new-local-catalogue> --url <server>` in the existing L3 sync registry. It downloads the server catalogue and establishes its replica baseline immediately, so users can edit and upload through normal sync without a separate first-sync setup. No new protocol version, endpoint, schema or remembered server URL. Existing manually copied catalogues keep D44's backup-first initial sync.

Add `Context::for_destination` as an in-memory session carrying the intended path. The CLI chooses it for clone and dispatches the registered command normally, avoiding the usual open/create/migrate step on the destination. Factor download verification and baseline preparation into a shared L3 module used by clone and sync. Both paths enforce the same identity, generation, integrity, foreign-key, authoritative-server and user-state validation, with a flushed same-directory staging file.

Clone requires an existing parent directory and rejects existing destinations (including directories/symlinks) and SQLite journal/WAL/SHM sidecars. After validation it checks again and publishes using a same-filesystem hard link, which fails atomically if a destination appears in the final race window. This requires filesystem hard-link support; an unsupported filesystem returns an error without a partially copied catalogue. The stage is removed and the session reopened on the completed replica. Directory changes are flushed where supported. Download/validation failures leave no destination; publication/flush/reopen errors retain any already-published verified file rather than deleting data. There is no force/overwrite mode or upload; offline clone is an error, while ordinary offline sync retains its deferred behavior.

`task cli:clone` is the matching Taskfile shortcut. The user guide now recommends starting the service and cloning each client, preserving the manual-copy alternative and first-sync recovery instructions. Tests cover actual CLI creation/idle sync/first-edit upload, missing/bad URL/offline behavior without file creation, preserving arbitrary existing files, malformed/stale/mismatched/replica downloads, retry and staging cleanup, existing sidecars and symlinks, destination races, and filesystem-dependent non-UTF-8 path behavior. GUI clone/connect controls remain planned.

## D46. Desktop client Connect/Clone and explicit Sync (2026-10-31)

The owner requested a client sync UI. Add File → Connect to Server… and File → Sync… to native macOS and fallback menus. Connect selects a new local filename and dispatches the existing L3 clone command, then opens the verified replica. Sync dispatches the existing L3 sync command on the background worker. The UI gains a lower-layer `icatalog-sync` dependency and merges registry dispatch engine-first; no transfer/conflict logic is duplicated. No new command id, third-party dependency, endpoint, protocol or schema migration.

Release the desktop SQLite connection before ordinary sync and block reads/writes while the worker runs, so replacement works on Windows and the desktop cannot keep displaying the replaced inode. Reopen afterward even on failure, clear caches and refresh the active catalogue. A reopen failure blocks catalogue actions and offers retry. The worker uses destination-only context for cloning; failure never opens or migrates an existing target. Closing the window is prevented during a running operation; transfer cancellation and automatic startup/background sync remain deferred.

Require acknowledgement of first-sync backup behaviour for manually copied/untracked catalogues. Preserve dialog inputs on error, show progress without invented percentages, and keep complete selectable/scrollable command results including offline deferrals, backups and conflict keys. Save local server addresses in optional bounded UTF-8 `<catalogue>.sync-url` preferences using a flushed staged write and atomic rename. Preferences are outside synced SQLite; successful clones and sync attempts remember addresses, failed clones preserve the active connection. Preference errors remain visible separately from transfer outcomes. CLI commands still require `--url` and do not read these UI settings.

Tests exercise the actual widgets and HTTP commands for cloning, first edits, incoming changes, idle sync, settings/restart, refusal/retry, first-sync acknowledgement/backups, offline retry and conflicts. Existing UI interaction/visual and workspace gates remain the validation surface; native smoke checks cover File entries and Connect cancellation. Full-size previews, TLS/auth and NAS packaging remain separate work.

## D47. Roomier Details inspector and app dialogs (2026-11-01)

The owner requested more padding in the Details inspector and dialogs, excluding the thumbnail pane. Keep spacing local in a UI-only `spacing` module rather than changing egui's global style. Inspector content gains a 6-point inset, 8-point vertical/10-point horizontal item gaps and additional space around section separators. Wrap annotation control rows and scroll the inspector vertically so short windows retain access to editing.

Collection creation/rename, Smart rule editing and Connect/Sync modals use 12-point inner margins, 8-point vertical/12-point horizontal item gaps, 8×4-point button padding and extra separation before actions. Smart rule grids use 16-point column/6-point row gaps to keep the full form and actions within 800×600. Connect/Sync separates the address from the operation description. Native OS file/folder pickers retain system spacing. Font sizes, sidebar and grid/List density, commands, catalogue schema and sync behavior are unchanged.

Rename and Edit Smart Collection place Name beside its field. Edit Rules shares the measured rule-label column width so Name and the rule inputs align; New Collection keeps its existing stacked Name layout. Focus, selected-name replacement and save/cancel behavior are preserved.

Real-widget checks cover both themes at 1×/1.5×/2×, inspector row gaps and persisted keyword edits after scrolling a short window, Smart rule columns and complete form bounds, and long first-sync diagnostics with reachable actions. Reviewed screenshots cover inspector metadata/scrolled content and the affected dialogs. The existing Taskfile command and gate surface is unchanged.

## D48. Reusable Rules fieldset in Edit Rules (2026-11-01)

The owner requested a fieldset around the Edit Rules instructions and nine rule inputs, with a Rules legend. Add a UI-only `fieldset::show` component: a non-collapsing, theme-styled outline interrupted behind a real legend label, inset contents, an accessible labelled Group, and the usual inner value/response returned to the caller. Draw the open outline without painting over the parent's background. No dependency, engine command or catalogue change.

Use the component only in Edit Smart Collection. Name remains above the fieldset; the live match count/summary and actions remain below it. Widen the editor's content from 440 to 464 logical points to accommodate the horizontal insets while preserving input widths and Name/rule input alignment. Creation and Rename retain their existing layouts. Keep the complete editor and actions within 800×600.

Real-widget checks cover the accessible group containing exactly the instructions and rule controls, Name/preview/actions outside it, input alignment and viewport bounds in both themes at 1×/1.5×/2×. Existing rule editing/validation/save/cancel checks exercise the grouped inputs. Screenshots cover dark and light editors and a live empty-match preview. Taskfile commands and gates are unchanged.

## D49. Collections fill the remaining sidebar (2026-11-01)

The owner requested removal of the standalone n assets footer beneath Collections and use of the remaining sidebar height for Collections. Remove that label and its separator. The collection scroll area fills its available width/height instead of shrinking to content or stopping at the former 180-point cap. Keep the New Collection button above the scrolling rows; per-Collection member counts, selection and scrolling behavior remain intact.

This changes only shell layout, with no engine/command/schema/dependency or Taskfile surface change. Real-widget checks cover shorter/taller windows, both themes/display scales, rows beyond the old cap near the sidebar bottom, scrolling to and selecting a later Collection and retained member counts. Reviewed screenshots cover the removed footer and an expanded populated list.

## D50. Dialog title-bar close controls (2026-11-01)

The owner requested an X at the top right of dialogs. Add a UI-only shared `dialog::header` with the existing title and a right-aligned 24-point button. Paint the X using strokes so it does not depend on font glyph coverage; expose the accessible name and tooltip Close dialog. Use it in New Collection (manual/Smart), Rename, Edit Smart Collection, Connect and Sync.

The X takes the existing Cancel/Close dismissal path, discarding unsaved drafts without dispatching an engine/sync command. Combine header/footer close clicks so the footer cannot overwrite a header click. Like Cancel/Escape, closing is disabled while a collection write or clone/sync is pending; the X does not imply transfer cancellation. Result/error dialogs can close normally. Native OS file/folder pickers retain their system controls.

Real-widget checks cover top-right placement in both themes/scales, pointer and accessibility activation, discarded names/rules, reopening, Connect/Sync drafts/errors/results and unchanged preferences/catalogues. Existing blocked-worker tests also attempt the disabled X during creation, rename, rule saving and sync. Reviewed screenshots cover each modal. No command, schema, dependency or Taskfile surface change.

## D51. Shared middle-truncating path label (2026-11-01)

The owner requested middle truncation for the right-hand Details path and a shared component. Add the UI-only `middle_ellipsis::label`: a single-line label fitted to the available width using actual font measurements, retaining both ends around … when necessary. Short text stays complete. Split only at UTF-8 character boundaries; if even the ellipsis cannot fit, leave the row empty instead of expanding the panel. Keep the complete value in its hover tooltip and accessible label.

Use it for the asset path in the Details inspector in Grid and List. This is presentation only: no engine command, catalogue/schema, dependency or Taskfile surface change. Headless checks cover Unix/Windows/Unicode paths, empty/tiny/large widths, single-line layout, full accessibility and hover text, and real inspector bounds in both themes at 1×/1.5×/2×. Reviewed screenshots cover long paths in both themes.

## D52. Shared human-readable desktop file sizes (2026-11-01)

The owner requested a friendlier size display in Details. Move List's existing file-size formatter into the UI-only `formatting::file_size` helper and use it in both views. Keep the existing binary units: B below 1024, then one decimal place with KiB, MiB, GiB and larger units through EiB. For example, 1572864 bytes displays as 1.5 MiB. Missing or negative sizes display — instead of implying an empty file; known zero displays 0 B.

This changes presentation only, with no command, schema, dependency or Taskfile surface change. Tests cover unit boundaries, rounding, missing/hostile values and Details geometry in both themes at 1×/1.5×/2×; reviewed screenshots cover the new inspector text. Stored byte counts and CLI output remain unchanged.

## D53. Regional date/time display shared by Details and List (2026-11-01)

The owner requested readable Modified/Captured dates using the system's regional settings. Add a UI-only `dates::DateFormatter` shared by both views. The initial macOS styling used the existing safe Foundation bindings with current locale and medium date/time styles (date styling superseded by D54); Windows uses its native user short-date/long-time formatters. Linux reads LC_ALL, LC_TIME and LANG in that order and uses Chrono's matching regional date/time data and system local zone. Unknown Linux locales fall back to POSIX. Reference APIs: [Apple DateFormatter](https://developer.apple.com/documentation/foundation/dateformatter), [Windows DateTimeFormatter](https://learn.microsoft.com/en-us/uwp/api/windows.globalization.datetimeformatting.datetimeformatter), [Chrono locale formatting](https://docs.rs/chrono/latest/chrono/struct.DateTime.html#method.format_localized).

Modified is a UTC epoch instant rendered in the viewer's local time zone, including daylight saving. Captured remains the stored Gregorian camera-local wall-clock time; do not infer a time zone, shift it, or reject a valid capture time merely because it falls in a viewer-local DST gap. Regional formatting may use the user's preferred calendar. Validate inputs with Chrono, bound date strings/ranges, and display — for missing/invalid values. Native formatter failures use ISO text, marking UTC on Modified. Preserve stored data and CLI/filter/sort behavior.

Cache at most 512 formatted values, re-reading preferences after 30 seconds of use. Use fallible RefCell borrows rather than risking a reentrant borrow panic. Tests inject fixed regional settings without altering the machine/process locale; screenshot fixtures use en_GB and UTC for reproducibility. Tests cover date order, 12/24-hour clocks, offsets/date rollover, DST gaps, malformed/extreme values, cache bounds/expiry and real Grid/List labels. Native macOS checks compare current system output and explicit regions/London DST. Windows/Linux native runtime checks require those platforms. No command, schema migration or Taskfile surface change; Chrono and the existing Windows bindings are UI-only dependencies.

## D54. Numeric regional dates with an at separator (2026-11-01)

The owner prefers 06/10/2026 at 22:30:05 over a month-name date, with the corresponding regional order/clock in the US and elsewhere. Keep D53's shared formatter and timestamp semantics, but require numeric dates with two-digit day/month and four-digit year, joined to the regionally formatted time by the English UI separator at. For US 12-hour settings the same camera-local value displays 10/06/2026 at 10:30:05 PM. Retain regional separators, calendar and 12/24-hour settings rather than hard-coding British order or a clock convention.

On macOS request the localized ddMMyyyy date template and format time separately with the native medium style. On Windows normalize day/month/year fields in the native short-date pattern, keeping its order/separators and native long-time style. On Linux normalize the regional date tokens to padded numeric fields/full year while keeping the locale's ordering/separators and time format. ISO fallbacks also use at. Modified/local-zone and Captured/camera-clock behavior, invalid handling, cache bounds, storage and CLI output stay unchanged.

Tests cover the exact British/US examples, Windows pattern normalization, native macOS numeric dates, existing regional/DST cases and real Details/List labels. Reviewed screenshots cover the longer date/at text in both themes and Retina/narrow views. No new dependency, schema, command or Taskfile surface change.

## D55. Concise exposure seconds in Details (2026-11-01)

The owner requested a shorter exposure value beneath Lens, giving 0.16666666666666666s → 0.16s. Match that example by trimming decimal seconds rather than rounding upward. Add UI-only shared `formatting::exposure_time`: at most two fractional places at or above 0.01s, two significant digits below that threshold so short exposures never display as 0s, and no redundant trailing zeros. Nonfinite/nonpositive values display —. Keep the original floating-point metadata unchanged.

Operate on the bounded decimal representation of a finite float, avoiding arithmetic scaling overflow or input-derived indexing/casts. Real-widget checks cover the full focal-length/aperture/exposure/ISO line in both themes at 1×/1.5×/2× and preserved stored precision; unit checks cover fractional/short/long/extreme and invalid values. Reviewed inspector screenshots include the shortened exposure. No dependency, engine command, schema or Taskfile surface change.

## D56. Shared five-star rating components (2026-11-02)

The owner requested a reusable rating component in List, the right-hand Details panel and Minimum Rating in Edit Rules. Add UI-only `rating::display` and `rating::editor`, each rendering five filled/empty stars. List retains its display-only behavior and row selection/drag handling. The shared Smart rule form uses the editor in both creation and Edit Rules, keeping the two forms consistent.

Use five frameless star buttons with 24-point targets, accessible per-star names and selection state, plus a labelled Group exposing the current value. Click a star to set 1–5; clicking the current star again or pressing Delete/Backspace clears. Focused-star keys 0–5, arrows and Home/End support keyboard entry with bounded values. Details maps clearing to unrated (0) through the existing edit command. RuleInputs stores an Option<i64>: clearing removes min-rating, while an explicit zero is retained and can be set using 0/Home. Existing command validation, live previews, atomic saves, cancellation and disabled pending-write behavior remain intact.

Headless checks cover exactly five targets, pointer/keyboard/clear/disabled behavior, read-only/hostile-value display, all persisted asset ratings, optional/zero minimum rules, cancellation, live counts and existing failed/pending writes. Existing layout checks cover both themes/native display scales and complete 800×600 rule forms. Reviewed screenshots cover the changed inspector and Smart dialogs; List's star display remains visually unchanged. No dependency, schema, engine command or Taskfile surface change.

## D57. Inclusive maximum rating for Smart Collections (2026-11-04)

The owner requested a Maximum stars field in the Rules Editor. Add Maximum Rating beside the existing minimum in the shared Create/Edit Rules form, using D56’s five-star editor. Both optional bounds accept 0–5 inclusively and may stand alone; equal bounds select an exact rating, a maximum of 0 includes absent annotations/unrated assets, and minimum above maximum is an error. Clearing removes the bound. Existing collection create/set-rules/rules/preview commands accept or expose max-rating; name/rule validation and saves remain atomic. Shared SQL drives membership, counts, browsing and preview. Ten rule rows use 4-point vertical gaps to preserve 800×600 fit.

Schema v8 rebuilds smart_collection because its at-least-one-rule constraint must admit maximum-only rules. Add an integer/range constraint for max_rating and an ordered-bound constraint. Copy old rules with NULL maximum while preserving Collection UIDs/revisions, manual membership and replica baseline bytes, then restore all membership/revision/generation triggers. Migration is transactional, advances generation once, rolls back on failure and is idempotent on reopen. No dependency or new command id is needed; Taskfile’s CLI example includes both bounds.

Keep HTTP protocol v2 and its existing envelope/record formats. Emit new Collection kind 3 only when a maximum is present, adding its optional number after minimum and before label. Kind 1 annotations and kind 2 Collections remain byte-compatible; new readers decode old replica baselines with no maximum. Legacy readers reject unknown kind 3 before applying a batch, so an old server cannot silently lose the bound. Update both clients and server for schema-v8 catalogues.

Tests cover max-only/zero/equal/range membership, counts and previews; malformed bounds and atomic failure; v7 migration preservation/rollback; CLI; binary compatibility/adversarial input; HTTP round trips, conflicts/backups and old-server refusal preserving drafts. Real-widget checks cover create/edit/save/reopen/clear/cancel/invalid/pending states in both themes at 1×/1.5×/2×. Reviewed Smart dialog screenshots include the extra field.

## D58. Static Linux musl CLI builds for NAS deployment (2026-11-06)

The owner requested static CLI builds for x86-64 and ARM64 Linux. Add `nas:build` and `nas:test` tasks, using native Linux hosts and `musl-tools`/`binutils`, with target-scoped musl-gcc C compilation/linking and an explicit static C runtime. Also pass `--no-dynamic-linker`: local x86-64 verification caught older musl-gcc specs retaining an interpreter request in an otherwise static PIE. Preserve Rust's target relocation defaults and reject any remaining shared-library dependencies. Build only `icatalog-cli` with the locked release dependency graph and existing bundled SQLite; no new application dependency, crate, schema, protocol or command id. Refuse unsupported/non-native targets with an actionable error.

Extend `release:package` with CLI-only `icatalog-<version>-<triple>.tar.gz` archives for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. Check the actual ELF machine, executable type, load segments, absence of an interpreter and absence of NEEDED shared libraries. Native release tests cover existing CLI behavior, including clone/edit/sync; the extracted archive originally contained only the executable (D105 adds required licence notices), report the expected version and create/reopen a synthetic SQLite catalogue. Archive layout/permissions/path-with-spaces checks run on Unix hosts; Linux-specific regressions accept a static ELF and reject dynamic, wrong-architecture and corrupt files.

Use native `ubuntu-24.04` and `ubuntu-24.04-arm` runners in a reusable `nas.yml`, also triggered on PRs, main pushes and manual dispatch. The release workflow passes its resolved application commit and recovery tooling revision to the reusable workflow and waits for both NAS jobs before publishing eight assets and checksums. No extra write permissions are granted to build jobs. Validation update (2026-11-12): native x86-64/ARM64 build, archive and extracted-CLI checks passed in [hosted run 43113311921](https://github.com/calligrumpy/iCatalog-app/actions/runs/43113311921) at `a26a708` on 2026-11-11. At that validation date NAS release publication was unverified; the historical v0.1.0 release still has its original six desktop assets. Both NAS archives were subsequently published in [v0.2.0](https://github.com/calligrumpy/iCatalog-app/releases/tag/v0.2.0). Docker/Compose, systemd installation and TLS/auth are separate work.

## D59. Project-scoped development agents (2026-11-08)

The owner requested all five proposed specialist roles. Define `legacy_format`,
`catalogue_sync`, `native_ui`, `release_deployment` and `reviewer` as standalone
Codex TOML files under `.codex/agents/`, using `name`, `description` and
`developer_instructions`. Omit model/reasoning overrides so the session's choices
are inherited; preserve parent permissions. Reviewer read-only behaviour is an
instruction boundary, not a separate enforced sandbox.

Keep the main conversation as coordinator. Delegate bounded independent work,
usually to one or two specialists, with explicit file ownership and separate Cargo
target directories. Workers do not delegate further. Require independent review
for migrations, imports, catalogue replacement and sync recovery; the coordinator
integrates fixes, runs the final workspace gate and updates shared docs/devlog.
Roles run on demand, with no schedule, application dependency, new CLI/Task command
or authority to deploy/publish. `docs/agents.md` documents invocation, fallback
briefs for runtimes without custom-role selection, and handoff expectations.

Format reference: [official Codex subagents documentation](https://learn.chatgpt.com/docs/agent-configuration/subagents).

## D60. Static CLI container and NAS Compose deployment (2026-11-08)

The owner requested the next deployment milestone after D58: Docker packaging and
a Compose example. Package the already built static musl CLI for linux/amd64 or
linux/arm64 instead of maintaining another Rust build recipe. Reuse D58's ELF
architecture/static-link checks; prepare an allowlisted temporary build context
containing only the binary, Dockerfile and empty mount directories. `FROM scratch`
keeps the runtime free of shells, compilers, package managers and desktop libraries.
Default to numeric UID/GID 1000:1000 and the existing `serve` command.

Compose makes UID/GID configurable, injects init for stop-signal forwarding, mounts
the entire catalogue directory read/write and originals read-only, and uses a
read-only rootfs with dropped capabilities. Bind directories must already exist;
published HTTP defaults to loopback, with an explicit trusted-LAN override. No
implicit catalogue initialization or mount ownership changes. Import and preview
generation use one-shot CLI containers with the same stable paths and mounts.
TLS/authentication and a systemd installer remain separate work.

Fix CLI startup to open `serve` through `Context::open_existing` and
`Catalog::open_existing`: reject missing/non-file/special paths and omit SQLite's
CREATE/URI flags, including protection against disappearance after the path check.
This avoids creating an empty schema file on a mistaken mount. Explicit `init`
and existing migrations are unchanged. No app dependency, schema, sync protocol
or command id is added.

Add `docker:build` and `docker:test` tasks, a setup/maintenance guide, fast hostile
build-input/CLI regressions and opt-in real-container tests using generated BMPs.
Runtime checks cover external-preview generation/fetch, read-only mounts, non-root
configuration, clone/edit/Collection sync, SIGTERM forwarding and replacement of
the server followed by a fresh clone verifying committed state. Native x86-64 and
ARM64 CI also exercises the supplied Compose stop/down/up lifecycle. Images remain
local; the workflow has read-only repository permissions and no registry login,
push, deployment or release-publication step. Validation update (2026-11-12): native
x86-64/ARM64 Docker runtime and supplied Compose up/stop/down/replacement checks
passed in [hosted run 43113311871](https://github.com/calligrumpy/iCatalog-app/actions/runs/43113311871)
at `a26a708` on 2026-11-11.

References: [Dockerfile USER and exec-form ENTRYPOINT](https://docs.docker.com/reference/dockerfile/),
[Compose init and bind mounts](https://docs.docker.com/reference/compose-file/services/),
[Docker PID 1 signal behavior](https://docs.docker.com/reference/cli/docker/container/run/).

## D61. Handle non-UTF-8 startup arguments without a panic (2026-11-09)

Read OS arguments with `args_os` in the CLI and desktop entry points. The CLI
validates command names, options and positional text before passing them into
string-keyed commands. It passes catalogue path bytes intact to SQLite; a
filesystem that accepts the name can open it, while one that refuses it returns
an ordinary error. Non-UTF-8 option values are rejected rather than replaced
with `�` and possibly selecting a different file. A malformed text argument
exits with a usage error instead of panicking outside the CLI's last-resort guard.

Imported-media paths and current engine command parameters are UTF-8 text;
arbitrary source-path bytes need a separate model design. No schema, command id,
dependency, sync protocol or packaging change. A Unix integration test passes
invalid bytes as real process arguments and checks byte-exact catalogue handling,
clean text-argument errors and the absence of a lossy substitute catalogue.

## D62. Keep long folder trees scrollable within the sidebar (2026-11-09)

Keep Folders, All and Unassigned fixed above a separately scrolling device/folder tree. Cap the tree at 45% of the sidebar height available after those controls; shorter trees use only their content height. The Collections heading, New Collection button and independently scrolling collection rows then remain reachable in short windows, even when many folders are expanded. The folder scroll position stays independent of collection scrolling and selection does not change the asset query.

This is a native shell layout fix with no engine, schema, command, dependency or Taskfile change. A real-widget 800×600 test covers a 40-row folder tree and 40 Collections, scrolling to and selecting late rows in both lists while the fixed controls remain visible.

## D63. Group Taskfile commands by purpose (2026-11-09)

Use `cli:run`, `cli:clone` and `cli:previews` for CLI entry points, `ui:run` for the native desktop app, `ui:test` for its focused tests, and `test:catalog`, `test:media`, `test:engine`, `test:sync` and `test:scale` for the other focused checks. Remove the former top-level `run`, `clone`, `previews`, `gui`, `ui`, `catalog`, `media`, `engine`, `sync` and `scale` task names without aliases. The former `ui` and `ui:test` tasks ran the same tests; only `ui:test` remains. Keep workspace, UI visual/smoke, release, NAS and Docker tasks as they are. This changes the development command surface only; the underlying Cargo and packaging commands and their argument forwarding stay the same.

## D64. Preserve one keyword name through desktop edits (2026-11-09)

Keep the comma-separated `edit --keyword` and `--remove-keyword` options for
existing callers. Add `--keyword-exact` and `--remove-keyword-exact` for one
verbatim name, including commas. The desktop uses the exact options for its
single-keyword Add and Remove controls, so a displayed XMP keyword cannot be
split into other names by the command parser. The command transaction and
catalogue schema are unchanged.

## D65. Open catalogue paths literally (2026-11-09)

`Catalog::open` and `open_existing` use SQLite flags without URI mode and
prefix relative `file:` paths with `./` before opening. SQLite builds may
interpret that prefix as URI syntax globally even without the URI flag. Empty
and `:memory:` paths are invalid for disk catalogue creation; intentional
memory catalogues use `open_in_memory`. This keeps the requested filename and
the session path aligned for later backup and replacement.

## D66. Deduplicate imports by current content (2026-11-09)

An imported asset's UID stays fixed when Update changes its bytes. Import
checks the exact path first, then checks current `content_hash` values for
duplicate content. A historical UID equal to the incoming hash does not
mean those bytes are still present. When such a UID is occupied, append a
bounded numeric suffix to give the new asset its own stable UID. No schema or
sync protocol change is needed; the UID is still immutable after insertion.
Paths that cannot be represented as UTF-8 are counted as skipped with an
explicit reason before any lossy path or folder lookup. Update still marks
their lossy spelling as seen, so older catalogue rows recorded under that
spelling are not falsely flagged missing.

## D67. Prune unreferenced preview blobs during preview work (2026-11-09)

When Update changes source content, the existing trigger invalidates the
preview reference but leaves its embedded blob. `previews generate`,
`external` and `embed` now delete blobs with no remaining references in the
same command transaction, including when the requested mode is already
active. A blob shared by another asset stays until its final reference is
removed. This needs no migration or protocol change and prevents old embedded
JPEGs from surviving a successful external conversion or its later snapshots.

## D68. Reject non-UTF-8 desktop import directories (2026-11-09)

Desktop file pickers return an OS path, while the existing engine import
parameter is UTF-8 text. Validate the selected directory with `Path::to_str`
before dispatch and show a normal status error if it fails. Never use lossy
display conversion for the import target: a replacement-character sibling
could otherwise be imported instead. This mirrors CLI text-argument rejection
until the engine and catalogue can carry byte-exact media paths.

## D69. Reject the in-memory name before clone publication (2026-11-10)

`Catalog::open` reserves the exact path `:memory:` for explicit in-memory
catalogues (D65). A clone used to accept that destination, download and hard
link a verified file, then fail when reopening it. Reject this special path
in clone's existing destination preflight before contacting the server. An
explicit disk path such as `./:memory:` remains a literal filename. This
changes no sync protocol, schema, or publication policy for ordinary paths.

## D70. Hash apparent unchanged files during Update (2026-11-10)

File size and the stored modification time in seconds can both stay the same
when a file's bytes change. Update now streams a bounded SHA-256 hash before
taking the unchanged fast path. A matching hash skips media decode and leaves
the thumbnail untouched; a different hash follows the existing refresh path
while preserving the asset UID. This adds disk reads to unchanged rescans but
keeps them memory bounded. No schema, command, or Taskfile change is needed.

## D71. Reject unknown CLI long options (2026-11-10)

The CLI checks each `--name value` option against the selected command's
existing non-positional `ParamSpec` entries in the engine or sync registry.
Unknown or malformed long names return a usage error before the catalogue is
opened, so a misspelling alongside valid edit options cannot silently apply a
partial user request. Command metadata remains the single source for accepted
CLI names and help text. No engine behavior, schema, or Taskfile change is
needed.

## D72. Require existing catalogues for CLI commands other than init (2026-11-10)

CLI startup uses the create-capable `Context::open` only for `init`; `clone`
continues to prepare a new destination without opening it. All other commands
use `Context::open_existing`, which checks the path and omits SQLite's create
flag. A missing or mistyped path now fails without leaving an empty schema
file, including for read-only commands and failed edits. Existing catalogue
behavior, desktop startup, schema, sync protocol and Taskfile commands are
unchanged.

## D73. Bound import and Update reads after metadata inspection (2026-11-10)

The 512 MiB metadata check does not guarantee a source remains that size
until the later full-file read. Read at most the observed length plus one
byte and request only the observed size for the buffer. An extra byte or
early EOF means the source changed during scanning; count it as a per-file
failure without changing its asset. If an extra byte crosses the 512 MiB
cap, count it as skipped for size instead. This closes the unbounded-read race
for both Import and Update. No schema, command or Taskfile change is needed.

## D74. Refuse linked catalogue paths during sync (2026-11-10)

A sync opened through a catalogue symlink used to back up its target and then
rename the downloaded replica over the symlink. That left the target stale
while reporting success. A hard-linked file can split the same way on Unix.
Require a regular, unlinked file pathname before catalogue sync or preview
fetch, and check again immediately before replacement. Report an actionable
error directing the user to the real path or a separate copy. Read-only
opening of a symlink remains available. No schema, protocol or Taskfile
change is needed.

## D75. Validate desktop catalogue reopening after sync (2026-11-10)

Desktop workers use create-capable opening only for `init`; `clone` prepares
its destination without opening it. Other workers and sync recovery require
an existing, nonempty catalogue file with an initialised catalogue row.
Recovery failures keep the error visible and turn an otherwise successful
transfer into a dialog error until the user restores and reopens the file.
The ordinary desktop startup can still create a new catalogue. No schema,
protocol or Taskfile change is needed.

## D76. Constrain catalogue IDs to the sync transport (2026-11-10)

New catalogue IDs are 1–1024 printable ASCII bytes, with no leading or
trailing whitespace. Internal spaces are allowed. Validate at both the
command and catalogue API boundaries; the sync protocol rejects invalid
IDs without silently normalising them. The server refuses to start with a
historical invalid ID, because its snapshot header cannot carry that ID.
No schema, wire format or Taskfile change is needed.

## D77. Distinguish absent media from inaccessible media (2026-11-10)

Update marks an unwalked asset missing only when its path probe returns
`NotFound`. Other probe errors count as scan errors and preserve the asset's
previous missing state, since a permissions or I/O failure does not prove
that the file is gone. Offline source handling is unchanged. No schema,
command or Taskfile change is needed.

## D78. Treat an option token as a missing CLI value (2026-11-10)

The CLI's `--name value` parser rejects a following `--option` token as a
missing value. This prevents an incomplete edit such as `--keyword --label`
from saving `--label` as a keyword. Single-dash negative values continue to
reach command validation. A literal value beginning with `--` is not accepted
by this CLI syntax. No engine, schema or Taskfile change is needed.

## D79. Parse recursive scan options strictly (2026-11-10)

Import and Update share one parser for `--recursive`. The default is true;
`true`, `1`, and `yes` enable recursion, while `false`, `0`, and `no` disable
it. Any other value returns a bad-parameter error before an import creates
source, folder or asset rows. No schema or Taskfile change is needed.

## D80. Replace raw XMP with changed media bytes (2026-11-10)

On a successful changed-media ingest, clear the asset's stored `xmp_packet`
rows before capturing an XMP packet from the new bytes. A replacement with
no XMP therefore removes stale extracted metadata. The command transaction
keeps the delete and changed asset/thumbnail atomic; user annotations and
keywords remain authoritative and are not reseeded on Update. No migration,
command or Taskfile change is needed.

## D81. Check Windows catalogue hard-link counts (2026-11-10)

Extend D74's replacement guard to Windows by opening the catalogue file and
reading its handle's link count through `winapi-util`'s safe file-information
wrapper. Refuse a count above one before sync or preview fetch, and check
again before replacement. The existing HTTP sync regression runs on Windows
CI as well as Unix. This adds a Windows-only engine dependency and a focused
Windows CI job; no schema, protocol or Taskfile change is needed.

## D82. Avoid annotation writes for unchanged edit values (2026-11-10)

The `edit` command writes an annotation only when a requested rating or label
differs from its current value. Repeating a value, including zero on an asset
without an annotation row, preserves `updated_utc` and catalogue generation.
Keyword edits in the same command still apply normally. This keeps the
"nothing changed" result accurate and avoids an unnecessary sync pull. No
schema, protocol, command or Taskfile change is needed.

## D83. Match Unicode case variants in catalogue text searches (2026-11-10)

SQLite's built-in `lower` handles ASCII but misses names such as `café.jpg`
when searched as `CAFÉ`. Register a deterministic, connection-local SQLite
function from Rust using Unicode lowercase conversion, and use it for asset
name/path substring filters and Smart Collection text, camera and lens rules.
The predicate stays in SQL before ordering and paging. Exact keyword matching
and ASCII-case-insensitive format rules retain their existing behavior.
`icatalog-catalog` enables rusqlite's `functions` feature; there is no schema,
protocol, command or Taskfile change.

## D84. Fold Unicode case for catalogue substring searches (2026-11-10)

Use Unicode default case folding through the pure-Rust `caseless` crate in the
existing SQLite text predicate. Lowercasing a whole string is context-sensitive:
`ΟΣ.jpg` lowercases its sigma differently from the standalone query `ΟΣ`.
Case folding also handles expansions such as ß/ss. Name/path and Smart text,
camera and lens filters share the predicate. Exact keywords remain exact. No
schema, protocol, command or Taskfile change is needed.

## D85. Preserve exact Smart keyword whitespace (2026-11-10)

Treat a Smart Collection keyword rule as an exact keyword name, including
leading and trailing spaces. Keep trimming other rule inputs, but pass the
keyword field byte-for-byte through the desktop and engine command. Validation
still rejects an all-whitespace rule. No schema, sync protocol or Taskfile
change is needed.

## D86. Repair corrupt preview caches from their source (2026-11-11)

Distinguish corrupt preview bytes from I/O and catalogue failures. Explicit
Generate treats a corrupt referenced blob as absent and rebuilds it when its
original media still matches the recorded source hash. `sync --preview` treats
a corrupt local cache as absent and downloads a verified replacement. Storage
conversion still fails on missing or corrupt bytes, preserving its previous
representation. No schema, protocol, command or Taskfile change is needed.

## D87. Restore desktop asset selection by stable UID after sync (2026-11-11)

Capture selected asset UIDs and the primary/anchor UID before the desktop
releases its catalogue reader for sync. After reopening and querying the new
catalogue, rebuild the view selection from those UIDs; missing or filtered-out
assets are deselected. Never retain a numeric row ID across catalogue
replacement because it may identify another asset in an untracked first sync.
When the reopened catalogue has a replica baseline, that first sync also
resets a folder or device filter and tree expansion state, whose old numeric
IDs or labels cannot identify server navigation reliably. An offline deferral
does not reset navigation because the catalogue was not replaced.
This changes only desktop view state, with no schema, protocol or Taskfile
change.

## D88. Keep the sync server responsive to stalled edit bodies (2026-11-11)

Read at most four `POST /annotations` bodies on bounded worker threads, then
return each completed body to the server's single catalogue thread for decode
and transactional application. This keeps a client that stops sending bytes
from blocking catalogue and preview GETs or other edit batches. A fifth
concurrent upload receives HTTP 503 and can retry; body and batch size limits
remain unchanged. No schema, protocol version, endpoint or Taskfile change.

## D89. Verify catalogue identity before migration and prefer `.icatalog` (2026-11-11)

An existing SQLite file must have the initialized iCatalog base tables, one
typed catalogue identity row and a complete migration history before any
schema write. Reject unrelated or partial databases without changing their
bytes. `Catalog::open` creates a missing file exclusively, then applies the
schema; it also permits a structurally valid, uninitialized iCatalog shell so
an interrupted or invalid `init` can be retried. `open_existing` requires a
catalogue row. Historical row values remain readable even when they fail
today's new-ID policy. Existing `.sqlite` names and arbitrary user-chosen
filenames remain supported because the file contents establish identity.

Prefer `.icatalog` for new desktop files and documentation. At the time, a no-argument
desktop launch reopened the old `catalogue.sqlite` default when no
`catalogue.icatalog` was present (superseded by D135). Rejected sync backups preserve the source
extension. Linux desktop packages register `.icatalog`. The current macOS
window layer cannot receive Finder document-open events, so its bundle does
not claim the extension yet. Windows ZIPs do not install a file association.
This changes no SQLite schema version, sync protocol or command id.

## D90. Skip unchanged Smart Collection writes (2026-11-11)

An identical `set-rules` or rename request must leave catalogue generation and
the Collection's sync revision unchanged. Add a null-safe value comparison to
the Smart rule upsert and a changed-name condition to rename. A missing
collection still returns an error. Real rule or name changes continue through
the existing revision/generation triggers. No migration, protocol or command
change is needed.

## D91. Bound malformed XMP entity scans (2026-11-11)

An entity is recognized only when its semicolon follows at most ten entity-name
bytes. Inspect at most those eleven bytes after `&` while decoding, rather
than searching the entire remaining packet on each malformed ampersand. This
keeps a bounded XMP
packet linear to decode, including packets full of invalid entities. Valid
named and numeric entity behavior is unchanged. No dependency, schema or
command change is needed.

## D92. Choose RAW previews by pixel resolution (2026-11-11)

Among usable embedded JPEGs, select the largest pixel area from validated
header dimensions. Encoded byte size is only a tie-breaker; noisy low-resolution
JPEGs can be larger on disk than clean high-resolution previews. Apply the same
choice to declared TIFF/CR3 candidates and bounded RAF/fallback scans. Keep
the existing candidate count, byte-size and header checks, and copy only the
chosen preview. No schema, dependency or command change is needed.

## D93. Count EXIF errors only for supported containers (2026-11-11)

The EXIF reader recognizes JPEG, PNG, TIFF, WebP and supported RAW containers,
but rejects valid BMP and GIF files as unknown formats. Import and update use
the probed content format to skip EXIF parsing for BMP/GIF, retaining empty
metadata and a normal thumbnail without incrementing the error count. RAW
files still try their container or embedded preview. EXIF parse failures in
supported containers continue to count as errors. No schema or command change.

## D94. Group desktop devices by identity as well as label (2026-11-11)

Two distinct devices may have the same display label. Sort root folders by
label and then stable device ID, and start a new sidebar header whenever either
value changes. Selection and collapse state continue to use the device ID, so
each header controls only its own sources. No catalogue or command change.

## D95. Route macOS Quit through the pending-command guard (2026-11-11)

The native predefined Quit item invokes AppKit termination directly, bypassing
egui's window close request and its pending-worker cancellation. Install a
normal native Quit menu item with Command-Q and route its event through the
same close guard as the window button. A running command keeps the app open
and reports why; an idle app sends the normal viewport close command. Keep
the native menu item enabled so a busy Quit request can explain the delay.

## D96. Limit Linux screenshot tolerance to measured rendering differences (2026-11-11)

The hosted Linux UI check passed `task ci` and the Windows hard-link regression
but failed six 800-pixel-wide screenshots. Uploaded images show no shifted
layout: all changed RGB channels differ from reviewed macOS baselines by at
most 2/255, at thumbnail edges and antialiased glyphs. Give the path, light
path and metadata inspector screenshots the existing Linux YIQ tolerance 1.0.
Give expanded/scrolled Collections and the light scrolled-inspector screenshot
3.0, the lowest reported threshold at which their isolated glyph pixels pass.
Retain the default 0.6 on other screenshots and platforms, zero failing pixels,
and the existing baseline images. The hosted Linux workspace and visual checks
passed after this adjustment, alongside the Windows hard-link job.

## D97. Register `.icatalog` for native desktop opening (2026-11-11)

The macOS app bundle declares an exported catalogue document type for
`.icatalog`. Finder delivers a cold or running-app open request as an Apple
event, not a CLI argument. Use the small UI-only `fmv-macos-events` adapter to
queue those events while leaving winit's delegate intact; this keeps unsafe
interop out of the workspace. Open an existing catalogue through the normal
identity check, switch only after a successful open, and refuse a switch during
pending work or an unsaved draft. Check the first UI data load before switching,
and reopen even the current path to pick up an externally replaced SQLite file.
The release packager emits the document claim only when the packaged app source
contains the Finder event adapter, so recovery builds from older tags do not
advertise unsupported opening. At the time, a bundled app launched without a document
placed its default catalogue in the user's home directory (superseded by D135); command-line paths
remain byte-exact and the Finder process-serial argument is ignored only for
bundled launches when it is not an existing path. Native smoke covers cold and
running-app delivery.

Windows ZIPs include an opt-in PowerShell helper that registers a per-user
ProgID, Open with entry and Default apps capability for `.icatalog`. It does
not change the user's protected default-app selection; the user chooses that
in Windows Settings. Unregister removes only the registration owned by the
same extracted folder. No `.sqlite` type is registered. Linux's existing
association is unchanged. No schema, command or sync protocol change.

## D98. Protect sync with verified HTTPS and shared bearer tokens (2026-11-12)

The owner requested sync authentication/TLS after closing Linux and NAS validation.
Keep the existing blocking transport seam and v2 protocol. Enable Rustls HTTPS on
`serve` with paired PEM `--tls-cert`/`--tls-key`; add optional `--token-file` to
serve, clone and sync, plus client `--ca-file` for private trust roots in addition
to bundled public roots. Server certificate identity and validity are checked;
there is no insecure verification switch or redirect following. Secrets are read
from bounded regular files rather than command-line token values, and are excluded
from URL preferences and catalogue snapshots. Invalid configuration returns a
redacted error. Use one Rustls 0.23/ring dependency stack without system OpenSSL.

Reject URL userinfo, queries, fragments, malformed hosts and control/backslash
input. Bind client credentials to the configured origin. Bearer credentials require
HTTPS except literal loopback HTTP (127.0.0.1 or ::1) for a same-host TLS proxy.
A token-protected HTTP server also requires a literal-loopback bind. Preserve
existing unauthenticated HTTP for trusted LAN deployments. Check authentication
before every route and upload body using constant-time token comparison; missing,
wrong or duplicate Authorization headers get HTTP 401. TLS/authentication failures
are errors, not successful offline deferrals. No schema or wire-record changes.

Desktop Connect/Sync offers collapsed Security settings with native token/CA file
pickers. L4 sends only validated file paths to the existing L3 commands. Selections
survive retry within the dialog and disappear on close; only the URL is persisted.
Controls and cancellation remain disabled during transfer. Persistent credential
storage, per-client accounts, certificate issuance/renewal and automatic startup
sync remain outside this change. Rotate files and restart the server explicitly.

Authentication exposed two tiny_http 0.12.0 hazards: dropping rejected requests
could allocate from and drain an untrusted Content-Length, and TLS configuration
could panic on malformed/missing PEM keys. Vendor the permissively licensed
dependency with a small reviewed patch: raw-socket response-and-close, lazy small
request bodies, fixed drain buffer and fallible Rustls 0.23 key configuration.
Exclude upstream dependency source from the application workspace and retain its
licences, attribution and patch notes. Regression tests exercise HTTP/HTTPS
rejections with stalled bodies, malformed keys and continued server availability.

Validation covers synthetic authenticated HTTPS clone/edit/pull/preview requests,
wrong/missing tokens, certificate trust/hostname failures, origin/redirect guards,
malformed bounded configuration, preservation of local drafts and absent clone
destinations, CLI argument dispatch and real desktop controls. Existing command
and recovery checks remain in `task ci`; `task test:sync` includes security tests.
`task test:http` also joins `task ci` to exercise the vendored reader unit tests
and early-rejection/TLS regressions with a committed standalone test lockfile.
`task nas:test` adds the sync/TLS suite to native musl CLI/archive validation.
Validation update (2026-11-13): native ARM64 Linux static build, archive checks,
all 10 HTTPS/authentication tests and 27 sync integration tests passed at `36bf941`
after retrying the local Podman VM. Hosted validation at `f59b12b` then passed on
both native x86-64 and ARM64 in [NAS run 43439617184](https://github.com/calligrumpy/iCatalog-app/actions/runs/43439617184):
static build, CLI/packaging checks, all 10 security and 27 sync integration tests,
extracted-archive checks and artifact uploads. [Container run 43439617255](https://github.com/calligrumpy/iCatalog-app/actions/runs/43439617255)
also passed Docker/Compose round trips and replacement checks on both architectures
with the TLS-enabled build (HTTP container fixtures). Release/registry publication
remains separate unfinished work.
Authenticated non-200 diagnostic bodies are suppressed, and malformed discovery
errors never echo raw lines or generation values, preventing reflected tokens
from appearing in error output.

References: [ureq 2 TLS configuration](https://docs.rs/ureq/2.12.1/ureq/struct.AgentBuilder.html#method.tls_config),
[tiny_http server configuration](https://docs.rs/tiny_http/0.12.0/tiny_http/struct.SslConfig.html).

## D99. Check sync state on open and preserve explicit conflict recovery (2026-11-13)

Add an opt-in desktop check-on-open setting. When the server reports changes or
the local copy has pending work, ask whether to sync or continue read-only;
never replace a catalogue without an explicit sync choice. A failed check may
allow offline editing only when no earlier check has already marked sync as
required. Persist that latch until a successful conflict-free sync.

Expose read-only `sync-check` and `sync-resolve` actions through the command
registry and CLI. A check reports generations, pending user edits and unresolved
conflicts without modifying the catalogue. Preserve local and server drafts in
a bounded companion `<catalogue>.sync-state.sqlite` journal. Let users choose
local or server values per field; keyword sets and manual Collection membership
also support a combined value. Apply all saved choices transactionally while
preserving unchosen server fields, then retry sync. This recovery journal and
the versioned, catalogue-ID-bound `.sync.toml` desktop preferences do not
change the SQLite catalogue schema or protocol v2 records. Persist the URL and
behavior settings. Offer an explicit `remember_security_files` option for
token/CA file paths; never persist token contents. Read-only state comes from
the companion journal, not a preference. Do not add automatic background
syncing. The initial field-choice workflow preserved server-deleted
conflict entities locally. D151 and D230 add explicit recovery for them.

Validation must cover offline/check-on-open behavior, read-only command gating,
durable conflict choices, mixed field decisions, retry and rollback after
failure. Deployment remains deferred until the local implementation and its
tests pass.

## D100. Ship explicit systemd service setup with v0.2.0 (2026-11-14)

The owner selected v0.2.0 with the completed sync safety workflow, NAS deployment
setup and desktop preview viewing. Supply a reviewed systemd unit and optional
HTTPS drop-in, with explicit installation, maintenance, upgrade and removal
instructions. The unit uses an unprivileged account, root-owned binary and
configuration, token-protected loopback HTTP by default, and a writable catalogue
directory under `/var/lib/icatalog`. Remote binding requires the HTTPS drop-in.
Never create or replace a catalogue on service startup. No automatic installer,
firewall changes, certificate issuance or registry publication is introduced.
Keep original media read-only and preserve catalogue/configuration during removal.
Test shipped arguments, authentication, restart persistence and failure handling
with disposable catalogues; validate service lifecycle on native Linux CI.

## D101. View verified stored previews through the command engine (2026-11-14)

Add the read-only `preview --id <asset>` command, returning typed decoded pixels
and preview identity. CLI prints metadata; desktop double-click and View preview
open Fit/100% viewing with scrolling and Close/Escape. Decode on one background
worker; retain at most one texture and discard results after dismissal. Reading
works with missing originals and read-only catalogues, including sync-required
replicas. Do not load original media, generate previews or start network sync.
Missing external bytes remain fetchable using the existing explicit CLI
`sync --preview` action. No schema or protocol change.

Read only referenced SHA-256-verified bytes. Bound JPEG decode to 1920 pixels per
edge and 64 MiB decoder allocation, check actual dimensions against the reference,
and preserve the already-applied orientation. Reject special cache files and
symlinks before opening so a FIFO cannot indefinitely occupy the viewer worker.
Test corrupt/missing/oversized previews, no writes, orientation, UI activation,
dismissal, busy guards and actual rendered layout.

## D102. Fetch external previews explicitly in the desktop viewer (2026-11-15)

When an established replica references an external preview that is not cached,
offer **Fetch preview** in the native viewer. A click dispatches the existing
`sync --preview <sha>` command, then reads the verified stored preview through
the existing `preview --id` command. Opening the viewer never starts a request.
The preview fetch uses GET only and does not push edits or replace the catalogue.
Optional token and CA file selections stay in that viewer dialog unless the
user previously chose to remember their paths. Disable fetching while the
catalogue is read-only or awaiting a sync check or recovery: the existing cache
command can write SQLite preview storage. Cached previews remain viewable in
those states. Block dismissal and app quit during the fetch, and report errors
in the viewer for retry. No schema, protocol or new command is introduced.

## D103. Plan creative-document thumbnail support (2026-11-16)

Owner-requested scope: ArtRage, Rebelle, Clip Studio Paint, Adobe Photoshop,
Illustrator, InDesign, Affinity Photo/Designer/Publisher and the new Affinity,
Krita, Procreate and PDF. Photoshop thumbnail support is still unbuilt; include PSD
and PSB in the research scope. All of this work remains **PLANNED**.

The proposed breakdown is research and a versioned sample matrix, followed by
bounded saved-thumbnail/composite extraction in `icatalog-media`, integration
through existing Import/Update and preview generation, and per-format regression
coverage. Rendering fallbacks need a separate feasibility decision; full document
rendering is not promised. Existing Rust-only, clean-room, dependency licensing,
NAS and wasm constraints apply. Verify the new Affinity's format independently
before assuming compatibility with earlier Affinity documents.

PDF is included at the owner's request. Research embedded thumbnails and a
bounded Rust page-rendering fallback, with the first page as the proposed default.
Include multi-page, font, rotation/crop, transparency and encrypted-file cases;
renderer feasibility and dependency selection remain open.

Status: scope accepted. D105 subsequently implements a first subset; see
`docs/media-support.md` for current coverage and `docs/roadmap.md` for remaining
families and qualification.

## D104. Adopt craft-libs for extraction-first previews and shared GUI components (2026-11-19)

The owner wants to reuse ArtCraft's [craft-libs](https://github.com/storytold/craft-libs)
GUI and file libraries. The media goal is catalogue thumbnails and previews:
extract a usable embedded preview or saved composite first; when none is usable,
perform a basic conversion/render to an ordinary image. This is not an interactive
RAW editor. No editing controls, user development recipes, recipe synchronization
or original-media transfer are part of this scope.

Decision (direction accepted; implementation subsequently added by D105):

- Keep format/metadata/RAW adapters in `icatalog-media`, with bytes or seekable
  readers in and iCatalog-owned plain metadata/pixels out. Keep upstream types
  internal. Import, Update and Generate Previews should share this path.
- Prefer saved pixels. A basic RAW fallback may demosaic, use as-shot white
  balance and convert colour with sensible defaults; creative documents need
  format-specific rendering support. Apply orientation once, resize without
  upscaling and encode using existing thumbnail/JPEG-preview storage. Alternative
  output formats require a separate storage/viewer compatibility decision.
- This narrowly supersedes D8/D17's no-demosaic restriction and D17's zero-new-
  dependency choice, and extends D103's fallback direction. Review any extra
  decoder/colour stack explicitly; avoid redundant codecs. Rust-only, permissive
  licensing, clean-room, bounded-input, NAS and wasm requirements still apply.
- Generate on the standalone/server machine with access to originals. Replicas
  continue receiving stored thumbnails/previews through existing sync. No schema
  or protocol change is intended for this integration; qualify that assumption
  during implementation. Original files and user annotations remain untouched.
- Unsupported variants, unusable previews and unavailable/failed renderers must
  produce actionable per-file results. A parser's existence does not establish
  faithful rendering. Bound decoded pixels, decompression, recursion, memory and
  work; preserve true source dimensions separately from preview dimensions.
- Define regeneration and generator-version invalidation for unchanged source
  files when decoder/render behaviour improves. A version bump alone must not be
  bypassed by Import/Update or preview-cache fast paths.
- Adopt shared GUI components only in `icatalog-ui`; actions still dispatch
  engine/sync commands. Theme/assets, precise components and docking scope remain
  open. GUI migration is independent of the media fallback work.

Research baseline: upstream commit
[`d7c9632bfb3040cf45db394e7500cc93c81c49e0`](https://github.com/storytold/craft-libs/tree/d7c9632bfb3040cf45db394e7500cc93c81c49e0),
inspected on 2026-11-19, not an adopted dependency. `craft-raw` provides embedded
previews and sensor decoding; the inspected
[`craft-develop`](https://github.com/storytold/craft-libs/blob/d7c9632bfb3040cf45db394e7500cc93c81c49e0/crates/develop/README.md)
contains curves, LUTs and inpainting but lacks the sensor/render stages. Basic
RAW-to-image fallback therefore still needs upstream completion or a separately
reviewed implementation. The settings model alone is not a renderer.

Use verified commit pins and minimal features, review transitive licences and
required root patches, and add attribution when dependencies land. At the inspected
revision, current GUI code uses egui 0.37 and patched egui/winit, versus iCatalog's
0.36; PDF rendering also requires consumer-side backend patches. Rust 1.95 is the
declared minimum. The README advertised v0.1.0, but direct GitHub checks returned
no tags and no latest release on the assessment date; verify availability rather
than assuming the documented tag resolves.

Status: implemented in D105 with a newer reviewed commit. The dated research
above describes the Nov 19 source, not the currently adopted capabilities.

## D105. Pinned Craft media adapters and native GUI reuse (2026-11-25)

The owner authorized importing useful craft-libs functionality after reviewing
release availability and history. Adopt exact commit
`249a41bd9306a1b34330ac94e596a1a8b881378a` (Nov 23), rather than an absent v0.1.0
tag or floating main. This checkpoint includes the sensor/develop stages missing
from D104's Nov 19 research, and had successful upstream platform/nightly checks.
Our own platform qualification remains separate.

- Import/Update/Generate share an iCatalog-owned media adapter. Prefer saved
  previews/composites, then use supported basic conversion: RAW sensor decoding,
  white balance, bilinear demosaic and sRGB; saved PSD composites; first-page PDF.
  KRA/ORA/Affinity, EPS/Illustrator and Craft saved renditions are also integrated.
  [The support matrix](media-support.md) records exact boundaries and component
  budgets. This does not add a RAW editor or development recipes.
- Decode before catalogue writes. Update preserves identity/annotations and the
  last good derived data after a failed replacement. Generator 3 repairs unchanged
  old thumbnails; version/hash markers invalidate stored-preview cache entries.
  Existing JPEG storage, schema v8, protocol v2 and replica write ownership remain.
- Adopt craft-ui icon buttons and section layout plus craft-dialogs queued native
  pickers in the thin shell. Upgrade egui/eframe/kittest together to 0.37, with
  upstream's coordinated egui/winit revisions. Media dependencies remain L1-only.
- Root Cargo patches reproduce the eight PDF backend packages used upstream,
  including malformed-input fixes. No system LibRaw/Poppler/LittleCMS dependency.
  Optional Craft system-font discovery stays off. Licences, embedded PDF font/CMap
  notices and profile notices are retained and included in release artifacts.
- Tests use synthetic images/documents for extraction, fallback, malformed-input
  bounds, orientation, annotation preservation and generator repair. Native NAS
  and wasm/browser validation of the new graph remain outstanding; previous
  released-build qualification does not establish this revision's compatibility.

At this checkpoint editor/document-writing/docking/timeline/GPU APIs remained
unadopted. D112 subsequently adopts docking for the catalogue workspace. InDesign has no lightweight preview facade in this pin;
ArtRage/Rebelle/Clip Studio/Procreate remain D103 research. PDF fidelity and camera
coverage need broader fixtures. Resource limits are not a process sandbox.

## D106. Saved CLIP canvas previews (2026-11-25)

The owner requested `.clip` preview extraction based on Craft libraries and
provided one v1 document plus its PNG export. The embedded `CanvasPreview` PNG
is usable without rendering layers. Add a bounded read-only media adapter using
`craft-sqlite` at the existing D105 pin; no other Craft revisions move.

- Import/Update/Generate use the existing shared adapter and commands. Source
  dimensions come from `Canvas`; stored pixels come from its saved PNG, with
  white-background JPEG conversion and no upscaling. Generator 3 remains valid:
  `.clip` had no previously generated catalogue images to invalidate.
- Parse checked container lengths and a narrow subset of physical SQLite tables;
  never execute source SQL or access a database file. Restrict to one canvas and
  one matching saved preview with observed schema/type/unit. Missing/damaged,
  ambiguous or oversized inputs are ordinary per-file failures.
- Reuse upstream byte primitives; keep the new adapter local pending any separate
  upstream contribution. No upstream publication, catalogue migration, protocol
  change, layer compositor or animation/page selection is part of this change.
- Generated Rust fixtures cover extraction, overflow/interior pages, hostile
  input and annotation/last-good-image preservation. The supplied artwork/export
  stay local and untracked, with evidence in [clip-format.md](clip-format.md).
  `task media:clip-preview` provides a reproducible local extraction/comparison.
- Validation is limited to that v1 sample and synthetic cases; other versions and
  native NAS/browser qualification remain open. A saved preview can be stale;
  no source freshness indicator has been established.

## D107. Separate optional real-media sample repository (2026-11-25)

The owner requested moving real application samples into a Git repository beside
iCatalog, retaining freedom to reorganise its folders. Create the local
`media-format-samples` repository with the supplied CLIP/PNG pair, a manifest and
usage/provenance notes; retain filenames initially. iCatalog records a specific
commit through the optional `samples/` submodule. The initial local checkout uses
an absolute sibling URL override; the tracked relative URL can resolve to a
same-owner remote once both repositories are hosted. No publication is performed.

`task test:corpus` validates hashes, extracted bytes/dimensions and resized-export
pixel agreement. It fails explicitly when unavailable or mismatched, performs no
network access and is separate from normal workspace tests and `task ci`. Only
its developer example adds serde/TOML dev dependencies; runtime media APIs and
crate layers are unchanged. The existing small CC0 legacy samples stay committed
in iCatalog under D9. The real artwork's redistribution licence is not inferred;
unknown provenance/licensing fields remain explicit in the corpus manifest.
See [media-corpus.md](media-corpus.md) for local initialisation and update steps.

## D108. Saved REB canvas previews (2026-11-26)

The supplied Rebelle 8.3.4 document (file format 8) contains a saved `canvas.png`
and canvas geometry in `artwork.xml`. Add bounded extraction with the existing
craft-zip/craft-xml revision, through Import/Update/Generate. Do not render layers
or follow embedded paths. Accept the observed format-8/units-1 subset and absent
or zero safe boundary; reject missing, ambiguous, corrupt and oversized inputs.

The PNG is 1024 × 724 for a 2339 × 1654 canvas; comparison against the supplied
resized export gives mean RGBA difference 0.9057/255. No wider version coverage or
freshness detection is claimed. Generated tests cover hostile inputs and
catalogue annotation/last-good-image preservation. Extend the optional corpus
checker and add `task media:reb-preview`. Evidence, hashes and bounds live in
[reb-format.md](reb-format.md). Keep the adapter local as for D106; no upstream
publication, layer renderer, schema/protocol change or generator bump. Native
NAS/browser qualification remains open.

## D109. Multiple formats in Smart Collections (2026-11-26)

The Format field previously compared its whole input as one literal format,
although its hint showed comma-separated examples. Accept comma-, semicolon- and
space-separated alternatives, matching any token case-insensitively while still
ANDing the other rules. Accept leading dots and JPG/JPE → JPEG, TIF → TIFF aliases.
Continue matching detected catalogue formats rather than filename suffixes.
Preserve entered text in the existing bounded format column and sync record;
allow redundant separators and keep previously accepted separator-only or dot-only
values readable and editable (they match nothing). Existing blank/control/length
validation remains unchanged.

One catalogue-owned SQLite function serves previews, saved membership, counts
and queries. The engine summary explicitly says “any of”; desktop help explains
the separators. No schema migration, dependency or protocol change. Upgrade all
synced machines before using lists/aliases: earlier versions retain the text but
interpret it as a single literal format and may show different membership.
Regression coverage includes aliases, invalid input, AND behavior, GUI editing
and reopen, and same-version replica/server round trips.

## D110. Saved PTG canvas previews (2026-11-26)

The supplied ArtRage Vitae PTG contains a top-level saved canvas PNG distinct
from its thumbnail and tool/layer images. Add bounded extraction through the
existing Import/Update/Generate adapter. Accept only the observed header bytes,
Vitae producer record and a full-canvas PNG; reject ambiguous, truncated,
oversized or missing renditions. Do not render layers or substitute tool images.

The 1440 × 876 saved PNG matches the supplied export with mean absolute RGBA
difference 0.0646/255. craft-libs main `39c7c75c52aca67716e5b4bb46dd1196ae1943cc`
has no ArtRage reader; keep this small adapter local following D106/D108, with
any upstream contribution separate. No dependency, generator, schema or protocol
change. Synthetic media/engine regressions and the optional corpus case cover
extraction and preserved annotations/last good pixels. `task media:ptg-preview`
provides standalone extraction/comparison; [PTG evidence](ptg-format.md) records
layout, hashes and limits. Other versions and native NAS/browser qualification
remain open; no freshness indicator has been established.

## D111. Saved Procreate and ProCraft QuickLook previews (2026-11-26)

The supplied real Procreate file and ProCraft 0.8.0 `.procreate`/`.procraft` saves
share a ZIP/binary-keyed-archive/QuickLook PNG envelope. Their layer storage differs,
so only preview compatibility is established. Extract `QuickLook/Thumbnail.png`
through bounded craft-zip and craft-plist at the existing pin. Interpret only
observed document versions 1/2, unit key 0 and orientations 1/4. The saved pixels
already have display orientation; orientation 4 swaps canvas axes, not PNG pixels.
Reject ambiguous, missing, unsupported, corrupt and oversized inputs.

Both ProCraft files contain the same 1024 × 683 PNG for a 2880 × 1920 canvas,
matching their resized export within mean RGBA difference 0.4970/255. The real
file's 1024 × 576 PNG matches its 1920 × 1080 JPEG reference within 0.6251/255.
Only the three owner-authorized ProCraft files are committed to the optional
corpus. The private real document/reference and extracted artwork are excluded;
ignore rules guard their filenames. No public artwork licence is inferred.

Import/Update/Generate reuse the media adapter. Synthetic hostile-input and engine
preservation tests do not embed real artwork. `task media:procreate-preview`
provides byte-exact PNG extraction/comparison; `task test:corpus` verifies the two
authorized document examples. No layer renderer, new engine command, generator,
schema or protocol change. [Format evidence](procreate-format.md) records limits;
other versions, orientations and native NAS/browser qualification remain open.

## Open questions
Share-file mode: see the guides. (Samples licensing/commit strategy is resolved: D9.)



## D112. Shared Craft components and a saved dockable workspace (2026-11-27)

Expand the existing pinned craft-ui integration without changing dependency
revisions, catalogue commands, schema or sync protocol. Folders, Collections and
Details become independently movable, tabbed, hidden or floating panels inside
the main native window. The virtualized Grid/List browser stays permanently open
as a separate frame. Menus, status/recovery messages and modal dialogs remain
outside docking. Native macOS View controls match the in-app menu.

The default left dock is 220 points wide with Folders/Collections sharing its
height 40/60; Details starts in a 320-point right dock. User resizing overrides
these defaults. Each navigation panel scrolls independently, with All/Unassigned
fixed above the folder tree. This supersedes D49/D62's shared-sidebar allocation.
Details is initially visible in both Grid and List and has one visibility setting,
superseding D32's List-only toggle. View → Panels restores hidden panels and
View → Reset Layout restores the built-in arrangement.

Use craft-ui Workspace/DockArea for layout and gestures, Section/IconButton for
existing controls, toolbar fitting/overflow for narrow browser toolbars, and
WidgetPalette for common widget styling. Preserve the existing colours, bundled
fonts, native DPI, catalogue-specific rows, selection/drag semantics, modal guards
and engine command dispatch. Keep resize handles outside content hit targets;
List accessibility targets describe their visible clipped area. Details refreshes
against the current selection regardless of panel draw order.

One local workspace.json is shared across catalogues on this computer, in the
platform application-data directory. Reads are bounded to 64 KiB with bounded
JSON nesting, version/geometry/panel validation and protected-browser checks.
Invalid/newer files are preserved while the app uses defaults, until explicit
Reset Layout. Saves debounce 500 ms and use a flushed temporary file plus atomic
replacement; errors remain visible. Floating chrome is constrained to the current
workspace bounds. No layout data enters the catalogue or sync settings.

Native detached windows, named presets, new fonts/assets and broader Craft
revision upgrades are outside this change. The ICATALOG_UI_STATE_DIR environment
override must be absolute and isolates native smoke-test settings; ordinary
headless fixtures never load production settings.

Validation: final `task ci` passed, including 158 headless UI tests. All 43
changed/new screenshots were visually inspected and `task ui:visual` passed
without tolerance changes. Both native macOS smoke tests passed, including
View → Reset Layout. Independent review findings were resolved. Windows/Linux
native runtime and browser qualification are not claimed by these local checks.


## D113 — PhotoCraft / LightCraft desktop appearance (2026-11-27)

The owner selected PhotoCraft/LightCraft's desktop style as the visual reference
for the D112 workspace. Apply neutral charcoal dark chrome and silver light
chrome, recessed fields, subtle panel boundaries, a distinct photo canvas and
thumbnail cards with neutral selection rings. Grid/List toolbar controls combine
original painted icons with visible labels, accessible names and keyboard
activation. Dock strips are recessed and active tabs match their panel surfaces.

Reference observations: [LightCraft's published grid](https://github.com/storytold/lightcraft/blob/5973d956dfbb44ed96b83e53edcc04733f3f1ceb/docs/images/grid-pd.jpg),
[LightCraft theme](https://github.com/storytold/lightcraft/blob/5973d956dfbb44ed96b83e53edcc04733f3f1ceb/crates/ui-egui/src/theme.rs)
and [PhotoCraft theme](https://github.com/storytold/photocraft/blob/main/crates/ui-egui/src/theme.rs)
(viewed 2026-11-27). This is an original local styling implementation; no reference
source code, icons, fonts, branding or screenshots are bundled.

Keep the established 15 pt interface text, native DPI, workspace persistence,
selection/drag behavior and command dispatch. Retain both system appearance modes;
no theme picker, new dependencies, Craft revision change, schema or protocol
change. This supersedes D112's colour preservation; docking behavior is unchanged.
Tests cover neutral surface hierarchy, text contrast in both themes across all
widget states, keyboard view switching and existing catalogue interactions.
Screenshot changes require inspection without relaxed tolerances.

Validation: `task ci` passed, including 159 headless UI tests. All 43 updated
screenshots were inspected; `task ui:visual` passed with unchanged tolerances.
Both native macOS smoke tests passed. Independent focused review identified and
resolved weak light-theme focus contrast; no remaining findings. Windows/Linux
native runtime and wasm qualification are not claimed.


## D114 — Folder-tree chrome (2026-11-27)

Restyle the hierarchy inside Folders to match D113's desktop appearance. Use
Craft IconButton for unboxed, painted disclosure chevrons and original vector
marks for devices, closed/open folders, All and Unassigned. Decorative icons are
part of selectable row hit targets, with unchanged accessible names. Branches
and leaves reserve the same 18-point disclosure column; nesting is 14 points.

Preserve full remaining-width selection, long-name truncation/hover, fixed
All/Unassigned controls and independent tree scrolling. Chevron pointer and
Enter/Space activation only changes expansion; device selection still reopens
its branches. Disclosure controls expose expanded state. No catalogue commands,
filter semantics, Craft pin or new assets/dependencies. The shared docking
accordion is unrelated to this folder hierarchy and remains unchanged.

Tests cover icon click targets, independent keyboard disclosure/selection,
branch/leaf alignment, right-edge clicks and both themes at native scales.

Validation: `task ci` passed (160 headless UI tests), all 41 changed screenshots
were inspected, `task ui:visual` passed without tolerance changes and both native
macOS smoke tests passed. No Windows/Linux native or wasm runtime claim.


## D115 — Joined search control (2026-11-27)

Place the browser search field directly beside Go, with matching height and
joined corners. A painted Clear search cross appears inside the field when it
contains text. Reserved padding keeps long queries/carets away from the cross;
clearing restores the current scope's results and returns typing focus to the
field. Go and Enter retain the explicit submit behavior.

The UI-only search_control helper uses the styled egui TextEdit/Button and a
Craft IconButton for the clear action, with separate accessible names and
keyboard activation. The group remains right-aligned and uses the existing
second-row placement in narrow browser panes. No search command, filtering,
workspace persistence or dependency changes.

Tests cover joined geometry, clear containment, long text, pointer Go/clear,
Enter submission and keyboard clearing in both themes at 1×/1.5×/2×. Dedicated
filled-search screenshots show the in-field cross and scrolled text.

Validation: `task ci` passed, including 161 headless UI tests. All 36 changed/new
screenshots were inspected, including filled-search dark/light views;
`task ui:visual` passed with unchanged tolerances. Both native macOS smoke tests
passed. No Windows/Linux native runtime or wasm qualification is claimed.

2026-12-13 update: The submit button displays a painted magnifying glass.
It exposes Search as its accessible name and tooltip, and keeps the joined
frame and keyboard activation of the egui button.


## D116 — Collection type icons (2026-11-27)

Replace the visible `(Smart)` suffix in Collection rows with a monochrome
sparkle icon, following the owner's reference. Use U+2728 from the existing
bundled symbol-font stack, tinted with the row's text colour in both themes.
Use a 16-point glyph and reserved slot before the name, keeping the independent
member count slot at the right. Manual Collection rows use the bundled U+1F4BC
briefcase glyph in the same slot, at the same size and tint.

The icon is decorative within the existing row target. Accessible names retain
`(Smart)` and hover text retains the full name and Smart Collection type.
Selection, right-click actions, double-click editing and drop restrictions are
unchanged. No new SVG/font assets, dependencies, command or data changes.
Tests verify bundled glyph coverage, absence of the painted suffix, accessible
names and long-name/icon/count separation in both themes at native scales.

Validation: `task ci` passed, including 162 headless UI tests covering both
glyphs, themes and native scales. All seven Smart Collection screenshots and
13 changed/new manual Collection screenshots were inspected; `task ui:visual`
passed with unchanged tolerances. Both native macOS smoke tests passed for the
initial sparkle change; they were not repeated for the icon-only refinements.


## D117 — Grouped AND/OR Smart Collections (2026-11-27)

The owner needs Paintings to include PTG/REB/CLIP assets OR assets with keyword
painting, while other collections require Format AND Keyword. Use a native
row/group editor with Add Rule/Add Group and All (AND)/Any (OR) at every group.
All existing fields can repeat and nest; new groups default to All. Name,
live preview and actions sit outside the scrolling editor. Incomplete rows and
empty groups are errors. NOT and new comparison operators remain out of scope.

The L1 typed expression model and normalized schema-v9 nodes share one bounded
SQL/aggregate evaluator for previews, membership, counts and mixed unions. No
stored SQL, per-asset JSON parsing or materialized membership is introduced.
Limits: 128 nodes, eight group levels, 64 KiB encoded expression, 1024-byte rule
strings. Existing field matching semantics remain intact. Legacy CLI options
retain AND behavior; `--rules-json` supplies grouped rules, and
`collection rules --output json` exports a reusable expression.

Existing rules migrate to equivalent All groups, preserving identities,
revisions and baseline bytes. Migration is atomic; no-op saves do not advance
revision/generation. Changed rules and optional rename remain transactional.
A compatible flat representation is retained in Rust and the sync codec;
nonrepresentable expressions use Collection record kind 4 within protocol v2.
Old baselines decode without rewriting. Older apps reject schema v9 and older
servers reject unsupported uploads instead of dropping conditions. Grouped
conflicts choose the whole Rules expression, with Name independent; applicable
legacy durable field choices continue to work.


Read-only v6–v8 recovery backups use a connection-local TEMP node view; opening
them does not migrate or modify their files. A v9 file with missing nodes/tables
remains an error. Full grouped Rules details are available in conflict dialogs
so a differing condition beyond the short preview can be inspected before
choosing a version.


Pending `snapshot_ready` recovery defers Context migration until the recorded
file generation/digest have been verified and the journal finalized. Main-file
handles remain read-only during that interval, including replacement reopens;
normal migration resumes after successful recovery. An unreadable companion
also prevents migration until its state can be inspected safely.

Validation: `task ci` passed formatting, workspace Clippy/tests (including 168
headless UI tests) and the patched HTTP tests. `task ui:visual` passed after
reviewing the six intended changed/new screenshots. Both native macOS smoke
tests and `task test:scale` (10,000 generated images and large snapshot sync)
passed. Independent review findings were resolved, including read-only legacy
backup browsing, interrupted v8 recovery, complete conflict details and
whitespace-preserving editor round trips. No native Linux/Windows/NAS or wasm
qualification is claimed for this change.


## D118 — Native ArtCraft interface fonts (2026-11-27; superseded by D119)

The owner requested native ArtCraft’s typefaces. Embed its unmodified OFL-1.1
Inter, Archivo and Geist Mono variable fonts at the source revision recorded
in `licenses/ui-fonts/README.md`. Body/small text uses Inter 400 (optical size 14),
buttons Inter 500, headings Archivo 620 at 118% width, and monospace Geist Mono 400.
Retain iCatalog’s D33 body sizes, contrast, hinting and native display scaling.
After comparison with ArtCraft, use compact 18 pt headings with its -0.03 em
letter spacing. ArtCraft’s default and Settings/Sign-in titles are 24 pt; its
provider dialogs use 22–26 pt and small section labels use 11 pt Geist Mono.
The 18 pt choice is an intentional iCatalog adjustment for denser inspector
and modal layouts, not a claim of identical sizes. The original D118 pass
used 20 pt without that tracking, which looked too large to the owner.
Comparison sources at the same font-source revision: ArtCraft
`artcraft-native/src/theme.rs`, `ui/widgets.rs`, `overlays/account.rs` and
`overlays/providers.rs`.
Keep egui’s original proportional/monospace fallback stacks for ratings,
Collection icons and other uncovered glyphs; native system fallback remains enabled.
No system-font selection, dependency, command, catalogue or sync change.

Configure fonts through the shared UI typography setup used by both desktop and
headless harnesses. Synthetic rendering checks exercise all font roles, rating
and Collection glyph coverage in both themes at 1×/1.5×/2× without system fonts.
Existing layout/interaction checks and reviewed screenshots cover the new metrics.
The Sync/Connect form is 480 points wide with six-point vertical spacing and
a small viewport margin so expanded security settings, readable errors and
actions fit an 800×600 window.
The three OFL notices ship through the existing desktop/NAS/container packaging;
font bytes are embedded only by the UI crate. Historical release recovery remains
compatible with application revisions that predate these assets.

Validation: final `task ci` and `task ui:visual` passed, including 169 headless
UI tests and font-notice packaging regressions. All 49 changed screenshots
received independent visual review, including the final five Connect/Sync
layouts; snapshot tolerances are unchanged. Both native macOS smoke tests
passed before the final spacing-only adjustment, which was covered by the
headless tests and screenshots. No native Windows/Linux, container-runtime
or wasm qualification is claimed.

Heading refinement validation: `task ci` and `task ui:visual` passed again
after changing to 18 pt/-0.03 em tracking. All 30 updated screenshots were
independently reviewed against the preceding 20 pt versions; both themes,
inspector sections, dialogs, previews and grouped rules remain readable without
new clipping. Rendering assertions compare the compact heading dimensions
with the prior 20 pt treatment at all three tested display scales.


## D119 — PhotoCraft desktop typography, not ArtCraft display branding (2026-11-27)

The owner's side-by-side screenshot showed oversized text and visibly stretched
headings after D118. The earlier comparison used the separate `artcraft-native`
app, whose branding display face is Archivo at 118% width. That was the wrong
reference for the intended PhotoCraft-like desktop UI.

Use [PhotoCraft's Pro typography](https://github.com/storytold/photocraft/blob/71f0d7483eb9ec56f483a2a4dbd13c2e6a0f65af/crates/ui-egui/src/theme.rs):
Inter regular body/buttons at 12 pt, small text 10.5 pt, Inter semibold headings
15 pt and JetBrains Mono monospace 12 pt. List metadata follows the body style
instead of retaining a larger hardcoded size. Inter uses weights 400/600 and
optical size 14, with natural character width and default tracking. Remove
Archivo/Geist Mono assets and replace their notices with JetBrains Mono's OFL.
Source revisions and hashes are retained in `licenses/ui-fonts/README.md`.

Retain normal native monitor scaling, all fallback fonts, contrast and control
hit targets. Font size changes do not zoom thumbnails or shrink pointer targets.
No theme, preferences, command, data or dependency changes. The font coverage
regression now verifies Inter headings have comparable advances to regular
Inter at the same size, preventing the expanded display-face regression.

Validation: `task ci`, `task ui:visual` and both native macOS `task ui:smoke`
tests passed. All 169 headless UI tests passed without weakening their layout
assertions. Independent visual review covered all 49 refreshed screenshots,
including grouped rules, expanded security, metadata and Retina List. Snapshot
tolerances are unchanged. Native Linux/Windows, container runtime and wasm were
not requalified by this typography change.


## D120 — Media-format agent and UI reference checks (2026-11-27)

Add the on-demand `media_formats` role for creative document previews, bounded
decoding, evidence, synthetic fixtures and optional corpus handling, distinct from
legacy catalogue research. Preserve private artwork and distinguish observed
saved previews from rendered content. Extend `native_ui` to identify the exact
reference application, screen, version, theme and typography before matching,
and to verify bundled-font provenance, licences and packaging notices. Existing
coordination, review, safety and final-check rules remain in force. No new skill,
product dependency or command surface is introduced.


## D121 — Native platform qualification coverage (2026-11-28)

The owner requested current-build NAS, container and desktop qualification after
Craft adoption and grouped Smart Collections. Native NAS and desktop release
tests now include catalogue migrations, media and engine suites alongside CLI
and sync tests. This exercises schema-v9 preservation/rollback/read-only tests
and grouped command validation on each native target. Container lifecycle tests
add nested All/Any rules, live membership changes, exact JSON export preservation,
sync and recloning after server/Compose replacement using generated media.
Older-server refusal remains a simulated protocol test; update server and clients
together, rather than treating these checks as mixed-version interoperability.

Linux run 46077916213 exposed six failing pixels across five snapshots:
List metadata, narrow List, light List, sync conflict and light preview. Image
review found identical dimensions/layout and differences of at most 2/255 per
channel. Extend D96's Linux-only YIQ tolerance 3.0 to those five snapshots, keeping
zero failed pixels, unchanged baselines and the 0.6 other-platform threshold.

Qualification results are recorded in `docs/development.md`; wasm and native
Windows/Linux GUI interaction remain separate from build/package checks.

The first expanded Windows runs exposed two pre-existing catalogue test assertions
that expected Unix mount roots from macOS-style fixture paths. The host-specific
`device_of` implementation correctly returns the Windows root for those foreign
paths. Tests now assert each host behavior without changing production code.

Final D121 validation: [artifact-only release run 46172707782](https://github.com/calligrumpy/iCatalog-app/actions/runs/46172707782) passed Windows x64/ARM64, macOS ARM64, desktop Linux x64, native NAS musl x64/ARM64 and Debian/Fedora/Arch install checks. [UI run 46147477437](https://github.com/calligrumpy/iCatalog-app/actions/runs/46147477437), [NAS run 46147477451](https://github.com/calligrumpy/iCatalog-app/actions/runs/46147477451) and [container run 46147477461](https://github.com/calligrumpy/iCatalog-app/actions/runs/46147477461) passed on the validation branch. Local `task ci` and `task ui:visual` passed. No release was published.


## D122 — Bounded browsing and cancellable scans (2026-11-28)

Large libraries load at most 512 asset rows in the desktop browser per page.
The catalogue exposes a filtered count and bounded page query using the same
SQL predicate, including recursive folders and Smart Collections. Previous/Next
controls expose the complete result set; search and navigation reset to page one.
Selection is scoped to the loaded page, so changing pages clears selections
that are no longer present. Page/filter changes reset browser scroll to the top.
CLI list/find behavior is unchanged.

Visible thumbnail bytes are read from SQLite on the UI thread but decoded by
a bounded background worker; texture upload stays on the egui thread. Queue
capacity and result polling are bounded; a 1024-pixel/16 MiB decode limit is
applied before pixel allocation. The UI checks queue capacity and filters out
stored blobs above 8 MiB in SQLite before copying them into Rust. Generation
keys discard stale results after refresh or sync. Stored preview viewing is
separate.

Import and Update report file counts through a task-local callback. The desktop
shows phase/count and a Cancel scan control. Cancellation is cooperative between
filesystem entries and media operations; it returns a distinct error, and the
existing per-command transaction rolls back all writes from that scan. The worker
remains owned until rollback completes. CLI commands remain synchronous and do
not accept an extra cancellation option.

## D123 — Reconcile roadmap status before task completion (2026-11-28)

Completed D122 progress/cancellation work remained in the roadmap's open backlog,
and completed validation appeared under Next. The existing docs-track-code rule
was not applied across all matching status statements.

Make reconciliation an explicit coordinator completion step: identify relevant
entries at task start, then search the roadmap and related guides for feature
names, decision IDs and pending claims before reporting completion. Remove or
move completed entries, split partial work and preserve validation limits and
historical evidence. Workers identify affected entries in their handoffs; the
coordinator records the result in the devlog, including a reason when no status
change is needed. No separate user request is required. This is an agent workflow
requirement; automated Rust checks cannot establish semantic accuracy of prose.


## D124 — Desktop Settings modal (2026-11-28)

Add Settings… to the native macOS iCatalog menu (Command-comma) and the fallback
File menu (platform command-comma). The existing modal style has Appearance and
Sync — current catalogue sections. Appearance selects System/Light/Dark and saves
immediately; System is the default. One bounded, versioned settings.json beside
workspace.json stores this computer's choice across catalogues. Invalid files
fall back visibly to System and remain untouched until an explicit selection;
failed atomic saves retain the active preference. This extends D113's original
system-only appearance. View retains panel visibility and Reset Layout.

Connection settings reuse the catalogue-ID-bound .sync.toml file. Save connection
settings validates and atomically writes the server address, opening-check option
and opt-in security paths without dispatching sync. Closing/Escape/X discards
unsaved connection drafts; changing an address clears security paths and the
opening-check flag in the draft. Sync/Connect retain operation-specific security
controls, but their standalone Save settings button is removed. An actual sync
attempt to a different address disables the saved opening check. Session-only
security paths remain available to sync, retry checks and preview fetches until
this catalogue session ends; only opted-in paths survive restart. Enabling an
opening check with selected security files requires remembering their paths.
No token contents, appearance choices or connection preferences enter catalogue
snapshots. No schema, protocol, dependency, CLI or engine-command change: these
are local shell preferences, and transfers still use existing L3 commands.

Modal guards cover commands, workspace changes, Finder catalogue switching and
native pickers. Connection settings are unavailable while viewing a recovery
backup; appearance remains available. Checks cover persistence, invalid input,
failed writes/retry, explicit save versus discard, session credentials, native
menu/shortcut routing, and layout in both themes at 1×/1.5×/2×.

Validation: final `task ci` passed (including 189 UI tests), `task ui:visual`
passed against nine reviewed changed/new snapshots, and native macOS
`task ui:smoke` passed both checks including Settings menu/Command-comma.
Independent review found no remaining issues after session-path fixes. Native
Windows/Linux Settings interaction and wasm were not run.

## D125 — Revision-checked Collection deletion from replicas (2026-11-29)

Allow the existing `collection delete --id` command and native confirmation
dialog on an editable replica. Deleting a manual or Smart Collection removes
its membership or rules without deleting assets. A replica detects a Collection
present in its baseline but missing locally and uploads a bounded kind-5
deletion record with the stable UID and baseline revision. The server deletes
only when that revision still matches; a concurrent Collection edit conflicts
and preserves the local deletion draft for explicit recovery.

Schema v10 retains the UID and last revision of every deleted Collection in a
`collection_tombstone` table and rejects reuse of a deleted UID. This makes a
repeated deletion after a lost response idempotent only for the same revision,
without risking a different Collection. The v2 envelope and ordinary baseline
format remain; older peers reject the new schema or record. Conflict recovery
offers an explicit choice between the local deletion and the server Collection,
with the server type, complete bounded Smart rules or a labelled member preview
visible before deciding. Recovery uses the existing durable journal and backup
policy. Update server and clients together. Incremental catalogue pulls
(D162) and Collection conversion (D231) followed separately. Automatic
background sync remains open.

Validation: synthetic v9→v10 migration, rollback, missing-revision and cascade
tests; malformed-wire/baseline tests; real HTTP deletion, lost-response retry,
independent-batch and durable conflict recovery tests; headless native UI
confirmation and conflict-choice tests. `task ci`, `task test:sync` and reviewed
`task ui:visual` passed. Independent read-only review found no remaining
confirmed defect after fixes. Native Windows/Linux/NAS qualification and wasm
were not run for D125.


## D126 — Open accessible originals (2026-12-02)

Desktop asset context menus offer Open original alongside the stored-preview viewer.
The original path is checked on the current computer on a background worker, then
handed to the operating system's default application. Missing, unreadable, relative
or non-file paths and launcher errors are reported in the status bar. The saved
missing flag is not used as an availability check because it may be stale or refer
to another computer. Availability can change between checking and opening; the OS
launcher may accept a request without confirming that the application displayed it.
Read-only and replica catalogues can use the action. The read-only engine command
`original <catalogue> --id <asset>` returns the accessible local path for CLI use.
This does not download originals or change double-click preview behavior.

## D127 — Open originals with preferred applications (2026-12-02)

Desktop asset context menus offer Open With, listing preferred applications and
Other… alongside the existing default-app Open original action. Applications
are named and added or removed in Settings → Applications and stored on this
computer across catalogues. Paths preserve native filesystem representation;
invalid settings remain untouched with an error. The existing read-only original
command checks local accessibility before the platform launch. macOS uses the
native application picker for Other…; Windows requests the system Open With
dialog; Linux requests the desktop portal chooser when available and otherwise
uses the native file picker. The fallback picker selects an application or
executable without saving it. On Linux, preferred applications are executables;
application launch requests do not change the system default. A system chooser
may offer its own default-association controls. Launch and picker failures are
reported; launch acceptance does not guarantee that the application opened the
file. The action does not download originals.


## D128 — Edit preferred applications in a table (2026-12-02)

Settings → Applications presents names, application paths and actions in a
scrolling table. Edit loads a draft where the name and chosen path can both be
changed; Save commits atomically and Cancel discards the draft. Duplicate names
or paths and failed writes preserve the saved entries and keep the draft for
correction. Rows retain their order, and existing computer-local settings need no
migration.

## D129 — Limit further Linux screenshot rounding differences (2026-12-02)

Hosted UI run 46971395371 produced thirteen failing screenshot comparisons.
Comparison of each uploaded image with its committed baseline found a maximum
per-channel difference of 2/255; no geometry changes were observed. Use the
existing Linux-only YIQ tolerance 1.0 for twelve affected snapshots and 3.0 for
the Retina List snapshot, whose one pixel exceeds 2.0. Keep the zero failed-pixel
allowance, existing baselines, and 0.6 on other platforms and unaffected images.
This addresses the measured comparisons; it does not establish a specific
underlying rendering change.

## D130 — Let touchscreen swipes scroll asset rows (2026-12-03)

Grid tiles and List rows use click-only sensing while a touchscreen gesture is
active. This lets the surrounding egui ScrollArea handle a finger swipe that
starts on an asset. A stationary touch tap still selects the asset. Mouse input
keeps click-and-drag sensing for asset dragging and rectangle selection. Other
scrollable panels already use egui's touch drag scrolling. Headless tests cover
touch swipes in Grid, List and Collections and a batched native-style touch tap.

## D131 — Prime touch hit targets before native pointer presses (2026-12-03)

D130's original swipe harness processed each event in a separate frame, hiding
a native-input failure: egui-winit delivers Touch Start, PointerMoved and the
primary pointer press together, but egui hit-tests against the preceding frame's
widgets. Asset drag targets retained the gesture, and the first touch had no
registered ScrollArea drag background. Changing Sense during that frame was late.

A shell egui input plugin now delivers the touch contact/movement first and
defers the pointer press and following events until the next frame, requesting
an immediate repaint. This adds one frame at the input-mode transition and uses
public egui APIs with its existing scroll physics. The immediate reverse
transition primes mouse drag targets too. Pending touch presses are discarded
on cancellation or focus loss, with the primed contact cancelled on focus loss.
Touch gestures cannot start rectangle selection in asset gaps.

The harness installs the same input plugin as the native app and batches events
as egui-winit does. Regressions cover first/repeated Grid/List swipes, Collections,
Grid gaps, rapid taps, interruption before the deferred press, and subsequent
mouse dragging. The original batched swipe tests failed before this fix.
No platform-specific input API, dependency patch, catalogue or sync change.
The owner reported improved one-finger scrolling on a Windows touchscreen after
retrying this fix. Broader physical testing remains open; synthetic tests do not establish
native Windows/macOS/Linux interaction qualification.

## D132 — Add a security review role (2026-12-03)

Add an on-demand, read-only `security_reviewer` role alongside the general reviewer.
It traces trust boundaries and concrete attack paths in assigned work, including sync,
untrusted files, dependencies and deployment. OWASP API Security Top 10 and applicable
ASVS requirements are prompts rather than a compliance claim. The role inherits the
session's permissions; its read-only boundary is instructional. It does not replace
tests or independent human assessment.

## D133 — Prepare releases as drafts (2026-12-03)

Add a project-scoped publishing skill for alpha, beta and stable releases. Dispatch the release matrix manually against a draft tag; upload eight checked packages and checksums only after the build, install and NAS jobs pass. Verify assets before separately publishing the draft. Artifact-only dispatch remains available. Explicit recovery permits replacement and published-release uploads, preserving historical packaging repair without silently clobbering releases. Dispatched tooling overlays remain as in D34. The draft-status check is not atomic with GitHub's upload API. Validation update: the draft-first workflow passed in [v0.4.0-alpha.2 run 47435106322](https://github.com/calligrumpy/iCatalog-app/actions/runs/47435106322), including the final upload job.

## D134 — Show scan results in a desktop notification (2026-12-03)

Import and Update keep live progress and cancellation controls in the footer. On completion, the desktop shows a dismissible egui card with core metrics. The latest result for the current catalogue can be reopened from View → Last scan result. Successful results dismiss after ten seconds of focused time; failures and results with counted errors await dismissal. A native system alert fires when the desktop window is in the background. macOS uses its notification API, Windows uses WinRT, and Linux calls `notify-send` when available. System alerts are best effort and do not affect command results. The result is session-local UI state.

## D135 — Show a catalogue home screen on desktop launch (2026-12-03)

Show a Photoshop-style home screen for iCatalog when the desktop app opens without an explicit catalogue path. It lists recently opened catalogues and provides prominent New and Open buttons, so people can reach a catalogue without navigating the browser first. New creates a catalogue through the existing command; Open selects and validates an existing one. Selecting a recent entry opens that catalogue, with an actionable error if it has moved or is unavailable. A launch with an explicit catalogue path or Finder document opens that path directly. This replaces the no-argument default-catalogue startup behavior. Keep the bounded recent list in local desktop settings rather than in a catalogue or the sync protocol. The native egui home screen and headless interaction tests implement this decision. The home layout follows the PhotoCraft reference at a high level: a narrow left action rail and a wide right pane for recent catalogues, using iCatalog's own controls and assets. Recent rows gain a full-width contrasting background on hover while remaining unframed at rest.

## D136 — Close the current desktop catalogue to Home (2026-12-04)

Add File → Close to the native macOS and in-app File menus, with the platform's command-key shortcut. Closing releases the current catalogue and returns to the D135 home screen in the same window; it does not quit iCatalog. Keep the recent list, appearance and workspace state so the catalogue can be reopened. Disable or reject Close while a command, picker, modal, preview or unsaved keyword draft needs attention, using the existing catalogue-switch guard. Native menu events received during sync/recovery are discarded rather than applied after the busy state ends. A failed catalogue reopen after sync may also be closed from its recovery screen. Close is shell navigation, with no catalogue, schema or sync write.

## D137 — Add native Windows installers beside portable archives (2026-12-04)

Build per-user x64 and ARM64 MSIs with WiX 5.0.2 on the native Windows release runners. MSI provides standard install, upgrade and uninstall behavior for both the desktop app and CLI, and permits managed deployment. Install under the current user's Local AppData Programs directory without elevation. Add a Start menu shortcut and register `.icatalog` for Open with and Default apps without taking over the user's chosen default. Keep the existing ZIPs and their opt-in association helper for portable use. Include the same licence notices in both formats. WiX 5 is pinned to avoid WiX 6/7's Open Source Maintenance Fee terms; it is a build tool, not an application dependency. The release matrix tests MSI install, CLI use, registration and uninstall on each native architecture before publishing. The upload now expects ten packages plus checksums. MSI ProductVersion uses the numeric X.Y.Z part of prerelease versions, with same-version major upgrades allowed. Signing remains separate. Windows x64 and ARM64 MSI install/uninstall checks passed in [v0.4.0-alpha.2 run 47435106322](https://github.com/calligrumpy/iCatalog-app/actions/runs/47435106322).

## D138 — Preserve release ordering and independent Windows registrations (2026-12-04)

Run tagged application tests before overlaying current packaging on recovery builds, including NAS tests. Check the current upload script separately against the exact ten expected asset names. Map alpha, beta, RC and stable releases to increasing MSI numeric versions and reject unsupported version ranges, so stable upgrades RC while an older RC cannot replace stable. Give the MSI its own ProgID and Default Apps registration, leaving the portable ZIP helper's existing identity intact. The Windows lifecycle check covers removal in both orders. Hosted MSI validation passed in [v0.4.0-alpha.2 run 47435106322](https://github.com/calligrumpy/iCatalog-app/actions/runs/47435106322).

## D139 — Edit annotations across selected assets (2026-12-04)

The desktop Details panel offers Rating, Label and Add keyword for a multiple-asset selection. Label is the existing 0–7 annotation field. Uniform rating and label values are displayed; differing values show Mixed. Each action captures the selected asset ids and dispatches one `edit` command. `edit --assets` accepts bounded, deduplicated ids as an alternative to `--id` and applies the change in one transaction. Existing keywords on each asset are preserved when adding a keyword, including names containing commas. An aggregate catalogue query supplies the common or mixed rating and label state. No schema or sync protocol change is needed.

## D140 — Keep Windows ARM64 builds independent of the x64 toast library (2026-12-04)

The pinned `winrt-notification` crate links a Windows import library that it does not supply for ARM64. Use it for Windows x64 background scan alerts only. Windows ARM64 keeps the same in-app scan result card and View menu action without a system toast. This allows the native ARM64 desktop package to link while preserving scan results. Revisit the alert when a suitable native ARM64 notification library is qualified.

## D141 — Share Windows scan notifications across x64 and ARM64 (2026-12-05)

Replace the x64-only toast crate with the safe Rust bindings already used for Windows APIs, updated to a version with a safe COM apartment initializer. Build a text-only WinRT toast on the background notification thread for both Windows architectures. Register a distinct per-user AppUserModelID for portable launches, and put the same ID on the MSI Start menu shortcut. Registry and WinRT failures are best effort and do not change the scan result or in-app card. [Artifact-only run 47569668986](https://github.com/calligrumpy/iCatalog-app/actions/runs/47569668986) passed native x64/ARM64 compilation and MSI shortcut checks; a logged-in desktop check is still needed to confirm visible system presentation. D141 supersedes D140's ARM64 omission without changing catalogue commands, schema or sync.

## D142 — Show the installed version and check releases on request (2026-12-06)

The desktop About window is available from Home and an open catalogue, and shows the installed package version. Its Check for Updates button runs on a worker; `icatalog check-updates` offers the same catalogue-free command in the CLI. Both dispatch the `icatalog-sync` command through an in-memory engine context, using the existing HTTPS client. The command compares published GitHub release tags as semantic versions, excludes drafts, and considers prereleases only when the installed version is a prerelease. Network access occurs only on explicit request and has a timeout and response-size limit. The result links to the releases page; installation and automatic update checks are outside this feature. No catalogue, schema or sync protocol change.

## D143 — Manage imported sources from the Folders panel and CLI (2026-12-07)

Add `source list/show/rename/relink/forget` and a Manage Sources dialog in the
Folders panel. The server or standalone catalogue owns source changes. Rename
persists the source label and its root folder name. Relink checks expected
relative paths against stored hashes, allows missing originals, and requires at
least one verified original. It updates the root identity and asset paths
atomically while preserving row IDs, annotations, previews and memberships.
Forget either detaches owned assets to Unassigned or removes their catalogue
entries. Original media stays on disk. Relink and Forget require a preview
token. Source ownership follows the folder's source ID, including for nested
roots. Update preserves existing ownership. Explicit import can reattach an
Unassigned asset at the same path when the content still matches. The existing
schema and sync protocol carry source changes through catalogue snapshots.

## D144 — Refresh one asset from its original (2026-12-07)

Add **Refresh** to Grid and List asset context menus. It runs the background
`refresh --id <asset>` engine command for the clicked asset, including when
several assets are selected. The CLI accepts
`icatalog refresh <catalogue> --id <asset>`. Refresh uses the same bounded
media ingest as Update and preserves the asset ID, annotations and Collection
memberships. If a replacement does not decode, the catalogue keeps the last
good record and thumbnail. A missing original is marked missing when its source
is available. An offline source reports an error and retains its previous state.
Refresh is available on editable standalone and server catalogues.

## D145 — Reveal an original in the system file manager (2026-12-07)

Add **Reveal in Finder** on macOS, **Reveal in Explorer** on Windows and
**Show in File Manager** on Linux to the Grid and List asset menus. The
desktop uses the existing read-only `original` command with the clicked
asset's ID and expected UID. It reports inaccessible originals in the
status bar. Finder and Explorer receive requests to select the original.
On Linux, the desktop asks the file manager to select it through the
freedesktop FileManager1 interface and opens the containing folder when
that interface is unavailable.


## D146 — Manage subfolders and protect originals (2026-12-07)

Use the shared `folder` command to create and rename real subfolders and move
selected originals within one mounted source and filesystem. Review the
destination and item count in the desktop before a move. File operations
preserve catalogue identities, annotations and previews. Exclusive filesystem
operations refuse collisions and the engine journals the operation before
changing media. Recovery checks recorded identities, resumes explicitly, and
preserves files when it cannot resolve a path safely. Catalogue replacement
and path changes wait for recovery.

File operations are available by default on editable standalone and server
catalogues. A launch flag, `ICATALOG_READ_ONLY_MEDIA=true` or a persisted desktop
preference can protect originals while allowing catalogue edits and sync.
The supplied Compose service enables protection and mounts the originals
read-only. Native filesystem permissions provide the OS boundary. File move
behaviour follows the interaction documented in the [iView MediaPro 3 manual](https://manualzz.com/doc/31481202/iview-3-mediapro-user-manual).

## D147 — Give each newly imported asset a fresh identity (2026-12-08)

Import and Update assign a random 128-bit UID when inserting an asset. The
content hash continues to identify duplicate bytes. Updating an existing row
preserves its UID, including UIDs allocated under D13 and D66. After Forget
removes an asset, importing the same bytes creates a distinct sync target even
if SQLite reuses its row number and its annotation revision matches an offline
replica's baseline. Protocol v2 already carries opaque UIDs. Existing catalogues
and replicas require no migration.

## D148 — Bind folder recovery to the reviewed operation (2026-12-08)

Record a fresh operation ID when creating a file-operation journal. Pending
returns that ID alongside the paths. Recover and Cancel require the reviewed
ID and compare it under the file-operation lock before touching originals,
catalogue rows or the journal. This also distinguishes two moves with identical
paths. The desktop passes the ID from inspection through its worker. Existing
version 1 journals can still be inspected and recovered with the ID supplied
by the current CLI or desktop.

## D149 — Add a codebase review role (2026-12-09)

Add the on-demand, read-only `codebase_reviewer` role for broad codebase and
area reviews. It maps the requested scope, traces shared invariants through
callers and state changes, checks sibling operations, and reports examined and
unexamined areas. The existing `reviewer` continues to review specified changes.
Both roles report concrete evidence and the limits of their verification.

## D150 — Add a test specialist role (2026-12-09)

Add the on-demand, read-only `tester` role for test coverage analysis and
verification. It maps behavior to entry points and existing assertions, proposes
specific regression scenarios and runs relevant checks using disposable data.
It reports defects and platform gaps to the coordinator, who owns test and fix
implementation. This does not replace the existing independent review roles.

## D151 — Review offline edits to an asset deleted on the server (2026-12-11)

Record a deleted-asset conflict when the verified server snapshot lacks the UID
of an asset with pending annotation edits. Save its bounded display name and draft
in the companion journal and back up the replica before replacement. The CLI and
desktop expose one explicit choice to accept the server deletion. Apply verifies
the reviewed UID and backup before completing sync, preserving the backup.
A reimported asset keeps its independent identity and annotations. The journal
record is local to the client and older clients reject it during conflict
inspection. The catalogue schema and sync protocol are unchanged.

## D152 — Ten color categories for assets (2026-12-11)

Rename the desktop Label control to Category and show ten fixed named color
swatches preceded by a slashed clear swatch. Each asset can have one active
color. Grid and List show an assigned color marker. Details applies edits through the existing
single- or multi-asset edit command, and Smart rules choose a category by name.

Preserve labels 1–7 as Red, Orange, Yellow, Green, Blue, Purple and Pink based
on the existing XMP mapping. Add Teal, Brown and Gray at IDs 8–10. Zero remains
uncategorised. Embedded XMP uses the expanded palette for newly imported
assets, including Grey as an alias for Gray.

Use schema v11 to extend the annotation and rule constraints, preserving
existing data, revisions and baselines. Keep the CLI option, JSON predicate
and sync field named `label` with their existing numeric representation.
Upgrade server and clients together.

## D153 — Add a native accessibility review role (2026-12-13)

Use the on-demand, read-only `accessibility_reviewer` to review complete desktop
workflows. It traces keyboard reachability and focus, inspects AccessKit semantics
and records screen-reader feedback when exercised. Findings identify the evidence
for each barrier and the steps or platforms still unverified. The `native_ui` role
continues to own accessible implementation and fixes.

## D154 — Keyboard access to asset menus (2026-12-13)

Use the existing Grid and List asset menu for keyboard and AccessKit requests.
Shift+F10 and the Menu key open it at the focused photo. Reuse the selection
and membership commands used by the pointer menu. After toggling membership,
restore focus by asset UID. If the photo leaves the filtered view, focus its
neighbour or the search field when the view is empty.

## D155 — Share Clippy settings across the workspace (2026-12-13)

All workspace members inherit the six panic-related Clippy denies and
`unsafe_code = "forbid"` from the root manifest. One root `clippy.toml` provides
the same test allowances for `unwrap()`, `expect()` and `panic!` to every member.
Disable the default compile-time constant allowances for `unwrap()` and
`expect()` so production code requires the same review everywhere.

## D156 — Run workspace unit and integration tests concurrently by default (2026-12-13)

Use `task test` for local workspace tests and for the test step in `task ci`.
Build the workspace once with Cargo, run the unit and integration suites
concurrently through Task, then run doctests after both suites pass. A warm
macOS ARM64 run took 70 seconds and matched the ordinary Cargo run's 55 test
binaries, five doctest targets and passed and ignored test names.

## D157 — Keep line-level dependency symbols in development builds (2026-12-13)

Keep full debug information for the workspace crates and emit line tables for
their dependencies in the dev profile. Tests inherit the same settings and can
reuse dependency artifacts. In two clean macOS ARM64 CLI builds with the same
lockfile and cached sources, elapsed time fell from 110 to 88 seconds. Developers
can opt a dependency back into full symbols when debugging its internals.

## D158 — Reuse dependency builds and native CLIs in GitHub Actions (2026-12-13)

Install checksum-pinned Task release binaries on hosted runners. Cache compiled
Rust dependencies for each UI runner and native NAS target. PRs can restore
caches and successful main pushes populate them. Each PR revision runs the
full matrix and supersedes the previous in-progress revision. Run Docker and
Compose checks with the native CLI already built by each NAS job on PRs and
main pushes. Keep the manual Docker workflow available. The Windows workspace
gate also checks ZIP file association, alongside the Rust hard-link and archive
tests already covered by the suite.

## D159 — Explicitly release the desktop settings lock (2026-12-13)

Release the lock when the settings save ends, before dropping its file
descriptor. A concurrent Unix child can inherit the open file description
until exec. An explicit unlock lets the next save proceed after the first
save finishes, even while a duplicate descriptor remains open. A save still
fails promptly if another writer holds the lock.

## D160 — Publish the verified GitHub release draft by ID

The alpha.4 tag had a draft with all ten packages and a separate published
release with only GitHub's source archives. Attach the verified packages to the
published entry for alpha.4. For future tags, use `task release:publish` to
verify a unique draft, its channel and the uploaded SHA-256 manifest against
GitHub's asset digests. Publish that draft by ID and resolve the tag afterward
to confirm GitHub serves that release.

## D161 — Local image descriptions and People

**Status:** D163 implements the first local description prototype.
D164 adds Florence-2 Base FT. D165 adds SmolVLM-500M-Instruct to the
[Apple Silicon comparison](description-comparison.md).
CPU-only NAS testing remains open. People remains proposed.
Hosted captioning is optional and depends on what the local prototype shows.

Start with downloadable local model weights so captioning can run offline
without an API key. Prototype BLIP base using the existing Candle Rust example
and compare it with Florence-2 base for more detailed captions. Evaluate
search usefulness, incorrect details, peak memory and batch throughput on
Apple Silicon and a CPU-only NAS. The production model and runtime depend on
that evidence and on licensing and packaging checks.
[Candle BLIP example](https://github.com/huggingface/candle/tree/main/candle-examples/examples/blip)
[Florence-2 model card](https://huggingface.co/microsoft/Florence-2-base-ft)

Use a separate face detector and similarity model for a People view. YuNet
and SFace are candidates. People supply the names and review later matches.
Keep face embeddings local and share only confirmed person tags across
replicas once their representation and edit rules are defined.
[YuNet](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet)
[SFace](https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface)

If hosted captioning is added, require the user to choose it for a batch.
Send resized image pixels without embedded metadata and keep credentials
outside the catalogue and sync settings. Surface provider usage costs before
submission. See [local descriptions](architecture.md#local-descriptions-d161d163d164d165).


## D162 — Incremental catalogue pulls (2026-12-15)

The owner chose smaller downloads and automatic full fallback. Established
replicas negotiate an optional v2 block transfer. The NAS prepares and hashes a
consistent compact SQLite snapshot and temporarily retains its open file.
Clients reuse matching 4 KiB blocks from the reserved local file and download
the missing blocks. SHA-256 verifies both the selected blocks and the staged
catalogue. The verified file goes through the existing baseline, conflict,
backup and durable replacement workflow.

Full pulls cover older peers, first sync, clones, small estimated savings and
expired or superseded snapshots. The transfer uses the existing authentication
and SQLite model. The NAS still prepares a full snapshot. See
[the protocol and limits](sync.md#incremental-catalogue-transfer-d162).

## D163 — Searchable BLIP Base prototype (2026-12-17)

Use an opt-in native Candle CPU build for English caption generation. The
owner chose CLI and desktop generation, catalogue storage and preview-only
input. Missing or invalid previews are reported and skipped. Start with BLIP
Base on Apple Silicon and use a repeatable retrieval benchmark for later
model and NAS comparisons.

Store one current result per asset using the existing metadata mechanism
and pull-only sync. Keep the imported caption separate. Include descriptions
in general search and provide a CLI description-only filter. Snapshot the
selection, release the reader for inference and commit each verified result
individually so cancellation and failure allow resumption. See the
[prototype workflow](development.md#local-image-descriptions).

## D164 — Compare local description models (2026-12-17)

Keep BLIP Base as the default. Offer Florence-2 Base FT detailed captions
through the same native feature, verified preview path and command. The CLI
accepts a model per generation job. Desktop Settings applies the choice
until quit. Each asset retains one current result. Changing the selection
alone leaves saved text untouched. A successful regeneration replaces that
asset's previous result, with a check for concurrent changes.

Measure both pipelines on the same 50 public-domain images, with an option
to rerun the original nine. The [Mac comparison](description-comparison.md)
covers search, caption errors, time and memory. Production selection and NAS
qualification remain open.

## D165 — Local SmolVLM captioning (2026-12-19)

Use the pinned SmolVLM-500M-Instruct checkpoint to evaluate a short English
instruction through the existing native CPU feature. Reuse Candle's SigLIP
and Llama components with the checkpoint's learned projection. Use a single
512 × 512 view to bound the work per image. Omitting high-resolution tiles
can lose small subjects and text. Keep BLIP Base as the default.

Use the same [benchmark](description-comparison.md) and stored preview path
as D164. Changing models remains explicit. The result is a description only.
Generated text never changes user keywords or the imported caption.

## D166 — Default to SmolVLM for descriptions (2026-12-19)

The owner chose SmolVLM-500M-Instruct as the prototype default after the
[50-image comparison](description-comparison.md). This supersedes the BLIP
default in D164 and D165. New desktop sessions, CLI generation and the
benchmark use SmolVLM when no model is selected. BLIP Base and Florence-2
Base FT remain available. Existing descriptions change only when generation
successfully replaces them.

## D167 — Generate stored previews from the desktop (2026-12-19)

File offers whole-catalogue generation regardless of the current filter.
Grid/List context menus use the captured selection. An unavailable viewer can
generate its own preview and reload it. All three require an explicit action
and an editable standalone or server catalogue. Viewing alone stays read-only.
Replicas keep the existing Fetch preview action.

Extend `previews generate` with selected IDs and optional expected identities.
The desktop binds jobs to the open catalogue and selected asset UIDs.
Generation reuses valid previews, respects the existing storage mode and
reports progress and counts. Cancel rolls back the command transaction.
External cache files may remain. No change to Import, Update, schema or sync
protocol.

## D168 — Remove stored previews (2026-12-19)

Use the existing `previews` command with `remove --assets 1,2` or
`remove --all true`. File and Grid/List require confirmation. The worker
checks the open file identity for both generation and removal. Removal
revalidates the reviewed catalogue generation, catalogue ID and selected
asset UIDs inside the command transaction.

Remove the targeted preview references and generation markers and prune
unreferenced blobs. External files may be shared across catalogues and
stay on disk. Generation will rebuild missing references from originals.
Replicas receive the change on their next pull. No migration or protocol change.

## D169 — Group desktop menus by task (2026-12-21)

Keep New, Open and Close in File. Group Import, Update and Last scan result
in Catalogue, followed by a separator and the two whole-catalogue preview
actions. The labels retain the scope because Grid and List offer similar
actions for a selection. Server holds Connect to Server and Sync. View
holds Panels and Reset Layout.

Use the same groups in native macOS and in-app menus with a catalogue open.
Keep application commands in their platform locations and preserve the
existing shortcuts, availability checks and confirmation dialogs.

## D170 — Keep project instructions within the shared budget (2026-12-21)

The 60,406-byte root guide exceeded the default 32 KiB budget. Codex stopped
before the completion and review rules. The legacy subtree also needs room
for its own guide.

Keep durable rules and links in the root guide. Maintain feature descriptions,
command examples, release evidence and current status in the relevant docs.
Feature work alone no longer calls for a root guide edit. Keep D123's roadmap
review and same-change documentation requirement. Check the combined size of
affected instruction files as described in [the agent guide](agents.md#maintaining-project-instructions).

## D171 — Clarify test fixtures and isolated worker builds (2026-12-21)

Keep production media dependencies in `icatalog-media` (D8). The engine may
use its existing `image` dev-dependency to build synthetic fixtures for tests.
Production decoding and metadata extraction still go through the media crate.

Workers need separate Cargo target directories to avoid sharing the build
lock. Set `CARGO_TARGET_DIR` in the worker environment where possible. If an
inline assignment is needed, a bare task approval does not cover the modified
command. Follow the [worker approval guidance](agents.md#coordination-rules).

## D172 — Preserve local undos after an interrupted upload (2026-12-21)

A server can commit an upload before its reply is lost. If a user then
restores the old rating, a comparison with the last successful baseline
alone misses the undo. A newly created Collection deleted locally after
upload has the same problem.

Before posting edits, record their stable keys in the existing recovery
companion, bound to the replica baseline. Keep offline editing available.
On retry, compare reverted entries with the verified download and offer
conflict review where the two sides differ. A local tombstone for an
uploaded creation cannot authorise deletion on the server.

Before resuming a staged replacement, compare the active file with the
pre-replacement backup. Different drafts can share an ID and generation.
Retire the keys only when finalising the matching installed snapshot.
Keep the catalogue schema and protocol v2 unchanged. Older clients lack
this check, so finish interrupted uploads with an updated client.

## D173 — Shared status bar with an arrow cursor (2026-12-22)

Use one footer component for Home and the catalogue. Each screen supplies
its content and keeps its own panel ID so egui tracks their sizes separately.

Home and catalogue status messages are read-only. Show the standard arrow
when hovering over them, including the catalogue file name. Preserve text
selection so users can copy messages and leave button cursors unchanged.

## D174 — Read the saved Moko PNG (2026-12-22)

Use the root `preview.png` in the observed Moko v1 ZIP. Require the
`mokobrush` version 25 manifest with codec `native-half-v3` and validate both
sets of dimensions. Keep canvas dimensions on the asset and use the saved
pixels without enlargement. Never follow document paths or decode layer packs.

Share the ZIP and PNG limits with Rebelle and Procreate/ProCraft. Keep the
existing catalogue commands, generator version and sync protocol. The optional
corpus checks the original PNG bytes and compares pixels with the export.
See [Moko evidence and limits](moko-format.md).

## D175 — Rate selected assets from the keyboard (2026-12-22)

Use Ctrl or Cmd with 1–5 in Grid and List to set an absolute star rating.
Send one `edit` for the current selection, including when Details is hidden.
Ignore key repeats and keep the existing focused star controls for clearing
ratings and editing Smart Collection rules.

Respect the workspace and catalogue edit guards. Leave text input and
popups alone. If reloading Details would discard an unfinished keyword,
keep the draft and tell the user how to finish it first.

## D176 — Open a stored preview with Space (2026-12-22)

In Grid and List, plain Space opens the D101 viewer for the focused asset,
or the primary selection when no widget has focus. Leave Space available to
other controls and ignore key repeats. Check for a preview reference before
opening so a thumbnail alone does not bring up a dialog. Reuse the same
UID-checked preview command as double-click. Generation and fetching remain
explicit actions.

## D177 — Centre images in the preview dialog (2026-12-22)

Centre the image in the space between the zoom controls and the footer.
Keep the existing Fit and 100% scales. At 100%, centre each dimension that
fits and let the user scroll from edge to edge in any larger dimension.

## D178 — Browse a selection with Space and the arrow keys (2026-12-22)

With multiple assets selected, Space opens a carousel in Grid or List order.
Start on the focused member or the primary selection. Left and Right wrap
at the ends, as do the Previous and Next buttons. Keep the browser selection intact.
Show the filename and position even if the preview is missing. Keep generation
and fetching explicit and specific to the current item.

Capture asset IDs and UIDs when the viewer opens. Reuse D101's single
background reader and texture. If navigation overtakes a read, discard the
result and load the latest requested item. A picker, fetch or generation
keeps its current target until it finishes.

## D179 — Place carousel controls beside the image (2026-12-22)

Use filled triangles in rounded square buttons at the left and right edges
of the viewing area. Centre both buttons vertically and reserve equal space
so they leave the image and scrollbars visible. Keep Previous and Next as
accessible names and show the arrow key shortcuts on hover.

## D180 — Centre preview captions below the image (2026-12-22)

Centre the filename directly below the viewing area. Centre the carousel
position in the footer alongside Close, moving it below the buttons if
space is tight. A single preview shows only the centred filename.
Shorten long names in the middle, retaining the full filename on hover and
for assistive technology.

## D181 — Bind desktop writes to the open file (2026-12-23)

Desktop engine workers reopening an existing catalogue for edits use the
current schema and compare the file identity captured at open. Replacing a
catalogue with a copy can preserve all row UIDs. Reopen the intended file
before retrying. Smart rule previews use a read-only connection.

## D182 — Keep manual Sync bound to the reviewed replica (2026-12-23)

Capture the desktop file identity before releasing the reader for Sync or
recovery. Check it on the worker connection. When the dialog opened on a
replica, require its baseline under the sync writer reservation, including
for manual Sync. A standalone copy still requires acknowledgement.

## D183 — Check the resulting sync baseline before committing uploads (2026-12-23)

The server encodes the complete post-edit baseline under the transaction
that applies an upload. If independent edits together exceed a sync limit,
roll back the batch and its generation changes. Clones and downloads use
the same encoder.

## D184 — Bind conflict actions to the reviewed choices (2026-12-23)

Derive the current session ID from the durable journal session and all saved
choices. Read the ID and displayed values together. Verify the ID under the
writer lock before changing choices or preparing Apply. Return the resulting
ID from Choose and retain it in the desktop dialog. Existing journals need
no migration and the HTTP protocol is unchanged.

## D185 — Keep a keyword draft with its selected assets (2026-12-23)

Details associates unfinished keyword text with the set of selected asset
UIDs. A rating or category edit that reloads the same selection preserves
the text. A successful Add clears the submitted draft. A different selection
cannot inherit it.

## D186 — Restore displayed Collection identities after sync (2026-12-23)

Sync, conflict Apply and staged recovery capture UIDs from the desktop
sidebar before replacement. Resolve those UIDs in the resulting catalogue.
Drop vanished Collections and reset the range anchor. If none survive, show
all assets.

## D187 — Allow rollback before inspecting sync recovery (2026-12-23)

During a writable open with a sync companion, inspect both existing files
using SQLite connections that permit automatic rollback of hot journals.
These probes never create or migrate databases. Keep the retained handle
read-only when migration is deferred. Explicit read-only opens stay read-only.

## D188 — Recheck the reviewed Collection before saving (2026-12-23)

The desktop supplies the displayed UID and original name when renaming a
Collection. Edit Rules also supplies the original Smart rules. Compare these
values under the command transaction before writing either field. Compare
canonical expressions so equivalent stored representations remain editable.
Keep the draft open if the check fails.

## D189 — Reserve aliased original paths during external preview writes (2026-12-23)

External preview generation, conversion and fetching compare the recorded
path and resolved parent directory before publishing a JPEG. Check missing
originals too. Build a bounded set of potential cache filenames once per
batch, falling back to paged matching if it fills up. New entries use
exclusive publication. Reuse identical bytes and limit replacement of
different bytes to repairs of referenced external previews.

## D190 — Bind conflict recovery to the reviewed replica baseline (2026-12-23)

Require the tracked server generation and a digest of the reviewed
baseline under the catalogue writer reservation before applying a merge
or retrying its transfer. Store the digest in the opaque session identity.
For older companions check the recorded server values and revisions
against the baseline. Reject untracked replacements before local writes.

## D191 — Revalidate the source and affected originals (2026-12-23)

Bind source tokens to the catalogue file identity and displayed source
details. For Relink and both Forget modes include ordered asset IDs, UIDs,
paths and hashes, in bounded pages. Recompute the token in the command
transaction. Older tokens require another preview.

## D192 — Guard Clear all against concurrent annotation edits (2026-12-23)

Clear all supplies the reviewed catalogue generation alongside the selected
asset UID. The edit command checks this optional generation inside the
transaction, including for batch edits. Reload Details on generation changes.

## D193 — Respect local edits after a committed merge (2026-12-23)

Resume prepared writes only in the applying phase. Once the journal
records applied, validate the session, replica baseline and any required
backup, then retry transfer using the current local state.

## D194 — Protect conflicted entities during review and recovery (2026-12-23)

Check stable asset and Collection keys against the replica companion
inside engine transactions. Refuse changes to affected records while
review, prepared writes or a failed replacement retry still depend on
them. Allow unrelated work and edits after a committed local merge.

## D195 — Confine discovered originals to the scanned root (2026-12-23)

Import retains the selected directory identity through discovery and
processing. Open each candidate beneath that root, including cache checks
and reattachment. Check both selected and recorded roots before accepting
the scan. Update uses its walk root for unassigned files.

## D196 — Keep unfinished keywords attached to their original selection (2026-12-23)

A changed or empty selection exposes the read-only keyword text, Copy
keyword and Discard draft in the footer even with Details hidden. Only
the original selection can submit the draft.

## D197 — Restore Collection filters in the refresh snapshot (2026-12-23)

Resolve the displayed or pre-sync Collection UIDs in the same SQLite
snapshot as the membership query. Keep surviving selections in their
original order, return to All when none remain and clear range anchors
whose rows disappeared or changed identity.

## D198 — Bound legacy Collection identities across catalogue upgrades (2026-12-23)

Schema v12 replaces only exact v7-generated UIDs above 1,024 bytes
with a namespaced SHA-256 digest of the entire original UID. This keeps
independent upgrades deterministic and distinct catalogue IDs separate.
Keep uniqueness and tombstone checks active throughout the repair and
restore immutability in the same transaction. Update server and clients
before opening catalogues for writing.

## D199 — Reject ambiguous original paths (2026-12-23)

Original, Refresh and new preview generation require an absolute local path
without unresolved raw path bytes. Generation checks a recorded content
hash before storing new pixels. Refresh can establish the hash for an
unambiguous file. Cached viewing remains independent.

## D200 — Validate grid pixels before reuse (2026-12-23)

Check the derivation, generator, JPEG boundaries, bounded decode and
recorded dimensions before either unchanged path in Update and Refresh.
Limit reads of cached grid JPEGs to 8 MiB. Rebuild damaged entries from
the original in the command transaction and retain the fast path for
unchanged originals with a usable thumbnail.

## D201 — Preserve native paths in the legacy dump example (2026-12-23)

Read OS arguments without text conversion. Report file reads separately
from parse errors, continue with later paths and return failure if any failed.

## D202 — Distinguish Pascal paths from IPTC markers (2026-12-23)

With items remaining, inspect the next fixed head and bounded PICT v2
header before consuming 0x1c or 0x1d as metadata. Synthetic path lengths
27–30 with and without preceding IPTC cover both cases.

## D203 — Keep draft and submitted search text separate (2026-12-23)

Only Enter, Search and Clear update the filter. Refreshes after editing,
navigation, preview work and retries reuse the submitted query while
preserving draft text. Opening a backup or cloning resets both.

## D204 — Bound RAW fallback JPEG retries (2026-12-23)

Advance the start marker search monotonically and share a budget of
two walk iterations per input byte across all candidates. Charge segment,
fill-byte and entropy loops, retain candidates already found and keep
declared CR3 preview walks inside their boxes.

## D205 — Validate legacy trailer offsets (2026-12-23)

Reject chunk offsets outside the item area, bound reads to the declared
boundary and require the item walk to end there for both 025i and 030i.

## D206 — Submit a keyword with Enter in Details (2026-12-23)

The Keywords field vertically centres its hint and typed text. Pressing
Enter in the field uses the same Add action for one or more selected assets.
Both paths trim surrounding whitespace, ignore empty names and clear the
submitted draft only after the edit succeeds (D185, D196).

## D207 — Use a bin button for each assigned keyword (2026-12-23)

In Details, each assigned keyword has a compact bin button. The icon
matches the height of the adjacent text. Its tooltip and accessible name
identify the keyword it removes. **Clear all** keeps its text label so the
two actions are easy to distinguish.

## D208 — Restart the desktop app on source changes (2026-12-23)

`task ui:watch` uses a pinned, project-local Watchexec to restart the same
Cargo command as `task ui:run`. Task's built-in watcher left the running
macOS app unchanged during testing. Keep restarts opt-in because stopping
the process discards unsaved state. The normal launch and CI do not need
Watchexec.

## D209 — Check the displayed Collection revision before deletion (2026-12-24)

The desktop reads the local revision alongside the Collection in the browser
snapshot. Delete checks that revision and UID inside its command transaction
before removing membership or rules and recording a tombstone. Unrelated
Collection changes leave the confirmation valid.

## D210 — Preserve connection settings at a Clone destination (2026-12-24)

Clone checks for current and legacy desktop settings before download and
again before publication. The desktop publishes its first preferences file
with an exclusive hard link. A late collision leaves the completed replica
and existing settings intact and reports the settings error.

## D211 — Keep keyword recovery available after a failed reopen (2026-12-24)

Show Copy and Discard on the reopen error screen while a keyword is pending.
Close still requires an empty draft. A hidden conflict dialog may be closed
with the failed session because saved conflict choices are durable.

## D212 — Deduplicate additions after refreshing known assets (2026-12-24)

An edited original and a copy can appear in either order in a scan. Defer
new paths until existing in-scope hashes have been refreshed. Reopen each
directory against its recorded identity and roll back on a mismatch.

## D213 — Validate original paths before planning moves and renames (2026-12-24)

Apply the original viewer's absolute path and raw byte checks to every moved
asset and every asset beneath a renamed folder. Refuse ambiguous locations
before creating the recovery journal or changing the filesystem.

## D214 — Bind lazy browser reads to the displayed assets (2026-12-24)

Verify each displayed UID and content hash in the same SQLite snapshot as
the requested metadata or thumbnail. Drop stale results and refresh the page
without retargeting an open menu or viewer.

## D215 — Check folder scope before restoring a search (2026-12-24)

A reused folder number can point at an unrelated source. Compare the source
identity, folder path, parent and source ID when restoring the scope. Keep
source label changes. Compare the whole row for legacy folders. Identical
recreation at the same location remains indistinguishable without a folder UID.

## D216 — Retain asset identity across case-only filename changes (2026-12-24)

Match candidate filenames within their recorded parent using Unicode folding.
Require matching canonical paths and recheck through the scan root. This
keeps distinct directory entries separate even when they share an inode.
Update adopts a confirmed spelling after a successful read. This does not
repair existing duplicates or infer arbitrary renames.

## D217 — Keep original and preview reads on the opened copy (2026-12-24)

Two copies can share catalogue and asset IDs while referring to different
files. Carry the opened file identity through deferred launch, read-only
worker dispatch, preview navigation and retries. Check the displayed asset
before looking up a reference for preview fetching.

## D218 — Verify the serving catalogue at its current path (2026-12-24)

An open SQLite connection can survive a move. Compare the serving file with
the identity captured at open, including when reusing snapshot data and
inside the upload transaction. Reject a different copy even if it has the
same catalogue ID and generation. Retain the existing server alias policy.

## D219 — Use one destination check for new catalogues (2026-12-24)

Check the catalogue name and all associated sidecar, journal and settings
names before creating a missing catalogue. Desktop New and Clone repeat
the check before publication. Existing catalogues keep their normal open
and recovery behaviour.

## D220 — Resolve XMP fields by namespace (2026-12-24)

Use the declared namespace URI and property name at the point of use.
Apply declarations before reading attributes and restore outer bindings
on close. Preserve conventional undeclared prefixes for partial packets.
First ingest still seeds annotations once, so existing ratings stay intact.

## D221 — Merge concurrent desktop connection changes (2026-12-24)

Compare the draft with its previous saved values and the latest settings
under a shared file lock. Retain independent edits, skip unchanged saves
and flag conflicting changes for review. Keep session-only paths transient.
Publish legacy settings migrations exclusively.

## D222 — Keep opening checks specific to the chosen server (2026-12-24)

Compare the resolver address with the previous URL before saving it.
A changed address clears check-on-open even if applying the choices fails.

## D223 — Preserve shared Open With and recent lists (2026-12-24)

Re-read each list under its settings lock before applying a change. Match
applications by their displayed name and path after a reorder. Reject stale
edits or unreadable files. For recent catalogues, move the opened path to the
front and enforce the existing size limit after merging.

## D224 — Preserve signed modification times (2026-12-24)

Import, Update and Refresh store the start of the containing Unix second,
including negative timestamps. An unavailable or unrepresentable time
leaves the asset time and grid thumbnail derivation marker NULL. A missing
marker prevents reuse of an unverified thumbnail.

## D225 — Separate functional and security reviews (2026-12-24)

Keep `reviewer` and `codebase_reviewer` focused on functional behaviour, including
crashes, data loss and recovery. Assign security review only on explicit user
request to the existing `security_reviewer` (D132). For mixed requests, use
separate passes so functional review can proceed independently.

## D226 — Optional private HTTPS for NAS sync (2026-12-24)

Keep D98 manual credentials and trusted-LAN HTTP compatible. An explicit
Compose override selects automatic setup in `serve`, so the scratch image
needs no shell, public CA service or extra process. Issue one certificate
valid for 1,095 days for a single DNS name or IP. Discard the CA key after
signing. Renew or change names by provisioning a fresh directory and
redistributing the client files. Reuse complete identities and stop on
partial or inconsistent state. A new desktop picker selects both client paths
with the existing D99 consent rules. No schema or protocol change.

## D227 — Calibrate three Linux preview comparisons (2026-12-24)

The [Linux screenshots from run 51571037366](https://github.com/calligrumpy/iCatalog-app/actions/runs/51571037366)
matched the reviewed layout and differed by at most 2/255 per RGB channel.
Following D96, use the lowest reported YIQ thresholds with zero failing
pixels for the unavailable preview in dark (3.0) and light (1.5) themes
and for the dark removal dialog (1.0). Keep the baselines and all other
comparisons unchanged.

## D228 — Run hosted checks on demand and for releases (2026-12-24)

Remove branch push triggers from UI and NAS. Retain PR checks and allow
manual runs on the selected branch. Standalone manual runs on `main` can
refresh dependency caches (D158). Keep self-hosted Mac smoke tests manual.

GitHub omits draft creation events from Actions. **Create draft release**
creates a fresh tag and draft, then calls the release workflow directly.
Normal draft uploads wait for the hosted UI checks and Docker/Compose in
addition to the existing package checks. Keep D133's manual build and
explicit recovery paths. A GitHub `release.published` event runs the matrix
for preprod (prerelease) and prod (stable) without uploading to the release.
See [workflow triggers](development.md#github-actions-triggers-d228).

## D229 — Set binary versions during draft creation (2026-12-24)

[Draft run 1](https://github.com/calligrumpy/iCatalog-app/actions/runs/51610606584)
stopped before tagging because both binaries still declared the prior alpha.
Use the requested new tag to set both versions and update their lockfile
entries. Push the version commit and new tag atomically to the selected
branch and tag refs. Keep matching versions on their existing commit.
Pass the resulting commit to the draft, builds and upload check because
the dispatch SHA can precede the version commit. Existing tags, recovery
and publication builds retain strict read-only version validation.

## D230 — Recover Collection drafts absent from the server (2026-12-24)

Use the verified download to identify a missing Collection by UID, even
when the server accepted the edit before another writer removed it. A
missing UID can also mean a new manual Collection failed to upload because
a member disappeared. Describe the absence without assuming a deletion.

Extend D151's backup and explicit server choice to these drafts. Preserve
complete membership or Smart rules for manual recovery. Automatic recreation
could undo a deliberate deletion or drop unavailable members. When both
sides already lack the UID, no draft needs resolution. Keep server revision
checks, tombstones, the HTTP protocol and the catalogue schema unchanged.
See [conflict recovery](sync.md#conflict-policy-and-retries).

## D231 — Convert between manual and Smart Collections (2026-12-24)

Keep the Collection row, name and UID. Converting to Smart replaces manual
membership with explicit rules. Converting to manual replaces the rules
with every match in the local catalogue at conversion time. The current
search, folder and page never restrict the result. An empty result is valid.
Each conversion is one transaction. Converting back cannot recover a prior
list or rule definition.

The desktop shows the effect before dispatch and binds both actions to the
displayed UID and revision. Freezing a match set also checks the catalogue
generation because a change to asset metadata can change the matches without
changing the Collection revision or count.

Use the existing revision-checked Collection upload. Send frozen asset UIDs
even if the server would now evaluate the rules differently. When the two
kinds differ, resolve the entire membership or rule tree together and allow
the name to be chosen separately. Require a fresh review of older choices
that treated kind and membership separately. See [sync](sync.md#conflict-policy-and-retries).

## D232. Require a real thumbnail for HEIC and AVIF stills

The owner superseded D8 item 6. Import an image only when the grid can show
real pixels. If neither the primary nor a linked thumbnail decodes, skip it.
A failed replacement keeps the last good catalogue entry. Update rebuilds
any grid labels from the interim development build.

Use Heifer 1.11.0 with only its HEIC and AVIF features in `icatalog-media`.
This extends the D8 pixel stack for these codecs. The existing JPEG encoder
still produces the grid and stored previews. Keep D17's first-ingest XMP
policy. Detect HEIF from the container and use Heifer to unpack compact
`mini` boxes. Use source dimensions before rotation and apply container transforms
once, falling back to EXIF when the container supplies no orientation.

[Media support](media-support.md#heic-and-avif-stills) describes image choice
and resource limits. The [dependency notices](../ATTRIBUTION.md) ship with
the packages. No migration or protocol change is needed.

## D233. Renew HEIC and AVIF renditions independently

Use generator 4 for decoded `heic` and `avif` assets. Other formats keep
generator 3. Base cache checks on the catalogue format so misleading file
extensions do not affect renewal. Update and Refresh can recover missed
EXIF fields and replace old thumbnails. Generate Previews remains explicit.

Validate local image inputs including alpha masks, grid tiles and HEVC
prediction references. Composite transparent samples over white before
averaging them. For large tiled images, carry a row of sums between decoded
strips to stay within the D232 limits. See [media support](media-support.md#heic-and-avif-stills).

## D234. Use one SVG for the desktop icon and Home

Keep the editable VectorCraft document and its outlined SVG export together in
[`packaging/icons/`](../packaging/icons/). The SVG determines the appearance
on every platform. Home renders it at the display scale beside the iCatalog
heading. Linux installs the SVG directly. Keep the generated ICNS, Dock PNG and
ICO under version control so ordinary builds need no artwork conversion tools.
See [updating the icon](development.md#updating-the-desktop-icon-d234).

## D235. Build desktop icons from the SVG automatically

Supersede D234's checked-in derivatives. Keep the VectorCraft document for
editing and use its outlined SVG export as the only build input for artwork.
Cargo tracks that export. The UI build script and release helper share the
Rust renderers in `icatalog-media`. Release packaging checks the build's copy
of the SVG before using generated macOS and Windows icons. Linux uses the
SVG directly. See [updating the icon](development.md#updating-the-desktop-icon-d234).

## D236. Keep release artwork with the executable and its tag

The SVG is application source even though it lives under `packaging/`.
Preserve the tagged artwork when overlaying updated release tooling. Check
the SVG embedded in the desktop binary before staging icons and record the
binary's SHA-256 so a later replacement cannot reuse those checks.

Write the ten ICNS slots in Rust. Apple's PNG conversion can lose colour
at translucent edges in the small non-Retina slots. Encode those two slots
as premultiplied ARGB and verify the decoded samples in that representation.
Unpack with `iconutil` in a fresh directory and check only the expected files.

## D237. Read saved InDesign page previews

D105 deferred InDesign because the pinned Craft API offered conversion to
IDML without a standalone preview reader. The [upstream interface checked
on 2026-12-27](https://github.com/storytold/craft-libs/blob/43988d84095148f23f906af9cfa87cddb55e3675/crates/indd/src/lib.rs)
still has that boundary. Keep the pin and read the current document XMP
object directly using Adobe's documented layout, Craft XML and the existing
JPEG decoder. The workspace already resolves `base64` 0.22.1.

Craft's [`Preview` type](https://github.com/storytold/indd-utils/blob/7f3060e5bce78d21ea70e0d5eacb96edce15dfbe/src/lib.rs#L169-L196)
holds placed graphics. The underlying library exposes the
[raw XMP packet](https://github.com/storytold/indd-utils/blob/7f3060e5bce78d21ea70e0d5eacb96edce15dfbe/src/container.rs#L134-L143)
through `Container::xmp`. The Craft wrapper does not expose that method.
Reading the packet still leaves page selection and JPEG extraction to the caller.

Use one saved image per document or template through the shared media path.
Skip files without a usable preview and preserve previous catalogue data
on failed updates. Avoid copying potentially many page images into raw
metadata. No document conversion, page renderer or schema change is required.
See [InDesign coverage and limits](media-support.md#indesign-documents-and-templates).

## D238. Check documented extensions against file discovery

Keep the extension lists in `icatalog-media` alongside the lookup functions
used by Import and Update. A unit test compares those lists with the
[media guide](media-support.md) and checks that the importer still rejects
the unsupported examples. Recognition includes files such as EffectCraft
projects that can be identified but have no usable preview. Format-specific
tests cover actual decoding.

## D239 — SigLIP 2 as the primary image search model (2026-12-27)

The owner selected the [tested Immich SigLIP 2 model](siglip2-study.md)
for semantic retrieval. In the optional native descriptions build, search
indexed images by default and retain literal matches and a text-only
control. Keep SmolVLM as D166's default for caption generation. The two
tasks need different outputs.

Offer up to 20 nearest images within the current scope as a prototype.
An absent subject can score higher than a correct match, so avoid a global
confidence cutoff. Keep indexing explicit and resumable from verified
stored previews. Store derived vectors locally under the model cache.
This avoids a catalogue migration, replica writes and sync protocol changes.
Large-library performance, weak-match presentation and distribution of the
native runtime and model remain open.

## D240 — Save image embeddings in SQLite (2026-12-27)

The owner requested that the SigLIP 2 index live in the catalogue. This
supersedes D239's storage choice. Schema v13 stores one checksummed vector
per asset in [image_embedding](schema.md#v13-image-embeddings-d240).
Catalogue backups and sync pulls carry the vectors. This adds 3 KiB of
vector data per indexed asset plus metadata and SQLite overhead.

Keep the migration independent of model installation and cache access.
Explicit indexing on the authoritative catalogue can reuse verified D239
files or generate missing entries from stored previews. Each completed
entry commits independently. Replicas search the saved rows offline using
local text model files. The sync protocol stays at v2.

## D241 — Configurable minimum similarity (2026-12-27)

The owner requested that visual search be able to return fewer than 20
images, including none. This revises D239's ranking policy. Apply a minimum
cosine score to current SigLIP 2 matches within the selected scope before
taking the best 20. Include scores equal to the minimum. Keep independent
text matches and expose the reason an image was included. Search sensitivity
changes require no reindexing, catalogue migration or sync traffic.

Use Balanced (0.075) as a provisional default for this model and processing
version. On the [50-image replay](siglip2-study.md#search-sensitivity),
it retained 108 of 110 intended targets and returned no visual results for
the ten original absent subjects. It lost two correct targets, and further
probes still produced unrelated results. A cosine score measures similarity
and cannot establish the probability that a subject is present.

Offer Broad (0.050), Strict (0.090), Custom (−1 through 1) and a reset to
Balanced. Save the desktop choice on this computer and keep CLI overrides
per invocation. See [usage and diagnostics](development.md#semantic-search).

## D242 — Evaluate adaptive thresholds later (2026-12-27)

**Deferred.** Keep D241's fixed minimum for now. A future experiment should
compare that baseline with a cutoff based on each query's score distribution.
For example, evaluate how far the leading scores sit above the typical
score and whether a gap separates a cluster of matches from the rest.
A relative rule alone can promote the best of many weak results or discard
good matches when a collection contains many similar images.

Use independent labelled queries covering absent subjects, multiple valid
answers, near matches, different languages and small or changing scopes.
Compare missed targets, unrelated results, correct empty searches and
latency against the fixed presets. Check how changing Collection filters
affects the same image. Keep explicit custom minimums predictable and show
the effective cutoff if an adaptive mode is adopted. No adaptive mode is
enabled by this decision.

## D243 — Show search status in the catalogue footer (2026-12-27)

Use the existing status bar (D173) for SigLIP 2 progress, results,
empty matches and text fallback. This keeps the first row of images in
place as the message changes in Grid and List. Keep the search field and
view controls in the toolbar and individual match explanations in Details.
Give ongoing operations and their controls priority in the footer.

## D244 — Show every source of a search match (2026-12-28)

An image may qualify visually and also contain the search text. Show each
matching source once in Details and CLI `--show-scores`, in the order
SigLIP 2, Filename, Path and Generated description. Count Path separately
when the query matches the folder path or spans a path separator. Use the
current generated text only. A visual label, cosine score and minimum
require a place among the qualifying top 20 in scope (D241).

Keep one result per asset in the existing order. Restrict the explanation
to the sources used by the submitted search. Keep the footer for overall
status (D243). No extra catalogue state or reindexing is needed.

## D245 — Show similarity scores on hover in Details (2026-12-28)

Keep the source list compact by showing the cosine score and applied
minimum in a tooltip on the SigLIP 2 bullet. The submitted query keeps
its full accessible label without repeating the text on hover. Leave the
CLI score columns and the catalogue footer unchanged.

## D246 — Reuse the desktop watcher for descriptions (2026-12-28)

`task ui:descriptions` now calls `ui:watch` (D208) with its existing
release command and the `descriptions` feature. Both tasks share file
filters and forward desktop arguments on each restart. Saving a watched
file discards unsaved edits.
