# AGENTS.md: iCatalog

iCatalog is an open-source, native, Rust-only rebuild of the discontinued iView Media Pro media catalogue/organiser (the lineage that became Microsoft Expression Media and Phase One Media Pro). Our own catalogue format is **SQLite**; the legacy `.ivc` / `.mpcatalog` format is **import-only**. **Rust only: no JavaScript or TypeScript. No Tauri, Electron or webview shells, ever:** the GUI will be native egui/eframe (also compiled to wasm for the browser, see below), and the primary interface is the `icatalog` CLI. Never add Tauri (or any webview/JS UI framework) as a dependency, build step or packaging target. The product name is always written **iCatalog** in user-facing prose; machine names stay lowercase: crates (`ivc`, `icatalog-*`), the binary (`icatalog`), file names, ids. **Clean-room:** we study behaviour and the on-disk format only; never copy iView/Expression/Phase One code or assets. Read this file first, then the docs.

**Architecture origin:** these guides were adapted from PhotoCraft's AGENTS.md (`https://raw.githubusercontent.com/storytold/photocraft/main/AGENTS.md`, repo `github.com/storytold/photocraft`). PhotoCraft also references a shared `../craftrules` standards repo, which is **not present on this machine**. Decision history: `docs/decisions.md`.

Use `icatalog_catalog::APP_NAME` for the user-facing product name in Rust code (window/menu titles and messages). Documentation and Cargo package descriptions spell it **iCatalog**; machine names remain lowercase.

**Conventions:** this repo has two parts: the app (this guide; `docs/`, future `crates/`) and the clean-room format study in `ivc-file-research/` (guide: `ivc-file-research/AGENTS.md`; spec, 16 sample oracles and the `ivc` parser crate). This is the single root guide and stands alone. All paths are repo-root-relative (e.g. `crates/`). Format knowledge lives in the nested guide `ivc-file-research/AGENTS.md`. The repo is under git with a root `.gitignore` (covers `target/`, `log/`, `*.sqlite`, `*.icatalog`, plus `ivc-file-research/samples/.gitignore`). New catalogues prefer `.icatalog`; existing `.sqlite` files remain supported, and opening verifies catalogue contents before migration (D89).

Web/wasm build: **a goal, like PhotoCraft** (trunk + wasm-bindgen, Rust only). The browser build uses the same command engine and model as desktop: every client keeps a local SQLite copy and syncs over the same HTTP(S) API (section 5). The browser storage strategy (e.g. OPFS) is an open design item (see `docs/architecture.md`). Nothing wasm-related is built yet.

## 1. Orientation (5 minutes)

| Read | Status | Why |
|---|---|---|
| `docs/decisions.md` | EXISTS | ADR-lite log of owner decisions (hosting, sync transport, web, naming, layout, format) |
| `ivc-file-research/docs/ivc-format.md` | EXISTS (ivc-file-research) | Byte-level spec of the legacy catalogue format, needed for import; see `ivc-file-research/AGENTS.md` |
| `docs/architecture.md` | EXISTS | Crate map, layers, engine/UI seam |
| `docs/development.md` | EXISTS | Build, test, run, drive the CLI, debug tricks |
| `docs/sync.md` | EXISTS | Full protocol and conflict policy (summary in section 5 below) |
| `docs/sync-user-guide.md` | EXISTS | User setup, everyday sync, offline work, conflict recovery and previews |
| `docs/schema.md` | EXISTS | SQLite catalogue schema and migrations |
| `docs/roadmap.md` | EXISTS | Milestones and **current focus** |

The repo root holds `docs/` (the orientation docs above) and `ivc-file-research/` today, plus the app crates under `crates/` (`icatalog-catalog`, `icatalog-media`, `icatalog-engine`, `icatalog-sync`, `icatalog-cli`, `icatalog-ui`: EXISTS; the rest below is PLANNED). Nothing listed as PLANNED may be cited as fact until created. (The legacy `samples/` corpus is CC0 and committed; `ivc-file-research/samples/fetch.sh` can optionally re-fetch/verify it.)

## 2. Workspace map

ONE Cargo workspace rooted at the repo root (`Cargo.toml` there: `[workspace]`, resolver 2, `members = ["ivc-file-research/crates/ivc", "crates/*"]`). `task ci` runs the gate for both parts.

App crates under `crates/` (EXISTS or PLANNED per each line):

```text
crates/
  icatalog-catalog           EXISTS. L1 SQLite schema + model (rusqlite, "bundled" feature: the chosen dependency)
  icatalog-media             EXISTS. L1 media decode, thumbnails, metadata extraction (only crate allowed media deps)
  icatalog-engine            EXISTS. L2 session + command registry (every action is a command)
  icatalog-sync              EXISTS. L3 server-authoritative sync: revision-checked annotation/Collection uploads, catalogue/preview pulls and D99 check/recovery commands (D20/D44/D99; tiny_http, ureq)
  icatalog-cli               EXISTS. L4 binary `icatalog` (init/open/import/list/find/update/edit/collection/previews/preview/clone/sync/serve/status)
  icatalog-ui                EXISTS. L4 thin native egui desktop shell (browse + thumbnail + metadata + rating/category/keyword edit; init/import/update/edit/collection actions plus Connect/Clone/Sync dialogs, D46); wasm PLANNED
  testkit                    test helpers
xtask/                       cargo xtask layers | ci   (PLANNED, at repo root)
packaging/          EXISTS: desktop release scripts/launcher (D34), static x86-64/ARM64 Linux musl CLI tooling (D58), Docker image + Compose example (D60)
```

`ivc` (L0, EXISTS) lives in `ivc-file-research/crates/ivc` by design: standalone with no workspace deps; the app consumes it via a path dependency.

Desktop startup (D135): without a catalogue argument, the native app shows a home screen with New, Open and recently opened catalogues. The recent list is local desktop state; explicit paths and Finder documents still open directly. No catalogue is created just by launching the app.
File → Close (D136) returns from an open catalogue to Home in the same window, guarded during pending work and drafts; it does not quit the desktop app or write catalogue data.

**Layering rule:** a crate may depend only on lower layers; `ivc` depends on nothing in the workspace. Nothing below `icatalog-ui` may use egui, eframe, winit or rfd. Until `cargo xtask layers` exists (PLANNED), the rule is enforced by a documented rule plus a layer test (EXISTS at `crates/icatalog-cli/tests/layers.rs`: parses each `Cargo.toml` and fails on an upward or forbidden dependency). New crates must be registered there. Only `icatalog-media` may hold media/metadata dependencies (image, EXIF, XMP, RAW, video); see D8 in `docs/decisions.md` and `ATTRIBUTION.md` for licences. The patched `tiny_http` source under `vendor/` is an excluded third-party dependency (D98); its licences and patch notes are retained.

## 3. Golden rules

### Never crash (outranks feature work)

People trust iCatalog with catalogues of their life's photos, and a crash can lose them. A malformed catalogue, a hostile `.ivc`, a bad command param, a corrupt settings file, an interrupted sync or a full disk must produce an error the user can act on, never a panic. Fix a crash before building on top of it.

- **Non-test code never panics.** No `unwrap()`, `expect()`, `panic!`, `unreachable!`, `todo!` or `unimplemented!`. Return the crate's error type and propagate with `?`; use `ok_or(..)?`, `let .. else { return Err(..) }`, `if let`, or `unwrap_or*` where a fallback is truly correct. Unfinished features return an "unsupported" error. The only exception is a provably infallible literal: `#[allow(clippy::expect_used)]` plus `.expect("why it can't fail")`.
- **No `unsafe` at all.** The workspace sets `unsafe_code = "forbid"`. There is no exception crate.
- **Input-derived numbers are hostile.** Use `get()` rather than `[i]`/`[a..b]` for indices from files, params or arithmetic on them; use `checked_*`/`saturating_*` for lengths, offsets and counts; guard division by zero and NaN/inf casts; cap allocations sized by input.
- **Paths, labels and text from foreign machines are hostile strings.** Never assume UTF-8 (legacy catalogues are likely Mac Roman; the check is an open RE item), never assume a path exists or that a file type matches its extension or 4cc, and never trust a catalogued path to stay inside a directory.
- **CLI OS arguments (D61).** Read with `args_os`; pass catalogue paths byte-exactly and report a normal open error if the filesystem rejects one. Reject non-UTF-8 command names and text/option values before the string-keyed command engine. Do not use lossy path conversion to choose a different file. The desktop entry point also reads its path with `args_os`; Desktop Import rejects non-UTF-8 selected directories before dispatch (D68).
- **Bound recursion** with depth limits or seen-sets (folder trees and chunk lists can be deep or cyclic).
- **Don't cascade.** Handle lock poisoning (`lock().unwrap_or_else(PoisonError::into_inner)`) and treat thread joins as `Result`s.
- **Last-resort guard.** The shell (the `icatalog` CLI `main` and the GUI shell) catches an escaped panic around command dispatch and import, reports it as an error and leaves the catalogue untouched. It's a safety net, not a licence to panic. Keep `panic = "unwind"`. Engine dispatch now enforces a per-command SQLite transaction (D23): errors, panics and failed commits roll back that command. Outer shell guards must not claim earlier completed commands were undone. Sync retains its separate backup/verify/swap policy.
- **Prove it.** Every crash fix comes with a small synthetic regression test that panicked before the fix.
- **Enforced by Clippy (D155).** Every crate, including `ivc`, opts into the shared lints with `[lints] workspace = true`. The root `clippy.toml` permits `unwrap()`, `expect()` and `panic!` in tests. The production rule also applies to compile-time constants and executable examples.

### Other rules

1. **Everything is a command.** New user-visible behaviour = a command with id, label, params doc, `enabled` and `run`, plus tests. Engine commands live in `icatalog-engine` (EXISTS); the sync commands `clone`/`sync`/`serve` live in `icatalog-sync` (L3, D18) because the engine (L2) may not depend on it; D99 adds implemented `sync-check`/`sync-resolve` commands. The CLI and the GUI both dispatch commands by id; the CLI subcommands are thin wrappers, and the L4 shells merge the engine and sync registries. Only pure view/window state belongs to the shell.
2. **Clean-room.** Implement from observation and `ivc-file-research/docs/ivc-format.md`. Third-party assets or copied dependency source need a permissive licence and a row in `ATTRIBUTION.md` (EXISTS).
3. **Tests are the gate.** Every change comes with tests. Add synthetic and round-trip tests for the catalogue and sync. Demo/test images must be public-domain and **never personal photos**; never put personal details in URLs or User-Agents.
4. **The UI is thin and data-driven.** `icatalog-ui` holds no logic; all actions go through engine commands.
5. **Never panic on input** (see *Never crash*). Commands return `Err` for any input. A fuzz-style test feeding adversarial params to every command (and truncated/mutated bytes to import/update) EXISTS (`crates/icatalog-engine/tests/adversarial.rs`) and must stay green; `crates/icatalog-sync/tests/sync.rs` does the same for the `sync`/`serve` params (invalid ports only, so `serve` never blocks).
6. **Never break wasm.** Crates from L0 up (except the CLI/server-only parts of `icatalog-sync` and `icatalog-cli`) must stay compilable for `wasm32-unknown-unknown` once that target is installed. Status: the target is NOT installed in this environment today (`rustup target list --installed` shows only `aarch64-apple-darwin`), so `cargo check -p ivc --target wasm32-unknown-unknown` has not been run and no wasm status is claimed.
7. **Sync safety.** A failed or interrupted sync must never destroy the only copy of a catalogue. SQLite writes are transactional; a rejected local state is kept as a timestamped backup before anything is replaced; downloads land in a temp file and are swapped in atomically after an integrity check; no silent data loss, no silent last-writer-wins.
8. **Docs track code.** When reality changes, update the matching doc in the same change (see §7); a stale "PLANNED"/"EXISTS" claim is a bug, not a note.

### Actions that span two states

When changing a command that uses an earlier selection, preview, replica baseline or settings read, identify what another client can change before execution. Carry the identity of the selected entity or reviewed operation through every affected caller. Revalidate it where the command acts, under the transaction or lock that protects the effect. A row number, path, content hash or revision can recur after deletion and recreation.

For fixes, add a regression that exercises the intervening change through the affected entry point. Assert what happened to the replacement entity, files and local draft as applicable. Use the [state-change test cases](docs/development.md#testing-changes-across-operations) to select cases relevant to the change.

## 4. CLI and NAS deployment

Requirements: start and update a catalogue from a CLI, and install that CLI on a NAS (bare metal or Docker). The CLI and the `serve` service EXIST (D18); native static musl build/archive tasks and CI jobs EXIST (D58; native x86-64/ARM64 hosted checks and v0.2.0 release publication passed). Docker/Compose packaging EXISTS (D60); images are built locally, with no registry publication.

`icatalog` subcommands (`icatalog init|open|check-updates|import|list|find|update|refresh|source|folder|edit|collection|previews|preview|clone|sync|sync-check|sync-resolve|serve|status`; `update` (D14), `edit` (D16) and `sync`/`serve` (D18) EXIST; D99 check/recovery and D142 release-check commands EXIST) (each maps to a command):

| Subcommand | Purpose |
|---|---|
| `init` / `new <catalogue>` | Create an empty SQLite catalogue |
| `open <catalogue>` | Open/validate an existing catalogue and print a summary (and later launch the GUI on it); only `init` creates a missing CLI catalogue |
| `check-updates` | D142: explicitly compare published GitHub releases with the installed version without a catalogue; report a releases link, with no automatic check or install |
| `import <catalogue> <path>` | EXISTS for raster directories (D13); legacy `.ivc` not built. Import a photo/media directory (creating a source and mirroring its directory tree into folders, grouped under a device in the UI; `--kind local\|optical\|removable\|network`), or a legacy `.ivc`/`.mpcatalog` (via crate `ivc`) |
| `list` / `find <query>` | Browse and search items (name, path, keyword, rating, category, date); name/path substring searches handle Unicode case variants (D83); `find --rating 0` includes all assets and `--label 0` includes assets without annotations |
| `update <catalogue> [--path <dir>]` | EXISTS (D14): rescan folders for added/changed/missing files |
| `source <catalogue> <action>` | EXISTS (D143): list/show imported roots, rename, relink with verified originals, or forget and keep/remove catalogue entries. Relink and Forget require preview confirmation. Desktop Folders → Manage Sources… uses the same commands. |
| `folder <catalogue> <action>` | EXISTS (D146): list, create, rename and move within one imported source, plus pending, recover and cancel for interrupted file operations. Recover and Cancel require the operation ID shown by pending (D148). `--read-only-media` and desktop Protect originals block writes to originals while allowing catalogue edits. |
| `refresh <catalogue> --id <asset>` | EXISTS (D144): check one original and refresh its metadata and thumbnail if needed. Grid/List asset menus offer the same action. |
| `edit <catalogue> --id <id> \| --assets <ids> [--rating 0-5] [--label 0-10] [--keyword <names>] [--keyword-exact <name>] [--remove-keyword <names>] [--remove-keyword-exact <name>] [--clear-keywords true]` | EXISTS (D16/D139): set one or several assets' user annotations atomically; exact options preserve commas in one keyword; unchanged rating/label values do not write (D82) |
| `collection <catalogue> <action>` | EXISTS (D25/D35/D36/D37/D38/D125): manual and Smart Collections; `list`, `create --name <name>`, `create-smart --name <name> <rules>`, `preview-smart <rules>` (read-only count/summary, D37), `rename --id <collection> --name <name>`, `delete --id <collection>`, `rules --id <collection>`, `set-rules --id <collection> [--name <name>] <rules>`, `show --id <collection>`, `add/remove --id <collection> --asset <asset>` (manual only); `list`/`find --collection <id>` browse members |
| `previews <catalogue> status\|generate\|remove\|external\|embed` | EXISTS (D20/D44/D167/D168): generate or remove previews for all assets or a selection, or convert embedded/external storage |
| `preview <catalogue> --id <asset>` | EXISTS (D101): verify and decode a stored preview; CLI prints its details, desktop displays pixels |
| `clone <catalogue> --url <server>` | EXISTS (D45): download and validate a new local replica, ready for edits; refuses existing destinations |
| `sync` | EXISTS (D20/D44): push user-edit deltas and pull the NAS catalogue; `--preview <sha>` fetches one referenced preview |
| `sync-check` | EXISTS (D99): inspect server reachability/generation, pending edits and durable conflicts |
| `sync-resolve` | EXISTS (D99): list reports recovery phase and pages conflicts; `recover` explicitly resumes verified `snapshot_ready`; show/choose/apply require the durable session ID |
| `serve` | EXISTS (D18): run the NAS-side HTTP sync service |
| `status` / `info` | Catalogue stats, generation, sync state, missing files |

Deployment on a NAS:

- **Bare metal:** `task nas:build -- <triple>` builds a static CLI for `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl` on native Linux of the same architecture, using musl-gcc and bundled SQLite. `task release:package -- <triple>` creates a CLI-only tar archive; `task nas:test -- <triple>` runs native release catalogue migration, media, engine, CLI and sync/TLS tests and checks the extracted ELF/version/catalogue creation/reopen. No dynamic interpreter/shared libraries are allowed. `nas.yml` provides native PR/main/manual jobs, reused by the release workflow. Copy the binary and run `icatalog serve`; a supplied systemd unit and HTTPS drop-in support explicit service installation (D100; `docs/nas-service.md`).
- **Docker (D60):** `task docker:build -- <musl-triple> [image]` packages an existing verified static CLI into a scratch image, using a minimal generated context. `task docker:test -- [image]` verifies generated-media import, external previews, clone/edit/manual and grouped Smart Collection sync, permissions, stop signals and persistence across container replacement. `packaging/docker/compose.yml` uses a configurable non-root UID/GID, init process, persistent catalogue-directory bind mount, read-only media/rootfs and loopback publication by default. Host directories and the served catalogue must already exist; `serve` opens without SQLite's create flag. Native x86-64/ARM64 CI adds actual Compose lifecycle checks. No registry publication or automatic service installer; a systemd unit and setup guide are supplied (D100). Setup: `docs/nas-docker.md`.
- Desktop release automation EXISTS (D34/D133/D137): Windows x64/ARM64 ZIPs and per-user MSIs, macOS ARM64 app archive (no Intel/universal build), and Linux x86-64 Debian/Fedora/Arch packages. Manual dispatch without `release_tag` keeps artifacts only; supplying a draft release tag builds that commit's app code with the dispatched workflow revision's `packaging/` and `Taskfile.yml`, then uploads after checks pass. After verifying assets, publish the existing draft with `task release:publish -- <tag>` (D160). Explicit recovery permits published-release uploads and replacement. The Windows MSI lifecycle and isolated-installer checks passed in the v0.4.0-alpha.2 release run 47435106322; all ten packages and SHA256SUMS were published after digest verification. Hosted jobs verify and install the pinned Task binary for their runner architecture (D158). Hosted v0.1.0 recovery passed all four desktop platform builds, all three Linux installation checks and final upload; the original six assets and checksums are published. Arch constraints are guarded by a generated-metadata regression check. D58 adds two NAS CLI archives and makes publication wait for both native musl jobs (eight assets in v0.2.0); native x86-64/ARM64 hosted archive checks passed (run 43113311921), and both NAS archives were published in [v0.2.0](https://github.com/atwright147/iCatalog/releases/tag/v0.2.0). New release runs target ten packages with D137. D60 native Docker/Compose checks passed on both architectures (run 43113311871); PR and main NAS jobs reuse their static CLI for the container checks (D158). The standalone container workflow supports manual dispatch.

TLS-enabled validation (D98) passed on both native x86-64 and ARM64 at `f59b12b` on 2026-11-13. [NAS run 43439617184](https://github.com/atwright147/iCatalog/actions/runs/43439617184) passed static builds, CLI/packaging checks, all 10 authentication/HTTPS and 27 sync integration tests per target, extracted-archive checks and artifact uploads. [Container run 43439617255](https://github.com/atwright147/iCatalog/actions/runs/43439617255) passed Docker/Compose lifecycle checks with the same build (HTTP fixtures). NAS release assets are published in [v0.2.0](https://github.com/atwright147/iCatalog/releases/tag/v0.2.0); container registry publication remains unbuilt.

D99 also passed hosted NAS static CLI and Docker/Compose checks on both architectures at `a117808` on 2026-11-14 ([NAS run 43640244806](https://github.com/atwright147/iCatalog/actions/runs/43640244806), [container run 43640244692](https://github.com/atwright147/iCatalog/actions/runs/43640244692)). The release workflow now runs the isolated `task nas:service:test -- <built-cli>` lifecycle check on disposable Linux runners for D100.

## 5. Local copies + sync

Each computer keeps a local SQLite copy; `icatalog serve` owns the canonical NAS catalogue. HTTP protocol v2 (D20/D44) pushes only rating/label/keyword and Collection edits keyed by stable UIDs, never media, thumbnails or previews. Catalogue and SHA-256-addressed previews are pull-only. Plain HTTP exists; Desktop Connect/Clone and explicit Sync dialogs exist (D46); HTTPS and optional shared-token authentication exist (D98). D99 check-on-open, read-only gating, durable recovery and field-level conflict resolution exist and passed the final workspace, visual, native macOS smoke and independent review gates; automatic background sync is not built.

- Generation advances transactionally on catalogue-data writes, including server imports/updates and direct CRUD. Per-asset annotation revisions and per-Collection revisions prevent silent last-writer-wins; independent entities sync independently. Conflicting drafts survive in a timestamped backup and conflict keys are reported.
- Import and Update assign fresh asset UIDs to new rows and use content hashes for deduplication (D147). Updating or relinking an existing row preserves its UID. A replica's pending edit for a removed asset stays in the local catalogue when the same original is later reimported.
- `clone <new-local-file> --url <server>` creates a replica directly from a live server with its baseline established (D45). No init/manual copy/extra first sync is needed. Existing destinations, SQLite sidecars, sync recovery companions and their SQLite sidecars, and the bare `:memory:` path are refused before transfer (D69); verified staged downloads are published without overwriting a racing destination. Parent directories must exist.
- A replica baseline is stored inside SQLite. For manually copied catalogues, first v2 sync downloads server state and backs up unknown local edits without uploading them; this also applies to D18/D19 copies whose old fingerprint sidecars cannot supply per-item history. Subsequent sync pushes pending edits before pulling. D162 reuses verified catalogue blocks on established replicas with automatic full fallback. Idle sync is a no-op; offline catalogue sync is deferred.
- Collection deltas include creation, names, Smart rules, manual membership and revision-checked deletion using stable UIDs (D125). Deletion conflicts preserve drafts and require an explicit local/server choice; manual-to-Smart conversion remains unsupported. Established replicas reject media-derived writes; desktop Import/Update disable while annotation/Collection edits remain available. Rating/label edits preserve existing server-owned captions and credits on replicas; clients cannot change that text.
- Downloaded files undergo integrity, foreign-key, ID, generation and user-state checks, then receive a new baseline. The local SQLite writer is reserved during sync. Sync refuses catalogue symlinks and multi-link files on Unix and Windows before transfer, since replacement would detach the replica from another path (D74/D81). A flushed, exclusively created backup precedes atomic replacement; failed transfers/backups leave local work intact. The server prepares consistent SQLite snapshots and uses up to four workers for POST bodies and two separate workers for incremental replies, returning retryable HTTP 503 when either limit is reached (D88/D162). Whole-snapshot uploads are retired (405).
- `previews status|generate|remove|external|embed` exists. Explicit generation uses original media on the server/standalone machine, creating oriented JPEGs (quality 80, long edge at most 1920, no upscaling). Imported TIFFs render as raster images; RAW files prefer embedded JPEG previews, with a basic conversion fallback (D105; `docs/media-support.md`). Storage is per-catalogue: embedded by default for a portable single file, external in `previews/<sha>.jpg` for NAS use. Grid thumbnails always stay embedded. Conversion verifies every blob before committing. `sync --preview <sha>` lazily fetches verified bytes using GET only; desktop stored-preview viewing exists (D101): double-click or View preview opens a bounded background-loaded Fit/100% viewer. An editable replica can fetch a missing external preview explicitly in the viewer (D102), or use CLI `sync --preview`; no original media is read.
- Desktop Server → Connect to Server… clones into a new local file; Server → Sync… runs explicit sync on a worker and refreshes only an existing, initialised catalogue after transfer (D75). The URL and opt-in check-on-open setting are remembered in versioned `<catalogue>.sync.toml`; CLI commands still require `--url`. First sync of an untracked copy requires acknowledging backup-first replacement. Offline/conflict/backup results stay visible; automatic background sync remains unbuilt (D46/D99).
- D99 sync-check/resolver behavior is implemented: checks inspect server/local state without replacing the main catalogue; `sync-resolve list` reports `recovery_pending`/phase and returns a durable session ID plus bounded conflict pagination (default 50, maximum 200), while `show`/`choose`/`apply` require that session ID. `sync-resolve recover` explicitly verifies/resumes a `snapshot_ready` staged replacement; opening/listing does not retry transfers. `retry`/`applied` require an explicit ordinary sync, while `applying` resumes through `apply`. Conflict output includes bounded readable names, changed local/server field values and shared fields; the desktop has matching paging/details and phase-specific actions. The recovery workflow stores drafts, choices and interrupted-replacement details in `<catalogue>.sync-state.sqlite`, with the required-sync marker cleared only after a successful conflict-free sync. Catalogue-ID-bound versioned `<catalogue>.sync.toml` stores URL and check-on-open; token/CA file paths are optional when `remember_security_files` is enabled, but token contents are never saved. The durable latch is in the companion journal; the browsing choice is transient, not a preference. Legacy `.sync-url` migrates with checking and security-path remembering disabled. No catalogue migration or protocol change. D151 lets users review offline annotation drafts for server-deleted assets and explicitly accept deletion. The backup retains those drafts. Conflicts for Collections deleted on the server remain open.
- `serve --tls-cert <chain.pem> --tls-key <key.pem>` enables HTTPS; `--token-file` protects every endpoint. Clone/sync accept `--token-file` and optional `--ca-file`; remote credentials require HTTPS, with literal-loopback HTTP allowed for local reverse proxies. Desktop Security settings select files per dialog and may optionally remember their paths, never token contents. Certificate and authentication failures preserve local work and report errors. No account management, automatic certificate renewal or background sync (D98/D99).
- Standalone catalogues simply never run sync. SQLite stays in DELETE journal mode, without WAL sidecars. Protocol details, bounds and recovery behavior are in `docs/sync.md`.

## 6. Current focus / picking work

Priorities: format knowledge first (tracked in `ivc-file-research/AGENTS.md`), then the data model, then the interfaces. App-side order:

1. SQLite schema (`icatalog-catalog`, `docs/schema.md`).
2. Engine + `icatalog` CLI.
3. Sync service and client.
4. egui browser (desktop shell EXISTS in `icatalog-ui`, D15; wasm later).

[Local image analysis](docs/roadmap.md#local-image-descriptions-and-people-d161-proposed)
is proposed in D161. Searchable local descriptions come first, followed by a
People workflow with confirmed matches. Hosted captioning is an optional follow-on.

Craft media and shared GUI adoption EXISTS (D105), pinned to craft-libs `249a41bd9306a1b34330ac94e596a1a8b881378a`: extraction-first RAW previews with basic sensor conversion fallback; PSD/PSB saved thumbnails/merged RGB or grayscale composites; KRA/ORA/Affinity saved images; EPS/Illustrator saved previews; first-page PDF/PDF-compatible Illustrator rendering; PhotoCraft/VectorCraft saved renditions. Exact coverage and limits: `docs/media-support.md`. Import/Update/Generate share `icatalog-media::prepare_media`; generator 3 refreshes old thumbnails and version/hash metadata invalidates stored-preview caches without a schema/protocol change. GUI uses craft-ui docking/workspace, widget palettes, toolbar fitting, icon buttons/section layout (D112) and craft-dialogs queued native pickers with coordinated egui 0.37/root patches. No RAW editor or recipes. D106 adds saved `.clip` canvas PNG extraction via craft-sqlite, validated with one supplied v1 file; single canvas/observed schema only, no layer rendering or animation selection (docs/clip-format.md). D108 adds `.reb` saved canvas PNG extraction through craft-zip/craft-xml, validated with one supplied Rebelle 8.3.4/format-8 file; units 1 and zero/absent safe boundary only, no layer rendering (docs/reb-format.md). D110 adds saved full-canvas `.ptg` PNG extraction, validated with one supplied ArtRage Vitae file; observed header/producer only, no layer rendering or thumbnail fallback (docs/ptg-format.md). D111 adds saved `.procreate`/`.procraft` QuickLook PNG extraction via craft-zip/craft-plist at the same pin, validated against one private real Procreate file and two owner-authorized ProCraft 0.8.0 saves; observed document versions 1/2 and orientations 1/4 only, no layer rendering (docs/procreate-format.md). Private Procreate artwork must never be committed. InDesign remains PLANNED (D103); missing-renderer variants are skipped. D121 qualified the new graph with native NAS x86-64/ARM64 builds and synthetic media suites; wasm and representative media-library benchmarks remain open.

Manual Collections EXIST (D25): create/browse/add/remove through the engine, CLI and desktop sidebar on the v1 tables (desktop creation uses a modal, D26); membership does not move assets between folders. Both manual and Smart Collections can be deleted through the CLI or a desktop confirmation; replica deletions sync with revision checks (D125) and preserve assets. Grid/list assets can be dragged onto a collection or edited through a right-click collection menu (D27). Shift-click ranges and Ctrl/⌘-click toggles select multiple collections for a combined asset view (D28). Smart Collections EXIST (D35): the same New Collection modal offers a Smart Collection option with grouped All (AND)/Any (OR) rules over format, local capture-date range, camera/lens, minimum/maximum rating, category, keyword and filename/path text. They display a monochrome sparkle icon (manual Collections use a briefcase) and live counts (D116; the Smart type remains in accessible names/tooltips), support mixed collection selection/search, and expose Edit Rules… on right-click. Membership is computed, so drops and manual membership checkboxes apply only to manual collections. Schema v9 stores bounded typed rule trees (D117), retaining inclusive maximum rating (D57); existing rules migrate to equivalent All groups automatically.

Smart Collection Format lists EXIST (D109): commas, semicolons or spaces separate alternatives; leading dots and JPG/JPE/TIF aliases are accepted. Any listed format may match, while the enclosing All/Any group determines how it combines with other rules (D117). Preview, membership and counts share the catalogue matcher. Format alternatives retain their matching semantics within the D117 node storage and grouped sync representation; update server and clients together.

Smart Collection previews (D37) show a live catalogue-wide match count and plain-language grouped AND/OR summary in Create/Edit Rules before saving. The read-only `collection preview-smart <rules>` action uses the same validation and SQL predicate as saved membership; it creates no collection. Desktop previews debounce edits for 200 ms on a separate worker, clear stale results immediately, and ignore older in-flight responses. Invalid rules and query failures show an error instead of a zero count. Long summaries scroll within the dialog. Preview remains read-only; D117 supplies the grouped schema and sync representation.

Every manual and Smart Collection supports `collection rename --id <id> --name <name>` and sidebar right-click Rename… (D36). The modal selects the current name, saves with Rename/Enter and preserves inputs on failure; pending writes disable controls/cancellation. Renaming preserves collection ids, membership, rules, selection and counts. No schema migration.

Smart Collection editing (D38) supports changing Name and rules in the same Save/Enter transaction (`set-rules` accepts optional `--name`; omission preserves the name). Double-clicking a Smart Collection selects it and opens the same dialog as Edit Rules…. Normal Collections open Rename on double-click (D41); busy commands/modals block opening another editor. Invalid names or failed writes preserve both inputs and roll back both changes.

macOS double-click timing follows the system preference (D39), with a 500 ms fallback when AppKit cannot supply it. Headless interaction checks include slower clicks and native-style batched input. Other platforms retain their current egui input settings.

Double-clicking a normal Collection opens Rename with its name focused and selected (D41); Smart Collections open Edit Rules. Both keep the current selection stable (D40/D41). A plain click on an already solely selected Collection waits for the double-click interval before deselecting; another click/action cancels that pending toggle. New selections and modifiers remain immediate. Opening either dialog is blocked during a pending command or another modal.

Asset selections support ranges, toggles and rectangle selection with wheel scrolling. Shift+F10, the Menu key or the AccessKit context-menu action opens the focused or requested asset’s menu in Grid and List (D154). Its Collections submenu uses cached tri-state membership checkboxes (D29), and each sidebar collection shows a member count with space reserved beside its truncated name (D30).

Touchscreen swipes over Grid tiles and List rows scroll their browser area (D130/D131). Native batched input primes touch targets before the pointer press; swipes through gaps do not start rectangle selection. A stationary touch tap selects an asset. Mouse asset dragging remains available, including immediately after touch release. Headless regressions cover these transitions; physical touchscreen qualification remains open.

Collections fill their own independently resizable dock panel below New Collection (D112, superseding D49). The standalone asset-total footer and separator are removed; long lists scroll and each Collection retains its own member count.

Folders navigation fills the available sidebar width (D42): All and Unassigned span the content area; device headers and folder names extend to its right edge while retaining disclosure arrows and tree indentation. Long names truncate with full-name hover text. D114 uses unboxed Craft icon-button chevrons and original monochrome folder/device/library icons; branches and leaves share a disclosure column, with 14-point nesting. Arrows retain separate pointer/keyboard targets and expose expanded state to accessibility.

Long device/folder trees scroll inside the Folders dock panel below fixed All and Unassigned controls (D112, superseding D62’s shared-sidebar 45% cap). Collections has a separate scrollable dock panel.

Selecting a folder includes assets in that folder and all descendants in grid/list (D43), even when the branch is collapsed. Search narrows the entire selected subtree. The shared `AssetQuery::folder_recursive` option follows catalogue parent links with cycle-safe SQL before paging; exact-folder queries remain available by default. No schema or CLI change.

Thumbnails use the asset's EXIF orientation, including mirrored values (D31). Import/update store oriented pixels; desktop display applies stored metadata to older, unapplied thumbnails without modifying the catalogue or requiring the original media.

List view uses thumbnail rows with filename/rating/dates/filesize, document/camera/lens/focal length, and dimensions/colour/profile columns (D32). It uses the browser pane width and horizontal scrolling in narrow windows. Details is initially visible in both Grid and List, with one shared visibility setting (D112). Import/update capture supported source colour/ICC descriptions; Update backfills older catalogue entries. Missing metadata stays explicit.

Desktop typography follows PhotoCraft's Pro desktop UI (D119): normal-width Inter regular body/buttons/captions and List metadata at 12 pt, small text 10.5 pt, Inter semibold headings 15 pt and JetBrains Mono monospace 12 pt. This supersedes D118's stretched Archivo display headings; no special width or tracking applies. OFL notices ship in release packages. Strong contrast, hinting, disabled fractional glyph variants and native DPI are retained. Headless layout checks cover both themes at 1×/1.5×/2×; visual baselines also cover light and Retina List views.

Details inspector and app dialogs use local, roomier text spacing (D47), leaving sidebar and grid/List browsing density unchanged. The inspector has inset content, larger section gaps, wrapping annotation controls and vertical scrolling for short windows. Collection/Smart rules/Connect/Sync dialogs have wider margins and field/button gaps; D117 Smart rule/group rows scroll while Name, preview and actions remain reachable at 800×600. Rename/Edit Rules place Name beside its field; creation keeps its stacked Name layout. Native OS pickers keep system spacing.

Edit Rules groups its scrollable rule/group editor in a reusable, accessible fieldset with the legend Rules (D48). Name, live match preview and actions stay outside. The editor preserves Name/input alignment and fits at 800×600; creation and Rename keep their existing layouts.

App dialogs have a shared top-right X close button (D50), exposed as Close dialog for accessibility. It follows Cancel/Close behavior and discards unsaved inputs; it is disabled during pending collection saves or clone/sync, matching existing cancellation guards. Native OS pickers keep their own controls.

The Details inspector path uses the shared UI-only `middle_ellipsis::label` component (D51). It stays on one line, measures the available width and replaces the middle with … while retaining both ends. Short values stay complete; hover and accessibility retain the full path. Unicode paths are shortened at character boundaries.

Details and List share human-readable file sizes through `formatting::file_size` (D52): bytes below 1024, then one decimal place with KiB/MiB/GiB and larger binary units. Unknown or invalid sizes show —; a known empty file shows 0 B.

Details exposure times use shared `formatting::exposure_time` (D55): trim to at most two decimal places (0.1666…s → 0.16s), retaining two significant digits below 0.01s so short exposures never become 0s. Redundant trailing zeros are removed; invalid/nonpositive values show —. Stored metadata keeps its original precision.

Ratings use shared `rating::display`/`rating::editor` components (D56), always rendering five filled/empty stars. List remains display-only; Details and the Minimum/Maximum Rating fields in Smart Collection creation/Edit Rules use five accessible star buttons. Click 1–5 to set, click the current star again or press Delete/Backspace to clear, and use focused-star 0–5/arrows/Home/End for keyboard entry. Clearing Details saves rating 0; clearing a Smart rating leaves an incomplete row until filled or removed (D117). An explicit zero bound is preserved and can be entered with 0/Home. Maximum Rating is inclusive and may be used alone; zero matches unrated assets (D57). Legacy CLI field flags reject inverted bounds. Grouped predicates are independent: contradictory All bounds match nothing, and separated Any bounds can select disjoint ranges (D117). Schema v8 preserves existing rules, identities, revisions and replica baselines. Sync retains protocol v2 with a distinct extended Collection record for maximum rules; older servers reject it safely. Existing edit/collection commands and pending-write guards remain in charge of persistence.

Details and List share regional date/time formatting through `dates::DateFormatter` (D53/D54). Dates use numeric regional order/separators, padded day/month and four-digit years, followed by at and the system-format time (for example, 06/10/2026 at 22:30:05 in Britain). macOS uses a localized numeric date template and native time style; Windows normalizes its user short-date pattern while retaining native time formatting; Linux follows LC_ALL/LC_TIME/LANG and the local time zone. Modified timestamps display in local time; Captured keeps the camera's stored wall-clock time, without inventing a time zone. Invalid values show —. A bounded display cache refreshes after 30 seconds of use; stored values and CLI output are unchanged. Deterministic UI fixtures inject explicit regional settings without changing the machine's preferences.

Screenshot comparisons keep a zero failed-pixel allowance. On Linux only, `catalogue-narrow`, `catalogue-collection-counts` and three inspector snapshots use a measured YIQ colour tolerance of 1.0; the expanded/scrolled Collections and light scrolled-inspector snapshots use 3.0 for isolated glyph pixels (D24/D96). D121 extends the measured Linux-only 3.0 setting to List metadata/narrow/light, sync-conflict and light preview snapshots; reviewed differences are at most two channel levels. D129 applies 1.0 to twelve further snapshots and 3.0 to List retina after measuring at most two channel levels in hosted artifacts. Other snapshots/platforms retain 0.6. Baselines were not regenerated to hide CI differences; the D96 settings passed hosted Linux CI.

Native macOS smoke tests isolate the production binary in a temporary app bundle with a unique executable name and bundle identifier, guard the target PID, and wait for menu/picker readiness (D24). Diagnostics are `target/ui-smoke/native-stderr.log` and `native-automation.log`.

Desktop `.icatalog` associations (D97): Linux packages and the macOS bundle declare the type. The macOS desktop receives Finder cold/running open events through the UI-only `fmv-macos-events` adapter, opens existing catalogues after identity validation, and keeps the current catalogue during pending work or invalid opens. The Windows ZIP supplies an opt-in per-user `associate.ps1` helper and `README.txt`; Windows chooses the default in its system UI. Existing `.sqlite` names remain openable but are not registered. Native Finder smoke and the Windows registry test cover the new paths.

`log/devlog.md` EXISTS (gitignored): append a terse entry per task and read its "Still open" bullets when picking work. Create app crates inside `crates/` as they appear.

Desktop preview generation (D167) runs `previews generate` on an editable standalone or server catalogue. The Catalogue menu targets the entire catalogue, Grid/List menus target the selection, and the viewer can generate a missing or damaged preview on request. Keep the catalogue ID and selected asset UIDs through dispatch and viewer reload. Cancel rolls back catalogue writes. Protect originals permits preview generation. Replicas use Fetch preview.

Preview removal (D168) requires `previews remove --assets 1,2` or `previews remove --all true`. The Catalogue and Grid/List menus ask for confirmation. Bind desktop jobs to the open file identity, catalogue ID, reviewed generation and selected UIDs. Remove targeted references and generation markers transactionally, prune unreferenced blobs and retain external files, originals and grid thumbnails.

Stored-preview viewing (D101) uses the read-only `preview` engine command. Grid/List double-click or View preview opens Fit/100% viewing with Close/Escape. JPEG decode is bounded at 1920 pixels per edge and verifies SHA-256 and dimensions. Viewing alone never opens original files. Embedded/cached previews work offline and with read-only catalogues. External bytes can be fetched explicitly in the viewer on eligible editable replicas (D102), or through the CLI.

Real application samples (D107) live in the separate sibling `media-format-samples` repository, pinned as the optional `samples/` submodule. `task test:corpus` verifies its manifest, hashes, dimensions and reference-image comparison; normal workspace tests/`task ci` remain independent of it. The initial corpus is local and unpublished, with licensing facts explicitly unresolved; setup and update commands are in `docs/media-corpus.md`. The existing small CC0 legacy corpus stays in `ivc-file-research/samples/` (D9).

## 7. Before you finish a task

```sh
task ci
```

- Don't claim sync, schema or wasm behaviour that isn't built and tested; keep EXISTS vs PLANNED honest.
- **Keep the docs true — same change, same commit.** Docs are part of the definition of done, not an afterthought. If a change alters what EXISTS vs PLANNED, the crate map, the schema, the CLI surface or a design decision, update the matching doc in the same change: `docs/roadmap.md` (milestone status), `docs/architecture.md` (crate map and layers), `docs/schema.md` (SQLite schema), `docs/decisions.md` (add a new D-numbered entry when you choose an approach), the root `Taskfile.yml` (see the next bullet) and this file. A reader must be able to trust that "EXISTS" means built and tested and "PLANNED" means not yet built; if code and docs disagree the doc is the bug — fix it before you finish, and never claim behaviour a doc still lists as PLANNED until a crate and its tests back it.
- **Reconcile roadmap status automatically (D123).** At task start, identify the matching milestone/backlog entries in `docs/roadmap.md`. Before reporting completion, search the whole roadmap and relevant guides for the feature name, decision IDs and related pending claims (`Open`, `Next`, `Remaining`, `PLANNED`, `not implemented`, `unverified`). Reconcile every matching current-status statement against the final code and validation evidence; adding a completion paragraph alone is insufficient. Move completed work out of Next/backlog, split partially completed bullets so only the unfinished portion remains open, and distinguish build/test qualification from runtime, real-data and browser qualification. Preserve historical decision records and genuine limitations; do not invent new priorities or mark untested work complete. Do this within the task without waiting for the user to request documentation cleanup. The coordinator owns this check even when workers implement the feature. A passing `task ci` does not establish that prose status is accurate.
- Append a terse entry to `log/devlog.md` (what landed, what's still open), including `Roadmap reconciliation:` with the entries corrected or `no status change` and a short reason. Perform the check before writing that result; it is completion evidence, not a substitute for reviewing the roadmap.
- **Keep `Taskfile.yml` current — same change, same commit.** The root `Taskfile.yml` (go-task: `task --list`) is the canonical command surface, so whenever a change adds, renames or removes a workspace command, crate, or gate step, update the matching task in the same change (and `docs/development.md`). Workspace commands are `check`, `build`, `test`, `fmt`, `fmt:check`, `lint`, `layers`, `ci`, `doc` and `clean`. CLI entry points are `cli:run`, `cli:clone`, `cli:previews` and `cli:preview`; the desktop entry point is `ui:run`. The developer corpus tools `media:clip-preview`, `media:reb-preview`, `media:ptg-preview` and `media:procreate-preview` extract a saved CLIP, REB, PTG or Procreate/ProCraft PNG to a new file and optionally compare an export (D106/D108/D110). Focused crate checks are `test:catalog`, `test:media`, `test:engine`, `test:sync` and `ui:test`. `task ui:test` runs headless UI checks (also included in workspace tests); `task ui:visual` compares reviewed screenshot baselines, `task ui:visual:update` explicitly regenerates them for review, and `task ui:smoke` runs native macOS checks with desktop permissions (D24). `task test:scale` is the opt-in 10,000-image workflow and large sync validation (requires a localhost listener). `task ci` is the full gate (`fmt:check`, then `lint`, then `test`, then `test:http`, sequentially). `test:http` exercises the patched HTTP dependency's bounded-reader, early-rejection and TLS parsing regressions (D98). Prefer `task <name>` over ad-hoc invocations so the documented surface stays the one people use; if a task's command changes, change the task — don't add a parallel path.
- `task test` builds the workspace targets, runs unit and integration suites concurrently, then runs doctests (D156). `task t` and `task test:parallel` are aliases.
- **Use the existing command approvals.** Run allowlisted tasks such as `task ci`, `task ui:test`, `task test:sync` and `task test:scale` by their canonical names as plain commands from the repository root, with no shell redirection, environment assignment or wrapper script. Capture output through the command tool. Shell syntax and aliases can prevent a command from matching its narrow approval rule and cause another prompt. When a task needs localhost access, use its existing rule; request a new, narrowly scoped approval only for an action the rules do not cover. Do not use broad shell, Python or Git prefixes to avoid a prompt.
- `task release:build -- --target <triple>` builds the locked release CLI and desktop app; `task release:package -- <triple>` packages them under `target/release-assets`; `task release:test` runs archive/version and Arch metadata regression tests (also included in workspace tests). Linux packaging requires FPM 1.17.0, rpm, bsdtar and zstd; Windows packaging uses PowerShell. See `docs/development.md` for the release matrix and prerequisites.
- For NAS musl targets, use `task nas:build -- <triple>` on matching native Linux with musl-tools/binutils, then `task release:package -- <triple>` and `task nas:test -- <triple>`. These build/package only the CLI; desktop packaging dependencies are unnecessary. No local macOS or cross-architecture NAS build is supported by these tasks.
- For container deployment, use `task docker:build -- <musl-triple> [image]` after building the static CLI, then `task docker:test -- [image]`. Docker/Podman and `readelf` are required for packaging; tests require a container engine. `ICATALOG_TEST_COMPOSE=1` adds real Docker Compose lifecycle checks. Setup and maintenance: `docs/nas-docker.md`.
- Keep the tree building at every step. `cargo xtask layers` joins this list once it exists.

## 8. Parallel agents

Ten reusable project agents EXIST in `.codex/agents/`: `legacy_format`, `media_formats`, `catalogue_sync`, `native_ui`, `release_deployment`, `reviewer`, `codebase_reviewer`, `security_reviewer`, `accessibility_reviewer` and `tester` (D59/D120/D132/D149/D150/D153). Read `docs/agents.md` for their scope, invocation examples and handoff rules. Use `codebase_reviewer` for a requested codebase-wide or broad-area review, and `reviewer` for an independent review of specified changes. Use `tester` for test coverage analysis and verification. Use `accessibility_reviewer` for an independent review of keyboard access and assistive technology across a desktop workflow. The `native_ui` role implements UI fixes. The main conversation coordinates; delegate independent work when it materially helps, usually to one or two specialists. Keep small fixes in the main conversation. Give each worker explicit file ownership; workers do not delegate further. Obtain an independent read-only `reviewer` pass for changes to migrations, imports, catalogue replacement, sync recovery, deletion of synced entities, and commands that move originals or recover interrupted file operations. The coordinator owns integration, final `task ci`, shared docs and devlog unless explicitly assigned. Definitions are on-demand roles, not scheduled/background jobs; omitted model settings inherit the session's choices. Reviewer read-only behaviour is an instruction, not a separate sandbox.

- Use your own target dir (`CARGO_TARGET_DIR=target/agent-<name>`) to avoid the Cargo build lock, and edit only files you own. Shared files (root `Cargo.toml`, engine command registry) get small, surgical edits; re-read before editing.
- Put new commands in a new module rather than growing a shared file.
- If someone else's in-progress edit breaks the build, wait and retry; don't fix their files.
- Keep every `Cargo.toml` valid at all times. Create or rewrite manifests atomically: write to a temp file outside the crate directories, then `mv` it into place.
- Delete `target/agent-*` dirs of finished agents.
- **Stay inside the worktree.** Run commands from the repo root with repo-relative paths (use the tool's `workdir` for a crate directory). Do not `cd` to absolute paths, climb out with `..`, or touch files outside the repo (use the pre-approved temp dir for scratch work) unless it is really, really necessary; if it is, say why first.

## 9. Where things are tracked

- Real today: app-side, `icatalog-catalog`, `icatalog-media`, `icatalog-engine`, `icatalog-sync` (revision-checked user-edit uploads and catalogue/preview pulls, D20/D44), the `icatalog` CLI and the `icatalog-ui` desktop shell; D99 sync check/recovery is implemented; `ivc-file-research/docs/ivc-format.md` and `ivc-file-research/crates/ivc/tests/samples.rs` back the import path.
- EXISTS: `log/devlog.md` (local, gitignored; append a terse entry per task).
- Open question: whether the sync service is mandatory or also offers a simple share-file mode. (Samples corpus: resolved, see `ivc-file-research/samples/fetch.sh`.)


## D112 desktop workspace

The native shell uses craft-ui Workspace/DockArea at the existing Craft pin for
independent Folders, Collections and Details panels. They can move, tab, hide and
float inside the main window; Grid/List stays a protected central frame. View →
Panels and Reset Layout exist in native macOS and in-app menus. Default docks are
220 points left (Folders/Collections 40/60) and 320 points right (Details); user
resizing overrides defaults. Catalogue rows, selection, command workers and
modal guards remain authoritative. WidgetPalette and toolbar fitting/overflow
extend shared-component adoption. D113 applies PhotoCraft/
LightCraft-inspired charcoal/silver surfaces, recessed fields, neutral thumbnail
selection and accessible Grid/List icon controls.

One bounded local workspace.json remembers arrangement across catalogues. Bad or
newer files stay untouched until explicit reset; errors are visible. Debounced
saves use atomic replacement. ICATALOG_UI_STATE_DIR selects an absolute isolated
test directory. Layout never enters catalogue/sync state. Detached OS windows and
named workspace presets are not implemented. Tests and settings paths are in
`docs/development.md`.

D115 joins the browser search field and the magnifying-glass Search button with
matching height and adjacent edges. Enter submits from the field, and the Search
button can be activated by keyboard. The Clear search cross in nonempty fields
clears within the current scope and returns typing focus. Narrow panes keep the
joined control on its own row.


D117 adds grouped Smart Collections: Add Rule/Add Group, All (AND)/Any (OR),
repeated fields, and bounded nesting across all existing predicates. Existing
collections keep their AND meaning. CLI `--rules-json` is mutually exclusive
with legacy field flags; `collection rules --output json` exports a reusable
expression. Legacy field flags continue to mean AND. Schema v9 stores normalized
nodes evaluated through one shared SQL/aggregate matcher; 128 nodes, eight group
levels, 64 KiB encoded input and 1,024-byte rule strings are the limits. Invalid
or empty groups are errors. Sync adds Collection kind 4 for expressions that
cannot use legacy kinds 2/3; old baselines remain readable. Grouped conflicts
choose a complete Rules expression, with Name independent. Update server and
clients together; older builds reject the new schema/record. NOT and new field
comparisons are not implemented.


D122 bounds desktop browsing to 512 assets per page, with filtered counts and
Previous/Next controls. Visible thumbnails decode in a bounded background
worker; stale results are ignored after refresh. Import/Update show per-file
progress and support cooperative Cancel scan, which rolls back the whole command
transaction. Selection is page-scoped. CLI list/find remain unchanged.

D134/D167 display completed Import, Update and batch preview generation metrics in a dismissible egui card and
offer Catalogue → Last scan result for the current catalogue. Successful cards time
out after ten seconds of focused use; errors remain until dismissed. A native
system alert announces completion when the window is in the background.
Windows x64 and ARM64 use the same WinRT toast path and per-user app ID; the MSI
shortcut carries that ID, while portable launches register it when sending a
toast (D141). System delivery remains best effort and needs a logged-in desktop.

D139 enables multi-asset Rating, Category and Add keyword in Details. Mixed
ratings and categories are indicated. One `edit --assets` command applies each
action atomically. D152 expands the existing annotation to ten named colors,
with 0 clearing the category. The CLI and grouped JSON retain `label`. Schema v11
preserves existing annotation values and sync revisions. Upgrade the server and
clients together.


D124 adds Settings… (native macOS app menu/Command-comma; fallback File menu).
Appearance System/Light/Dark persists in bounded local settings.json beside the
workspace file. Sync — current catalogue explicitly saves .sync.toml preferences
without starting a transfer; unsaved connection drafts are discarded on close.
Security paths can remain session-only or be remembered by opt-in; opening checks
with selected files require remembering paths. View keeps layout controls.
No catalogue/schema/protocol change. See docs/development.md for behavior/tests.
