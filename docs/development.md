# iCatalog development guide

When creating a catalogue, CLI `init`, desktop New and Clone check for
existing SQLite sidecars, recovery state, a pending folder operation and
connection settings. Choose another name if any are present (D219).

The desktop **File → New…** action creates and opens a new catalogue without overwriting an existing file; on macOS, use Command-N. The desktop **File → Open…** action selects an existing `.icatalog` or `.sqlite` catalogue. Opening validates the selection before switching; canceling or choosing an invalid file leaves the current catalogue open. Finish any active command or draft first. On macOS, Command-O opens the picker.

Purpose: how to build, test, run and debug. Status vocabulary: **Decided** (owner decision or golden rule), **Proposed** (designed, not built), **Open** (unresolved). The `ivc`, `icatalog-catalog`, `icatalog-media`, `icatalog-engine`, `icatalog-sync`, `icatalog-cli` and `icatalog-ui` crates build today; `icatalog` also provides `sync-check` and `sync-resolve` for explicit, read-only sync inspection and durable conflict recovery.

## Desktop Settings (D124)

Open **iCatalog → Settings…** on macOS, or **File → Settings…** in the fallback
menu; Command-comma (Ctrl-comma elsewhere) opens the same modal. Appearance offers
System, Light and Dark, saved immediately for this computer across catalogues.
`settings.json` is versioned, bounded to 4 KiB and stored beside `workspace.json`
in the per-user application-data directory. `ICATALOG_UI_STATE_DIR` isolates both
files for tests. Invalid files remain untouched until an explicit selection;
failed saves leave the previous appearance active. View still owns panel controls.

Under **Sync — current catalogue**, edit the server address, opening check and
security paths, then choose **Save connection settings**. Saving performs no
network operation. Close, X and Escape discard unsaved connection changes.
The catalogue path identifies the scope; preferences remain in `.sync.toml` and
never enter catalogue snapshots. Without path remembering, security files are
available only during the current catalogue session. Opening checks with selected
security files require remembering those paths. Connection settings are disabled
while browsing a recovery backup. Sync and Connect retain their explicit actions.

`task ui:test` covers persistence, failure/retry, keyboard/modal interactions,
security paths and both themes/scales. The settings tests verify that
`.sync.toml` stores selected token and CA paths only with permission. One test
alternates path remembering on and off across 40 saves to the same catalogue.
It checks that each save omits old paths and synthetic token contents, keeps
the current selection available for the session and leaves all token files
unchanged. `task ui:visual` includes Appearance and Sync settings.
`task ui:smoke` checks native Settings and Command-comma.

## 1. Prerequisites

- **Decided:** Rust toolchain, one Cargo workspace at the repo root.
- **Decided:** the repo pins Rust `1.99.0` via `rust-toolchain.toml`, with rustfmt, clippy and rust-src. rustup installs it on first use. VS Code uses the language server bundled with the rust-analyzer extension so its settings match the server. Cargo and rustc still resolve through the project pin. If the extension was already running when the toolchain file changed, run **rust-analyzer: Restart server** from the Command Palette.
- **macOS:** install Xcode Command Line Tools (`xcode-select --install`) for the native compiler and linker.
- **Ubuntu/Debian desktop:** install `build-essential pkg-config libxkbcommon-dev libwayland-dev libgtk-3-dev libvulkan1 mesa-vulkan-drivers` for the native UI build. The [README setup](../README.md#development-setup) gives the complete first-run sequence.
- **Windows:** install [Visual Studio C++ Build Tools](https://learn.microsoft.com/en-us/windows/dev-environment/rust/setup) with the **Desktop development with C++** workload and a Windows SDK. Windows ARM64 also needs the **MSVC C++ ARM64/ARM64EC build tools** component; x64 tools alone do not cover the `aarch64-pc-windows-msvc` Rust host. `rustup show` reports the active host/toolchain. A `link.exe not found` error usually means these tools are missing or undiscoverable. After installation, restart VS Code and its terminals, then retry `task ui:run`; if discovery still fails, use the matching Visual Studio Developer PowerShell. VS Code itself does not supply the compiler, linker or SDK.
- **Windows tests:** install PowerShell 7 and check `pwsh --version` in the terminal that runs Cargo. The workspace archive test invokes `pwsh` on both x64 and ARM64, including during `cargo test --workspace`, `task test` and `task ci`. The optional `task release:test` also requires Bash on PATH.
- **Windows ARM64 TLS dependency:** [`ring` also requires Clang](https://github.com/briansmith/ring/blob/main/BUILDING.md). Install LLVM/Clang (for example, `winget install --id LLVM.LLVM --exact --source winget`) and ensure its `bin` directory is on `PATH`. Check `clang --version` in a fresh terminal before building. Installing MSVC alone fixes the linker error but can leave `ring` failing with `failed to find tool "clang"`.
- Check local targets with `rustup target list --installed`. For browser work, add the target with `rustup target add wasm32-unknown-unknown` if needed. The first wasm check remains [open](roadmap.md#5-open-backlog).
- NAS CLI builds use native Linux hosts with musl-tools/binutils and the matching musl Rust target (section 8a). Later, **Proposed**: trunk + wasm-bindgen for the browser build.

## 2. Build, test, lint

The gate (**Decided**) for the whole workspace:

```sh
task ci
```

Every member inherits the lint policy in the root `Cargo.toml` (D155). The
root `clippy.toml` allows `unwrap()`, `expect()` and `panic!` in test functions
and explicitly test-gated code. For integration test files whose fixture
helpers need those allowances, use `#![cfg(test)]`. The six panic-related
lints apply to production targets and examples, including compile-time
constants. Unsafe code is forbidden across workspace targets.

`cargo xtask layers | ci` is PLANNED and joins the gate once it exists.

The engine's rescan integration suite is `cargo test -p icatalog-engine --test rescan`
on every platform. Its executable deliberately avoids the name `update`, which
triggered Windows installer detection and OS error 740 when Cargo launched it
without elevation. No administrator privileges or UAC setting changes are needed.
UI fixtures that exercise absolute-path validation use owned temporary directories,
so picker, original-file and saved-security-path checks run on Windows as well as
macOS/Linux. Recovery-path tests preserve native Windows UTF-16 units and Unix
non-UTF-8 bytes; the journal encoding itself is unchanged.

Touch interaction regressions (D131) batch native Touch/Pointer events through
`Harness::input_mut().events`; `Harness::event` processes each event in a separate
frame and can hide stale hit targets. The fixture installs the same input plugin
as the native constructor. `task ui:test` covers swipes, taps, interrupted pending
presses and switching back to mouse dragging. Physical touchscreen checks remain
separate from these headless tests. Close the running desktop before rebuilding
on Windows, where an open executable cannot be replaced.

**Proposed additions (PLANNED, not yet in the gate; D8):**

- cargo-deny licence allow-list + bans (`rawler`, `rawloader`, `ac-ffmpeg`, `ffmpeg-sys*`, libheif, libvips); `ATTRIBUTION.md` diff-check.
- `cargo check -p ivc -p icatalog-media --target wasm32-unknown-unknown` (once the target is installed).
- A fuzz target per public entry point in `icatalog-media` and `ivc`.

Keep media and metadata dependencies in `icatalog-media`. The engine uses
`image` as a dev-dependency solely for synthetic test fixtures (D8/D171).

## 2a. Task shortcuts

A root `Taskfile.yml` ([go-task](https://taskfile.dev)) wraps the common commands:

- `task` lists all tasks.
- `task ci`: the full gate (`fmt:check`, `lint`, `test`, `test:http`, in that order). `task test`, `task lint`, `task fmt:check` and `task layers` run individual checks.
- `task test` (aliases `task t` and `task test:parallel`) builds the workspace test targets and examples, then runs library and binary unit tests alongside the integration tests. Cargo runs doctests after both groups pass. For a Cargo-only workspace run, use `cargo test --workspace`. Set `RUST_TEST_THREADS` to limit concurrency within each group. Sync and UI fixtures need localhost access.
- `task test:catalog`, `task test:media`, `task test:engine`, `task test:sync` and `task ui:test`: focused crate tests. Sync and UI tests need localhost listener access.
- `task test:scale`: opt-in 10,000-image workflow and 10,000-asset HTTP sync round trip; prints timings and needs localhost listener permission. Uses generated media in temporary directories; run separately from the normal gate.
- `task cli:run -- <args>`: run the `icatalog` CLI, e.g. `task cli:run -- init my.sqlite` or `task cli:run -- collection my.sqlite list`.
- `task cli:clone -- local.sqlite --url http://nas:8080`: initialise a new local replica from the server.
- [Semantic search](#semantic-search) uses `task model:siglip2`, `task cli:semantic`, `task cli:find` and `task ui:descriptions`.
- [Local image descriptions](#local-image-descriptions) use `task model:blip`, `task model:florence2` or `task model:smolvlm`, then `task cli:describe`, `task ui:descriptions` and `task benchmark:descriptions`.
- `task cli:previews -- <catalogue> status|generate|remove|external|embed`: generate, remove and manage previews. Use `generate --assets 1,2` for a selection.
- `task media:ptg-preview -- input.ptg new-output.png [export.png]`: extract a saved PTG canvas PNG to a new file and optionally compare an export; [format evidence](ptg-format.md).
- `task media:moko-preview -- input.moko new-output.png [export.png]` extracts the [saved Moko PNG](moko-format.md) to a new file and optionally compares a full-size export. It refuses existing output files.
- `task media:procreate-preview -- input.procreate new-output.png [export.png]`: extract the saved QuickLook PNG from observed Procreate/ProCraft documents (`.procraft` also accepted); [format evidence](procreate-format.md). Refuses existing output files.
- `task media:reb-preview -- input.reb new-output.png [export.png]`: extract a saved REB PNG to a new file and optionally compare an export; [format evidence](reb-format.md).
- `task media:clip-preview -- input.clip new-output.png [export.png]`: developer corpus check; extract the saved PNG without overwriting an existing file and optionally compare a full-size export. See [CLIP format evidence](clip-format.md). Runtime import uses the existing commands.
- `task test:corpus`: verify real application samples from the optional pinned `samples/` submodule. No downloads; absent samples are an error. This is separate from `task ci`; [local setup and updates](media-corpus.md).
- `task ui:run` opens the iCatalog Home screen. Pass an existing catalogue with `task ui:run -- photos.icatalog` to open it directly. Cargo shows build, lock-wait and launch messages in the terminal. `task ui:visual` and `task ui:smoke` run optional visual and native checks (see below).
- `task ui:watch` accepts the same arguments as `ui:run` and restarts the app when you save Rust sources in the UI or its application dependencies, Cargo manifests, the lockfile, catalogue SQL, bundled fonts or the [desktop SVG](#updating-the-desktop-icon-d234). The first run builds Watchexec under `target/ui-watch` and needs access to crates.io. Press Ctrl+C in the terminal to stop watching.
  - `task ui:descriptions` uses the same watcher with SigLIP 2 and local captions enabled in release mode. For example, run `task ui:descriptions -- --read-only-media "Demo set.icatalog"`.
  - To reopen the same test catalogue on every restart, use `task ui:watch -- --read-only-media "Demo set.icatalog"`. The flag protects original media. Catalogue edits are still possible.
  - **A save stops the app before rebuilding.** Unsaved edits and in-memory state are lost. Use disposable data and avoid saving source changes during file operations or sync. If compilation fails, save the corrected source to retry.
  - To check either watcher, start it at Home, save a comment in `crates/icatalog-ui/src/main.rs` and check that the old window closes and one new window opens. Undo the comment and save to check a second restart. Editing this guide should leave the window alone. For `ui:descriptions`, confirm each launch uses `--release` and `--features descriptions`.
- `task release:build -- --target <triple>`, `task release:package -- <triple>`: build the locked release CLI + desktop app and package them under `target/release-assets` (section 8).
- `task release:test` checks the icon encoders and executable match, runs the release packaging and NAS service tests covered by `task ci`, then uses Bash for the draft publication checks in `packaging/test-publish.sh`. It also checks workflow triggers and simulates draft creation and recovery with local repositories on Unix. The service tests need localhost access.
- `task docker:build -- <musl-triple> [image]`: package a verified static CLI into a local image; requires Docker/Podman and `readelf`.
- `task docker:test -- [image]`: disposable container permissions, preview, clone/edit/sync and restart checks. With the Docker CLI and Compose v2, `ICATALOG_TEST_COMPOSE=1` adds Compose checks. See [NAS Docker setup](nas-docker.md).

To measure test execution locally, run `task test` once to build, then time a
second run. Cargo reports elapsed time for each test binary. The Rust test
harness runs independent tests within each binary in parallel. The maximum-rating
UI workflow has a separate test for each theme and display scale. The shared UI
fixture copies a migrated, empty SQLite schema and initializes a fresh catalogue ID.
Preview cache tests use small synthetic images, while the two resize and
orientation workflows still start with 2400×1200 originals. Unix archive tests
use fast gzip compression and exercise the compiled CLI after extraction.

When adding or removing an extension, update the [media guide](media-support.md)
and `crates/icatalog-media/src/extensions.rs` together. In the guide's
**Extensions** column, write each suffix as inline code with a leading dot
and separate entries with spaces. Run
`cargo test -p icatalog-media --lib documented_extensions_match_importer`
to check the lists, counts, RAW classification and unsupported examples.
`task test:media` and `task ci` include this check. Decoder coverage still
requires format-specific fixtures.

Creative-document tests share two executables to avoid linking the media stack
once per format. To run one format, pass its module name as a test filter.
For example, `cargo test -p icatalog-media --test documents reb::` runs the Rebelle
decoder tests, and `cargo test -p icatalog-engine --test document_import reb::`
runs its import, update and offline-preview workflow.

`task ui:visual` and `task ui:visual:update` select the UI test binary with the
same workspace features as `task test`. Running screenshot comparisons after
the workspace gate can therefore reuse the compiled binary.

## 2b. Codex development agents (D59)

Ten project-scoped roles EXIST in `.codex/agents/`: `legacy_format`, `media_formats`,
`catalogue_sync`, `native_ui`, `release_deployment`, `reviewer`, `codebase_reviewer`,
`security_reviewer`, `accessibility_reviewer` and `tester`. The main session
coordinates their bounded tasks; they inherit its model choices and permissions.
The reviewers and tester are read-only by instruction. See [Development agents](agents.md) for
invocation examples, file ownership, isolated build directories and verification.
These are on-demand development tools; no application dependency or Task command is added.

## 3. Workspace layout

Root `Cargo.toml` today: `members = ["ivc-file-research/crates/ivc", "crates/*"]`; `icatalog-catalog` is the first app crate. App crates go in `crates/` (see `docs/architecture.md`).

Adding a crate (**Proposed** procedure):

1. Create `crates/<name>/` with a valid `Cargo.toml`; write it to a temp file outside the crate dirs and `mv` it into place.
2. The glob `crates/*` is already in the root members, so a new crate under `crates/` is picked up automatically.
3. Add `[lints]` with `workspace = true` to inherit the workspace lint policy.
4. Register the crate in the layer test; respect the layering rule.

## 4. Driving the CLI

For the server/client setup, first sync, everyday desktop workflow and conflict recovery, see [Using iCatalog sync](sync-user-guide.md). The [protocol reference](sync.md) covers wire details and limits.

Run the [commands below](#cli-command-reference) from a checkout with
`task cli:run -- <args>` or `cargo run -p icatalog-cli -- <args>`.
Use `icatalog commands` to list the registered commands, `icatalog --help` for
their parameters and `icatalog --version` for the installed version. Options
take the form `--name value`. A following `--option` counts as a missing value (D78).

Catalogue paths are opened as literal filenames (D65), including names that
begin `file:`. Empty and `:memory:` paths are rejected for disk commands.
`init --id` accepts 1–1024 printable ASCII bytes without leading or trailing
spaces; omit it for a generated ID. Use `init` to create a catalogue or `clone`
to publish a verified new replica. Other commands that take a catalogue path
require an existing file (D72).

Import skips a path already catalogued and content currently present at another
path. After Update changes an asset's bytes, its old UID remains stable but no
longer makes the old bytes count as a duplicate (D66).

Desktop **Catalogue → Update** and CLI `update` without a path scan each
folder containing catalogued files without descending into subfolders.
To discover new subfolders or files in an initially empty source, run
`icatalog update photos.icatalog --path /path/to/photos` on the machine
holding the originals. With `--path`, recursion defaults to true.

Update hashes files even when size and stored modification time match, so a
same-size replacement with the original timestamp refreshes the asset and
thumbnail (D70). An unchanged file is read in bounded chunks without decoding.
Import and Update stop a full-file read if a source grows past its observed
size or 512 MiB cap; a size change is counted as a per-file failure (or a
size skip at the cap), leaving the previous asset untouched (D73).
Paths containing non-UTF-8 bytes are reported as skipped during import/update
until the catalogue path model can represent them byte-exactly.
Desktop Import rejects a selected non-UTF-8 directory before dispatch and
shows the error in the status area (D68).

CLI and desktop startup read OS arguments without assuming UTF-8. The CLI passes a catalogue filename through byte-for-byte on Unix: a filesystem that supports it can open the catalogue, while one that rejects it returns an ordinary error. The CLI never substitutes replacement characters into a path. Command names, option values and positional text must be UTF-8 because the current command parameters and stored imported-media paths are strings; malformed values return a usage error. Choose a UTF-8 source path before `import`/`update` if that option is rejected.

Linux runtime validation is confirmed: the CLI regression
`non_utf8_catalogue_path_is_byte_exact_and_text_arguments_fail_cleanly` passed
in the Ubuntu 24.04 workspace gate in [hosted run 43113311836](https://github.com/calligrumpy/iCatalog-app/actions/runs/43113311836)
on 2026-11-11, at commit `a26a708`. It covers byte-exact catalogue creation and
reopening where the filesystem permits it, rejects malformed text arguments,
and checks that no replacement-character catalogue is created.

The CLI also rejects unknown long options for each command with a usage error
before opening a catalogue or applying any requested edit (D71).

For a local sync test, start the service in one terminal with an existing
catalogue. To create a new test catalogue first, run
`task cli:run -- init nas.icatalog`. The service requires an existing file (D60).

```sh
task cli:run -- serve nas.icatalog --port 8080
```

In another terminal on the same machine, clone to a new filename and test an
idle sync. The listener defaults to loopback.

```sh
task cli:clone -- local.icatalog --url http://127.0.0.1:8080
task cli:run -- sync local.icatalog --url http://127.0.0.1:8080
```

For separate machines, follow the [NAS listener and HTTPS instructions](sync-user-guide.md#2-start-the-service-on-the-server).
Use compatible builds on both peers for protocol v2 and schema v13. A clone
establishes a baseline immediately. A [manual copy](sync-user-guide.md#4-alternative-copy-an-existing-server-catalogue-then-sync)
needs an initial sync before editing. Pre-existing local changes survive in
the backup and require manual re-entry.

Replicas upload annotation and Collection edits by UID and revision (D125).
A `sync deferred` result can mean the server committed an upload and the reply
was lost. Keep `<catalogue>.sync-state.sqlite` beside the replica and retry with
the updated client. For uploads recorded by that client, retry checks any
intervening local undo against the server and preserves differences for
conflict review (D172).

Run Import and Update on the server or a standalone catalogue. See
[conflict recovery](sync-user-guide.md#recovering-conflicting-edits-or-pre-first-sync-work)
for the different outcomes of local and server deletions. The
[protocol reference](sync.md) covers transfers, worker limits and retries.

Desktop generation (D167) is available on editable standalone or server catalogues.
Use **Catalogue → Generate Previews for Entire Catalogue**, the Grid/List selection
menu, or **Generate preview** in the unavailable viewer. Import and Update
remain independent. Batch jobs report counts via **Catalogue → Last scan result**.
Cancel rolls back the active transaction. External files already written may
remain. The viewer reloads verified pixels after a successful single-image job.

The `generate` action accepts `--assets 1,2` (up to 32,000 IDs) and optional
`--asset-uids '["first","second"]'` in matching order. An optional
`--expected-catalogue-id` binds generation to a previously opened current
catalogue. Desktop selections always supply both identity checks. Omitting
the selection generates previews for the whole catalogue.

Use `task cli:previews -- photos.icatalog remove --assets 1,2` or
`task cli:previews -- photos.icatalog remove --all true` (D168). These scopes
are mutually exclusive. The CLI runs immediately. The desktop asks for
confirmation in **Catalogue → Remove Previews from Entire Catalogue…** and the
Grid/List selection menu, passing the identity checks above and
`--expected-generation`. The result counts removed asset references.
Removal retains grid thumbnails, shared preview blobs and external files.
It hides the affected [generated descriptions](#local-image-descriptions)
from Details and search. Generating the same previews again from unchanged
originals makes the saved descriptions available again.

For [InDesign documents and templates](media-support.md#indesign-documents-and-templates),
use Import on the folder or Update on an existing scanned folder. Use
`indd` or `indt` in Smart Collection format rules. Generate Previews saves
the embedded image for offline viewing. If iCatalog reports a missing preview,
enable preview images in InDesign's File Handling preferences, save the
document again and reimport its folder. Run
`cargo test -p icatalog-engine --test document_import indesign` for the synthetic
container, replacement and offline viewing checks.

For HEIC, HEIF and AVIF stills, run Import on the folder or Update on an
existing scanned folder. To correct older transparent renditions and recover
missed EXIF, run Update followed by Generate Previews (D233).
Generate Previews creates offline JPEGs using the
primary or a linked thumbnail. Files without a usable image are skipped.
See [HEIC and AVIF stills](media-support.md#heic-and-avif-stills).
Run `cargo test -p icatalog-media -p icatalog-engine --test heif` for the
synthetic container and catalogue round trips, including compact stills,
implicit item lengths, alpha masks, EXIF prefixes, cache renewal and misleading
file extensions.

Preview generation is explicit: `task cli:previews -- photos.sqlite generate` makes oriented JPEG previews with long edge at most 1920 pixels, using original media and the shared media adapter. Imported TIFFs are raster images; RAW prefers embedded JPEGs and can perform a basic conversion. Creative-document coverage and limits are in [Media support](media-support.md) (D105). Embedded storage is the default for a portable standalone file. For a NAS run `task cli:previews -- nas.sqlite external`, then Generate; `embed` converts referenced bytes back into SQLite and `status` reports mode/count. Conversion verifies all referenced blobs and commits atomically; external files are retained for recovery. Generate can rebuild previews that fail [cache checks](media-support.md#preview-cache-checks) from unchanged originals (D86). `task cli:run -- sync local.icatalog --url http://127.0.0.1:8080 --preview <sha>` fetches one referenced preview using GET only, verifies SHA-256, reuses valid cached bytes and refetches corrupt local bytes. In Grid or List, press **Space** on an image with a stored preview to open the same Fit/100% viewer as double-click or **View preview** (D101/D176). `task cli:preview -- photos.icatalog --id 1` verifies the same preview and prints its details. Missing external preview bytes can be fetched explicitly with `sync --preview` or, on eligible editable replicas, the desktop viewer’s Fetch preview button (D102). Opening the viewer does not read original media or start a request.

### CLI command reference

Run `icatalog [--read-only-media] <command> <catalogue> [options]`.
The global flag protects originals while allowing catalogue edits.
`check-updates` takes no catalogue argument.

| Subcommand | Example | Purpose |
|---|---|---|
| `init` | `icatalog init photos.icatalog` | Create an empty catalogue |
| `open` | `icatalog open photos.sqlite` | Validate an existing catalogue and print a summary; a missing file is an error |
| `check-updates` | `icatalog check-updates` | Check published GitHub releases on request without a catalogue (D142); report release status with a releases link, or an error. No installation. |
| `import` | `icatalog import photos.sqlite --path ~/Pictures --kind removable` | Build a source and folder tree from a directory of [supported media](media-support.md) (D21). Source kinds are `local`, `optical`, `removable` and `network`. Omit the kind to retain an existing one or default to local. `--recursive` accepts `true`/`1`/`yes` or `false`/`0`/`no` (default true). Other values fail before import (D79). Legacy catalogue import remains planned. |
| `list` / `find` | `icatalog find photos.sqlite beach --show-scores` | Rank qualifying images with SigLIP 2 when available, then include literal matches. Use `--min-similarity 0.09` for stricter visual matching, `--text-only` for Unicode name/path/description substring matching (D83) or `--description-only` for saved descriptions alone. |
| `semantic` | `icatalog semantic photos.icatalog index` | Save or update the visual index in the catalogue. Use `search --query "snowy peak"` for up to 20 qualifying visual matches alone. Search accepts `--min-similarity` and `--show-scores`. Requires the native `descriptions` feature (D239–D241). |
| `update` | `icatalog update photos.sqlite` | Rescan folders containing catalogued files (D14). Add `--path /path/to/photos` for a recursive scan including new folders. An absent source root is reported `offline` and never marked missing (D21). A path is marked missing only after a `NotFound` probe; access errors are counted and preserve its prior state (D77). Unreadable files are counted/skipped; a catalogue write failure aborts and rolls back the rescan. A decodable replacement is required before its asset and thumbnail advance. Changed media refreshes or removes stored raw XMP without changing user edits (D80). |
| `refresh` | `icatalog refresh photos.icatalog --id 3` | Check one original and update its metadata and grid thumbnail if needed (D144). |
| `original` | `icatalog original photos.icatalog --id 3` | Print the path to an accessible original (D145). |
| `source` | `icatalog source photos.icatalog list` | List/show, rename, relink and forget imported roots (D143). |
| `folder` | `icatalog folder photos.icatalog pending` | List, create or rename folders and move within one source. Use the pending operation ID to [recover or cancel](#organise-originals-on-disk-d146) interrupted work (D146/D148). |
| `edit` | `icatalog edit photos.sqlite --id 3 --rating 5 --keyword sunset` | Set keywords, rating and category (D16/D139/D152). Use `--assets 3,4,5` instead of `--id 3` to apply one atomic edit to several assets. Repeating an unchanged rating/label does not write or advance generation (D82). Use `--keyword-exact` or `--remove-keyword-exact` for one name containing commas. When combined, keyword additions are applied first, removals next, and `--clear-keywords true` clears the resulting set. Pass `--expected-generation` with the reviewed generation to reject a stale edit (D192). |
| `collection` | `icatalog collection photos.sqlite create --name "Favourites"` | Manual and Smart Collections: create, browse, rename, convert, delete, edit rules and manual membership (D25/D35/D125/D231) |
| `previews` | `icatalog previews photos.sqlite generate` | Generate or remove all or selected previews and convert storage (EXISTS, D20/D44/D167/D168) |
| `preview` | `icatalog preview photos.icatalog --id 3` | Verify and decode a stored preview, then print its details without reading the original (D101). |
| `describe` | `icatalog describe photos.icatalog show --id 3` | Show a saved description or [generate descriptions](#local-image-descriptions) from stored previews with the optional native feature. |
| `clone` | `icatalog clone photos.sqlite --url http://nas:8080` | Create a new verified local replica; no prior init/copy needed (EXISTS, D45) |
| `sync` | `icatalog sync photos.sqlite --url http://nas:8080` | Push user edits and pull the catalogue; optional `--preview <sha>` fetch (EXISTS, D20/D44) |
| `sync-check` | `icatalog sync-check photos.sqlite --url http://nas:8080` | Read-only report of reachability, generations, pending edits and recovery conflicts (EXISTS, D99) |
| `sync-resolve` | `icatalog sync-resolve photos.sqlite --action list` | Report the recovery phase and page conflicts. Use the session ID for `show`, `choose` and `apply`. Use `recover` to resume a verified staged replacement (D99). |
| `serve` | `icatalog serve photos.sqlite --port 8080` | Run the NAS sync service. Add `--auto-tls-host nas.home.arpa --security-dir /private/directory` for private HTTPS (D226). |
| `status` | `icatalog status photos.sqlite` | Catalogue counts, generation and schema version. Use `sync-check` for sync state. |

Each subcommand is a thin wrapper over a command: the engine registry (including `collection`) or the sync registry in `icatalog-sync` (`check-updates`, `clone`, `sync`, `sync-check`, `sync-resolve`, `serve`); the shell merges both (D18/D99/D142). `check-updates` uses an in-memory context and takes no catalogue argument.

### Manage imported sources

Run `icatalog source photos.icatalog list` to find a source ID. Use
`show --id 1` to inspect it or `rename --id 1 --name "Photo Library"` to
change the display name. These actions use the same command as **Manage
Sources…** and the source root context menu in the desktop Folders panel.
Replicas can inspect sources. Make changes in the standalone or server catalogue.

After moving a library, run `icatalog source photos.icatalog relink --id 1 --path /new/root`.
Relink checks the expected relative paths against stored content hashes. At least one
original must match. Absent originals are counted and will be marked missing.
Conflicting files, paths or inaccessible originals stop the relink. Review the
report, then repeat the same command with `--confirm <token>`. The desktop uses a
directory picker, a progress display with Cancel, and a confirmation dialog.
Once confirmed, Open original, Update and reimport use the new location.

To forget a source, use `forget --id 1 --assets keep` to move its entries to
Unassigned or `forget --id 1 --assets remove` to remove its catalogue entries
and their annotations and Collection memberships. Preview the selected mode
and repeat it with `--confirm <token>`. Both modes leave the original files on
disk. Relink and Forget confirmations cover the open catalogue file, source
details and affected asset identities (D191). Repeat the preview after an
upgrade, a catalogue replacement or a stale token error. These examples work with
`task cli:run -- source photos.icatalog …`.

The CLI regression for a stale Forget confirmation looks up the replacement
asset using native path separators on each platform. It checks that the
asset keeps its UID and rating and the original file remains on disk.

The desktop binds Rename to the source details it displayed. Relink checks
case-equivalent aliases when looking for another catalogue owner. Forgetting
assets removes embedded preview blobs after their last reference is removed.

### Organise originals on disk (D146)

Find folder IDs with `icatalog folder photos.icatalog list`. An imported root
can be a parent or destination. Use Manage Sources to change its display name.

```sh
icatalog folder photos.icatalog create --parent 2 --name "To review"
icatalog folder photos.icatalog rename --id 3 --name "Reviewed"
icatalog folder photos.icatalog move --parent 3 --assets 10,11
icatalog --read-only-media import photos.icatalog --path /media
```

Folder and file operations require an editable standalone or server catalogue.
Move and Rename require unambiguous absolute paths for all affected originals.
Legacy rows with separate raw path bytes block the operation before it starts (D213).
Moves stay within one mounted source and one filesystem. The destination must
be vacant and moves check the original against its stored content hash. Run
Refresh if an original has been edited outside iCatalog. Moves and renames
preserve catalogue IDs, annotations, Collections and stored previews.
Operations handle up to 4,096 selected files or affected catalogue records.
The catalogue's external preview store and recorded original paths are protected
from folder operations, including when an original is currently missing.
Move also refuses destinations reserved by Unassigned entries through another
spelling of the destination directory. Move and Rename refuse to proceed
when moving a file or directory would leave an aliased original path pointing to the
old location.

Start the CLI or desktop with `--read-only-media` to protect originals for that
process. Set `ICATALOG_READ_ONLY_MEDIA=true` for all invocations in an environment.
Ordinary launches allow file operations when filesystem permissions permit.
Catalogue edits, import, refresh, preview generation and sync remain available
in protected mode. To use this policy as an OS boundary, mount media read-only.

After an interruption, run `icatalog folder photos.icatalog pending` and review
the source and destination paths. Copy the ID from the `operation` column.
Run `icatalog folder photos.icatalog recover --operation <id>` to finish the
reviewed operation. If all originals are still at their recorded starting
paths, `icatalog folder photos.icatalog cancel --operation <id>` clears it.
The desktop supplies the ID from the open recovery dialog. If the operation
has changed, inspect the new paths before deciding whether to proceed.
An unexpected file or directory at either location stops recovery. Resolve
the collision without discarding either file, then retry. For an interrupted
folder creation that cannot verify the new directory's identity, move the
directory aside before retrying.
Keep the catalogue and its `.media-operation.json` companion together until
recovery finishes. Update and catalogue replacement wait for recovery.

### Copy an authoritative catalogue

For a new client, prefer [clone](sync-user-guide.md#3-clone-a-local-catalogue-on-each-client).
To move the authoritative catalogue to a new server or seed a client manually,
prepare the source on the original machine first.

1. Stop the service and close all other writers. Back up the entire catalogue
   directory, including any SQLite journals, `.media-operation.json` and external
   `previews`. Keep the original files together.
2. Run `icatalog open Library.icatalog` with the original catalogue path so
   SQLite can recover any interrupted transaction in place. Use a compatible
   version of iCatalog. A writable open can also apply pending schema migrations.
3. Run `icatalog folder Library.icatalog pending` on the same file. If a file
   operation is pending, [review and resolve it](#organise-originals-on-disk-d146)
   while the originals are accessible. Check again before proceeding. Stop if
   either check fails.
4. With all writers closed, copy the clean catalogue to an unused destination.
   For a server move, copy the external `previews` directory too and keep the old
   service stopped. For a manual client copy, restart the server and
   [sync before editing](sync-user-guide.md#4-alternative-copy-an-existing-server-catalogue-then-sync).

### Manual and Smart Collections

Manual Collections (D25) use `collection <catalogue> <action>`. Replace
`COLLECTION_ID` with the ID returned by `create` or `collection … list`.
For membership changes, replace `ASSET_ID` with an asset ID from `list`
and `ASSET_IDS` with a comma-separated list of asset IDs.

```sh
task cli:run -- collection photos.sqlite create --name "Favourites"
task cli:run -- collection photos.sqlite list
task cli:run -- list photos.sqlite
task cli:run -- collection photos.sqlite add --id COLLECTION_ID --asset ASSET_ID
task cli:run -- collection photos.sqlite add --id COLLECTION_ID --assets ASSET_IDS
task cli:run -- collection photos.sqlite show --id COLLECTION_ID
task cli:run -- find photos.sqlite sunset --collection COLLECTION_ID --rating 4
task cli:run -- list photos.sqlite --collection COLLECTION_ID --limit 20
task cli:run -- collection photos.sqlite remove --id COLLECTION_ID --asset ASSET_ID
```

For `find`, `--rating 0` means a minimum rating of zero and includes all assets. `--label 0` finds uncategorised assets, including those with no annotation row. Use `--label 1` through `--label 10` to find an exact category.

Use `icatalog edit photos.icatalog --id 3 --label 8` to assign Teal to asset 3
or `--label 0` to clear its category. Category IDs map to a fixed palette.

| ID | Category | ID | Category |
|---:|---|---:|---|
| 1 | Red | 6 | Purple |
| 2 | Orange | 7 | Pink |
| 3 | Yellow | 8 | Teal |
| 4 | Green | 9 | Brown |
| 5 | Blue | 10 | Gray |

Names are trimmed, limited to 1024 UTF-8 bytes and cannot contain control characters. Names may repeat. Check the Collection ID in the target catalogue before renaming, converting or deleting. Add/remove are idempotent. Membership does not move or delete assets, folders or media. Smart Collections are implemented (D35); see below.

**Convert a Collection (D231).** Right-click a Collection or focus its row
and press Shift+F10. The name and ID stay the same. Conversion replaces the
previous membership or rules. Save a separate copy first if you need both.

- **Convert to Smart Collection…** opens the rule editor. Set at least one
  rule and check the live preview. **Convert** replaces the manual list.
  Assets stay in the catalogue and future matches update automatically.
- **Convert to Manual Collection…** shows how many assets match across
  the whole catalogue, including those outside the current search or folder.
  **Convert** removes the rules and fixes membership at those matches.
  You can then add or remove members by hand.

For example, preview a rating rule, convert an existing manual Collection,
export the rules, then freeze its current matches.

```sh
icatalog collection photos.icatalog preview-smart --min-rating 4
icatalog collection photos.icatalog convert-smart --id COLLECTION_ID --min-rating 4
icatalog collection photos.icatalog rules --id COLLECTION_ID --output json
icatalog collection photos.icatalog convert-manual --id COLLECTION_ID
```

The CLI converts immediately. The two actions require the opposite starting
kind. Callers acting on an earlier selection can supply `--expected-uid`
and `--expected-revision` together and optionally `--expected-generation`.
The desktop checks the displayed revision and UID and also checks the
catalogue generation before freezing matches. If a check fails, refresh
and review the Collection again. On replicas, [sync the conversion](sync-user-guide.md#working-offline)
explicitly.

Delete either kind with `task cli:run -- collection photos.sqlite delete --id COLLECTION_ID`. In the desktop, choose **Delete…** from a Collection's context menu, then confirm **Delete Collection**. The desktop sends the displayed UID and local revision. If another session changes the name, membership or rules, reopen the confirmation after refreshing. A missing revision leaves the Collection readable with Delete disabled. CLI callers with a reviewed identity can supply both `--expected-uid` and `--expected-revision` (D209). This removes the Collection, its membership or rules, and keeps the assets and other Collections. On a replica, the deletion stays pending until explicit sync; a concurrent server edit is reported as a conflict for an explicit local or server choice (D125).

Rename either collection kind with `task cli:run -- collection photos.sqlite rename --id COLLECTION_ID --name "New name"`. In the desktop sidebar, double-click a normal Collection (D41), or right-click either kind and choose **Rename…**. The current name is selected for replacement; **Rename** or Enter saves, while Cancel/Escape/backdrop dismisses without writing. Blank names disable Rename. Invalid names and failed writes preserve the entered name and show an inline error for retry. Controls and cancellation are disabled while saving. Renaming preserves collection ids, manual membership, smart rules, active selections and counts; the sidebar reorders by the new name (D36). Double-clicking selects the target without briefly deselecting it; a plain click on an already selected Collection waits for the double-click interval before returning to All. New selections and modifier gestures remain immediate, and pending commands/modals block opening another dialog.

Smart Collections evaluate stored rules against the current catalogue automatically.
Preview the draft, then create the Collection.

```sh
task cli:run -- collection my.sqlite preview-smart --format JPEG --min-rating 4
task cli:run -- collection my.sqlite create-smart --name "Highly rated JPEGs" --format JPEG --min-rating 4
```

Replace `SMART_ID` below with the ID printed by this `create-smart` command.
The desktop checks the original name and UID before renaming and also
checks the original rules before saving Edit Rules (D188). If another
editor changed those values, the dialog keeps your draft. For the same
checks in the CLI, use `--expected-uid` and `--expected-name` with `rename`
or `set-rules`. With `set-rules`, pass the original `rules --output json`
value as `--expected-rules-json`.

Check the existing rules before editing. **`set-rules` replaces all rules**,
so repeat any conditions you want to keep.

```sh
task cli:run -- collection my.sqlite rules --id SMART_ID
task cli:run -- collection my.sqlite set-rules --id SMART_ID --format JPEG --min-rating 4 --lens "50 mm" --captured-from 2024-01-01 --captured-to 2024-12-31
task cli:run -- list my.sqlite --collection SMART_ID
```

The desktop **Format** field and CLI `--format` accept comma-, semicolon- or space-separated alternatives (D109), such as `JPEG, PNG, NEF` or `.jpg; .tif`. Matching ignores ASCII case, accepts leading dots and treats JPG/JPE as JPEG and TIF as TIFF. Duplicates and empty separators are harmless; separator-only or dot-only entries match nothing and remain editable. Matching uses the catalogue’s detected format, not the filename suffix. The preview, saved membership and counts use the same matcher. Format alternatives remain one rule inside a group; the group operator controls how that rule combines with other rules.

Exact Smart keyword rules preserve surrounding spaces in CLI and desktop entry (D85). A keyword added with `--keyword-exact " travel "` matches a Smart rule entered as `--keyword " travel "`.

`collection list` includes a `kind` column (`manual`/`smart`). Include `--name "New name"` with `set-rules` to rename the Smart Collection in the same atomic save. Omitting it preserves the name (D38).

Supported options are `--format` (any listed format or extension, e.g. `--format "jpg,png,nef"`), `--captured-from`/`--captured-to` (inclusive local dates in `YYYY-MM-DD` form), `--camera` (make/model contains), `--lens` (contains), `--min-rating`/`--max-rating` (inclusive 0–5 bounds), `--label` (category ID 0–10), `--keyword` (exact, case-sensitive), and `--text` (filename/path contains). Text matching other than keywords ignores case; `%` and `_` are literal characters. At least one rule is required. Individual CLI field options retain their original AND behavior. Missing extracted metadata does not match a corresponding rule; absent annotations count as rating/label zero. Rule text is limited to 1024 UTF-8 bytes without control characters. Format alternatives are ORed within that field.

For mixed AND/OR expressions, use `--rules-json` instead of individual field options (D117). In this separate example, replace `PAINTINGS_ID` with the ID returned for Paintings in `paintings.icatalog`.

```sh
task cli:run -- collection paintings.icatalog create-smart --name Paintings --rules-json '{"any":[{"field":"format","value":"PTG, REB, CLIP"},{"field":"keyword","value":"painting"}]}'
task cli:run -- collection paintings.icatalog preview-smart --rules-json '{"all":[{"any":[{"field":"format","value":"PTG, REB, CLIP"},{"field":"keyword","value":"painting"}]},{"field":"min-rating","value":4}]}'
task cli:run -- collection paintings.icatalog rules --id PAINTINGS_ID --output json
```

JSON groups use `{"all":[...]}` or `{"any":[...]}`. Leaves use `{"field":"keyword","value":"painting"}`; field names match the individual CLI options above, and rating/label values are JSON integers. Repeated fields are supported. The exported JSON can be passed to `create-smart`, `convert-smart`, `preview-smart`, or `set-rules` through `--rules-json`. Mixing JSON with individual rule options is an error. Trees are limited to 128 nodes, eight group levels, and 64 KiB of JSON; empty groups, incomplete rules, unknown fields, and invalid values are rejected. Date/rating bounds in separate alternatives are independent.

In the desktop's **New Collection…** modal, select **Smart Collection**. Choose **All (AND)** or **Any (OR)** for the root group, then use **Add Rule** to choose a field and value. **Add Group** nests another All/Any group. Remove unwanted rows or groups with their removal controls. The same field can appear more than once, for example Keyword is painting OR Keyword is drawing. New groups default to All. Older flat rules migrate to equivalent All groups. The editor preserves existing All/Any groups and nesting. The rule area scrolls while Name, preview, and actions remain outside it. A monochrome **sparkle icon** identifies Smart Collection rows and a **briefcase icon** identifies manual Collections (D116); tooltips and screen readers retain the Smart Collection type. Double-click a Smart Collection or right-click it and choose **Edit Rules…** to edit its name and rules together. **Save**, or Enter from Name, saves both atomically; Cancel/Escape dismisses without changes. Blank names disable Save, and validation or write failures preserve both inputs for retry. On macOS, double-click timing follows the system preference (D39), with a 500 ms fallback when unavailable. An already selected Smart Collection stays selected between the two clicks (D40). A single plain click deselects it after the double-click interval; new selections and modifier gestures stay immediate. Another pointer/keyboard/scroll action cancels a pending deselection. Double-click selects the targeted Smart Collection; normal Collections open Rename on double-click (D41), and dialogs cannot open during a pending command (D38). Rules use the normal background command worker with disabled pending controls and inline errors that preserve inputs for retry. Membership and counts update after import/update/annotation edits. Smart and manual collections can be selected together using the existing modifiers, and search further narrows the result. Smart rows accept no membership drops and are omitted from the asset membership-checkbox menu.

Opening an older catalogue for writing normally upgrades it to [schema v13](schema.md#v13-image-embeddings-d240).
Smart rules originated in v6 and grouped rules in v9. Builds without v13 support
refuse upgraded catalogues. Update both server and clients before syncing.

Create/Edit Rules shows a live count across the whole catalogue and a plain-language summary showing **AND**, **OR**, and parentheses for groups (D37/D117). Previews update after a short typing pause without saving or changing the catalogue; they ignore the current sidebar/search filter. Invalid rules show a preview error rather than zero matches. Long summaries scroll within the preview area. The CLI opens the catalogue read-only for `collection preview-smart`. It evaluates the supplied rules without saving them or migrating the file. No Collection name or ID is needed.

**Minimum Rating** includes that rating and higher; **Maximum Rating** includes that rating and lower (D57). Either may stand alone. Within an All group, equal bounds select an exact rating. Legacy CLI field options reject a minimum above the maximum; grouped predicates are validated independently, so `Minimum Rating 4 OR Maximum Rating 2` is valid. A maximum of 0 matches unrated assets, including those without annotations. Remove the rule row to remove its restriction; a cleared rating row is incomplete until a value is chosen or the row is removed. CLI examples: `task cli:run -- collection my.sqlite preview-smart --max-rating 2` or `task cli:run -- collection my.sqlite set-rules --id SMART_ID --min-rating 2 --max-rating 4`. Both use the same stored rating displayed in the inspector. Ratings may be seeded from embedded XMP on import or assigned in iCatalog. For example, a photo rated 4 with no camera metadata matches a rating-only minimum of 4, but does not match a minimum of 5 or a combined camera rule such as Sony. For a rating-only collection, add only the desired rating rule rows. All requires every child to match; Any requires at least one child to match.

Ratings (D56/D57) share five-star components across List, Details and the Minimum/Maximum Rating fields in Create/Edit Smart Collection. List stars remain read-only so row clicks/drags retain their existing behavior. In the editors, click a star to set 1–5; click the current star again or press Delete/Backspace while a star is focused to clear. Details clearing means unrated (0); clearing a rating rule leaves an incomplete row until it is filled or removed. Keys 0–5 set a value, arrows adjust within bounds, and Home/End select 0/5. An explicit bound of 0 remains distinct from no rule and survives save/reopen. Each star has a 24-point target and accessible name/value grouping; pending saves disable editing. Existing command/preview validation, persistence and cancellation paths are unchanged. Headless checks cover pointer/keyboard/clear/disabled behavior in both themes at 1×/1.5×/2×, all persisted asset ratings, optional/zero Smart rules, cancellation, live counts and existing write-failure guards. No Taskfile command/gate change.

### Semantic search

SigLIP 2 is the default image search model in the optional native
`descriptions` build. The first build may download the CPU ONNX Runtime.
Install the pinned 1.54 GB model once. Index a writable standalone or
authoritative server catalogue on this machine. Skip preview generation
if current previews are already available.

```sh
task model:siglip2
task cli:previews -- photos.icatalog generate
task cli:semantic -- photos.icatalog index
task cli:find -- photos.icatalog "woman in a space suit"
task cli:find -- photos.icatalog "birds" --min-similarity 0.09 --show-scores
task cli:semantic -- photos.icatalog search --query "woman in a space suit"
task cli:semantic -- photos.icatalog search --query "birds" --min-similarity -1 --show-scores
task cli:find -- photos.icatalog "holiday" --text-only
task ui:descriptions -- photos.icatalog
```

In the desktop choose **Catalogue → Index images for search**, then submit
your query in the search box. Indexing uses stored previews only. Cancel
between images and rerun to resume, or rerun after adding images or updating
previews. No caption model is needed. **Settings → Descriptions → Search
image content with SigLIP 2** starts enabled. Turn it off for text only
until you quit.

Under **Settings → Descriptions → Image Search**, choose a minimum similarity.
Each preset takes effect immediately. For **Custom**, enter a finite value
from −1 to 1 and press Enter or **Apply**. **Reset to Balanced** restores
the default. The desktop saves sensitivity on this computer across launches
and catalogues. It updates the last submitted search using the existing
scores and leaves draft text alone. No reindexing is required.

In Grid and List, the bottom status bar shows when SigLIP 2 is searching,
when it finds visual matches and when none meet the current minimum.
If visual search fails, hover over the text-only message for details.
Clearing the search removes its status.

| Sensitivity | Minimum cosine score | When to use it |
|---|---:|---|
| Broad | 0.050 | Explore weaker matches or recover missing subjects |
| Balanced (default) | 0.075 | Start here for general searches |
| Strict | 0.090 | Reduce unrelated results |

The score measures similarity. It cannot confirm that a subject is present.
See the [study and false positives](siglip2-study.md#search-sensitivity).
Select a result and look under **Search match** in Details to see the
submitted query and every matching source (D244). Hover over **• SigLIP 2**
to see the cosine score and minimum for a visual hit. **Filename**, **Path** and
**Generated description** identify literal matches. Searching for `birds`
in `Photos/Birds/birds.jpg` gives both Filename and Path. In
`Photos/birds.jpg` it gives Filename alone unless another source matches.

Non-default sensitivity adds an optional field to
`settings.json`. Older builds may warn about this setting. Reset to Balanced
before switching back to an older build to remove the field.

Search ranks up to 20 images meeting or exceeding the minimum within the
selected scope. Remaining name, path and generated description matches
follow once each, regardless of the minimum. An empty result is valid.
CLI filters apply before ranking and `--limit` applies afterwards. Both
`find` and `semantic search` default to 0.075 independently of the desktop.
Use `--min-similarity` to override it for one invocation. A value of `-1`
restores the previous nearest-20 behaviour. Omit the option for text-only
and description-only searches. Use `--show-scores` to append the matching
sources, score and minimum. A result appears once, with sources joined
in the `match` column, for example `SigLIP 2 + Filename + Generated description`.
Dashes mark scores and minimums for text hits without a qualifying visual
rank. Only sources used by the requested search mode appear.

Without the feature, model or usable index, ordinary search still finds
text. Use the explicit
`semantic` search command to diagnose model or index errors. Queries accept
up to 4096 bytes and 64 tokens including the end marker.

The [index](schema.md#v13-image-embeddings-d240) lives in the SQLite
catalogue. Backups and sync pulls include it. Each indexed image adds
3 KiB of vector data plus metadata and SQLite overhead. Removing a preview
hides the search result but retains the vector, which can reveal information
about the photo. Keep catalogue copies and backups private.

**Upgrading an existing index.** Back up the catalogue and update all peers
to builds supporting schema v13 before opening it. Ordinary CLI `find`
can run the migration, which creates an empty table. The explicit
`semantic search` command opens read-only.
Run **Index images for search** once on the standalone or server catalogue
with the old `index-*` directory still in the model directory. Indexing
imports matching, verified `.vec` files and leaves the files untouched.
It uses current previews to regenerate missing or invalid entries. The
summary reports how many files it imported. Rerun after generating any
missing previews.

To inspect the stored rows, including stale entries, run

```sh
sqlite3 -readonly photos.icatalog 'SELECT model, count(*) AS images, sum(length(embedding)) AS vector_bytes FROM image_embedding GROUP BY model;'
```

Model files stay in `target/siglip2` by default. Set `ICATALOG_SIGLIP2_DIR`
for setup, indexing and search to use another private location. Cleaning
the build directory removes the default model cache and old index files.
The saved SQLite index survives. After sync, clients need only the text
model and tokenizer for search. Run `task model:siglip2` to install the
complete pair.

To replay the [120-query study](siglip2-study.md) after installing SigLIP 2
and caching the [50 benchmark images](description-samples.md), run
`cargo test --release -p icatalog-engine --features descriptions --test semantic -- --ignored`.
The test uses a temporary catalogue, withholds filenames and originals from
inference, checks resumption and verifies unfiltered ranks, Balanced
retention, empty searches and multi-image queries. Add `--nocapture` after
`--ignored` for the additional probe results and ranking differences.
For the headless desktop workflow run
`cargo test --release -p icatalog-ui --features descriptions real_siglip2_indexes_then_searches_on_the_desktop -- --ignored`.

### Local image descriptions

The native prototype generates English descriptions on the CPU.
Use a standalone catalogue or the authoritative catalogue on the server.
Install the models you want to use. Each setup task verifies its own cache and
downloads missing files. Use the same directory override for setup and use.

| Model | Setup | Download | Cache | Override |
|---|---|---:|---|---|
| SmolVLM-500M-Instruct (default) | `task model:smolvlm` | 1.02 GB | `target/smolvlm` | `ICATALOG_SMOLVLM_DIR` |
| BLIP Base | `task model:blip` | 991 MB | `target/blip` | `ICATALOG_BLIP_DIR` |
| Florence-2 Base FT | `task model:florence2` | 465 MB | `target/florence2` | `ICATALOG_FLORENCE2_DIR` |

BLIP uses about 990 MB of temporary disk space to verify and read a private
weights copy. Florence-2 and SmolVLM verify their weights in memory. The
`descriptions` feature and `ui:descriptions` task enable all three captioners
and SigLIP 2 search.
Generation runs offline and uses only verified, oriented stored previews.

For model maintenance, edit [caption constants](../crates/icatalog-media/src/caption_model/constants.rs).
SmolVLM uses `SMOLVLM_PROMPT` inside a single chat turn. Florence-2 uses a
detailed caption prompt. BLIP starts with a decoder token and no text prefix.
All three models strip the openings in `CAPTION_PREFIXES`
before saving. Matching ignores case and stops at word boundaries. For
example, “In this image we can see a horse.” becomes “A horse.” Phrases
inside a caption stay intact. SmolVLM also shortens the openings listed in
`SMOLVLM_OPENINGS` and stops at a likely sentence break. The rule can miss
unusual punctuation or end early at abbreviations.
Bump the affected `MODEL_ID` pipeline suffix
when changing the prompt or cleanup rules. Run `task ui:descriptions`
to rebuild and restart the desktop automatically after editing constants.
Use **Regenerate description** to retry one image.

```sh
task model:smolvlm
task cli:previews -- photos.icatalog generate
task ui:descriptions -- photos.icatalog
```

Preview generation needs access to the originals. Skip that step if the
catalogue already has current previews. Each launch starts with
**SmolVLM-500M-Instruct** for captions. In **Settings → Descriptions**, you can choose
**BLIP Base** for faster batches or **Florence-2 Base FT** for detailed
captions. The choice applies across catalogues until you quit.
Select one image in Grid or List. If it has no
current description, click **Generate description** under the thumbnail in
Details. For an image with saved text, click **Regenerate description**
below the text to run the selected model again. The model may return the
same words. If the result is identical, iCatalog reports this and leaves
the saved record unchanged. A failed attempt keeps the previous description.

To process several images, select them and choose **Generate descriptions**
from the context menu. The same action is
available on a manual or Smart Collection. **Catalogue → Generate descriptions
for all images** works through the catalogue. Cancel stops between images.
Rerun the action to resume. The summary counts saved, current, unavailable
and changed items. Run Update for changed originals, then regenerate their
previews before trying again.

```sh
task cli:describe -- photos.icatalog generate --assets 1
task cli:describe -- photos.icatalog generate --assets 1,2,3 --model blip
task cli:describe -- photos.icatalog generate --assets 1,2,3 --model florence2
task cli:describe -- photos.icatalog generate --assets 1 --model florence2 --regenerate
task cli:describe -- photos.icatalog generate --collection 7 --model florence2
task cli:describe -- photos.icatalog generate --all --model florence2
task cli:run -- describe photos.icatalog show --id 1
task cli:run -- find photos.icatalog "green eyes"
task cli:run -- find photos.icatalog coffee --description-only
```

Choose one generation scope. Omitting `--model` selects SmolVLM. Each asset
keeps one generated description. A successful run with another model
replaces it. To resume a batch, select the same model again. Ordinary batches
skip current results from that model. Pass `--regenerate` to run it again for
the entire requested scope. Generation still requires a stored preview.
Saved text stays visible while the asset and its stored preview reference
match the description. Removing the preview hides the text but keeps the
record. The three models use pipeline v2, so ordinary generation refreshes
their v1 results in its scope.

The CLI prints progress on stderr. Each result
commits independently, so an interrupted command can resume. Selection
accepts up to 32,000 explicit IDs. Catalogue and Collection batches snapshot
up to one million identities within a 128 MiB budget.

All builds display **Generated description** directly below the thumbnail
in Details for a single selection. Hover over the text to see the model
that produced it. Ordinary search includes the saved text.
The CLI flag `--description-only` excludes path and
filename matches. Matching uses case-insensitive substrings. A description
can miss objects or invent details. Review the image before relying on it.
The imported caption is stored separately. Replicas receive descriptions
through normal catalogue pulls and need neither the model nor cached pixels
to search.

#### Measuring description quality and speed

After installing the models, run each benchmark separately on an idle
machine. Run the same commands on a CPU-only NAS with a native Rust toolchain
to collect comparison data. The packaged NAS binary lacks model support.

```sh
task benchmark:descriptions -- blip
task benchmark:descriptions -- florence2
task benchmark:descriptions
```

With no model argument the benchmark uses SmolVLM. For the nine-image
subset, use `task benchmark:descriptions -- --original` or append
`--original` after a model name.
The full run caches 50 [public-domain samples](description-samples.md) in
`target/description-images` (about 87 MiB). Allow several minutes for the
first download. The benchmark spaces Commons requests three seconds apart.
If the server rate limits a download, wait and rerun to reuse verified files.

The benchmark verifies image digests, assigns numeric filenames, creates a
temporary catalogue and removes its copies of the originals after preview
generation. It measures time to the first saved result including model
loading, total generation time and subsequent throughput. It reopens the
catalogue, searches for each preset term, prints all descriptions for review
and checks that rerunning generation performs zero writes. See the
[Mac comparison](description-comparison.md) for memory measurement, search
results and a review of the captions.

For feature checks, run `cargo test -p icatalog-ui --features descriptions description_tests`.
With the samples, SigLIP 2 and all three caption models installed, run
`cargo test --release -p icatalog-ui --features descriptions description_tests::real_ -- --ignored --test-threads=1`
to generate with each model, reopen the catalogue and search through the
headless desktop widgets.

## 4a. Driving the GUI

Clicking a star or category in Details keeps an unfinished keyword while the
same assets remain selected (D185). Add the keyword before changing selection
or making edits that could remove assets from a Smart Collection.

Right-click a folder in **Folders** to create or rename a subfolder. Select
files and choose **Move to Folder…** in Grid or List, or drag the selection
onto a source folder. Review the destination and item count before moving.
**Settings → Appearance → Protect originals** applies across catalogues on this
computer. The launch flag and environment lock protection on for the session.
Inspect pending operations from Folders and choose whether to recover or cancel.

Right-click an asset in Grid or List and choose **Refresh** (D144) to check its original and update the catalogue entry if needed. Refresh acts on the clicked asset even when several assets are selected. The status bar reports the result. Use Refresh on an editable standalone or server catalogue.

Use **Reveal in Finder** on macOS, **Reveal in Explorer** on Windows or
**Show in File Manager** on Linux to locate the clicked asset's original
(D145). Linux opens the containing folder if its file manager does not support
selecting the original. Read-only catalogues and replicas can use the action
when this computer can access the original.

Run `task ui:run` to open the native iCatalog Home screen with New, Open and recent catalogues (D135). Use `task ui:run -- <catalogue>` or `cargo run -p icatalog-ui -- <catalogue>` to open an existing catalogue directly.

Launching without a path creates no catalogue. The recent list stays on this
computer. **File → Close** returns to Home in the same window without writing
catalogue data. Finish pending work and resolve drafts before closing (D136).
If Sync cannot reopen the catalogue, dismiss the Sync dialog to copy an unsent
keyword, discard the draft or retry opening the catalogue (D211).

With a catalogue open, the native macOS and in-app menus use the same groups (D169).

| Menu | Actions |
|---|---|
| File | New…, Open…, Close. The in-app menu also includes Settings… |
| Catalogue | Import… picks a folder. Update rescans folders containing catalogued files without recursing. Last scan result reopens the summary. Preview generation and removal apply to the entire catalogue. The optional descriptions build also offers Index images for search and Generate descriptions for all images. |
| Server | Connect to Server… creates a local replica. Sync… works with the open catalogue. |
| View | Panels, Reset Layout |

On Home and in an open catalogue, hovering over status bar text keeps the
standard arrow cursor. You can still select and copy the text.

The left panel holds a source-rooted folder tree grouped under device headers such as "This Mac" or a volume/share name (D21), with collapsible device sections; clicking a device name lists every asset on that device, plus an "Unassigned" entry; the centre has a full-width toolbar with the grid/list switch on the left and the search box (indexed images, names, paths and generated descriptions, Enter or Search to apply, × to clear) on the right, above the thumbnails; selecting an asset shows its stored grid thumbnail, basic metadata (including the device and source it was imported from), EXIF and an **Annotations** section (rating 0–5, color category, keyword add/remove/clear) in the right panel. Each annotation click/save dispatches the `edit` command. The status bar shows non-scan command outcomes and the catalogue's file name at its right end (full path on hover). Import, Update, batch preview generation and description generation metrics appear in a dismissible card and can be reopened through Catalogue → Last scan result. A system alert announces completion when the window is in the background. Native desktop only; the wasm build is PLANNED.

About (D142) shows the installed version on Home and in an open catalogue. Use **iCatalog → About iCatalog** on macOS or **Help → About** on Windows/Linux. **Check for Updates** contacts GitHub only when clicked, compares published releases for the installed stable or prerelease channel, and offers a releases link for manual download. The request runs on a worker with a timeout and response-size limit; it does not install an update.

The **Folders** All and Unassigned buttons fill the sidebar content width (D42). Device headers and folder names fill the remaining width beside their disclosure arrows and indentation, including selection highlights and clickable space at the right edge. Long names truncate; hover to read the full name. Arrows retain their separate expand/collapse behavior. Long device/folder trees scroll within their own dock panel below All and Unassigned (D112). Collections scrolls independently in its separate dock panel; drag the divider to change their relative heights.

Selecting a folder shows assets in that folder and all its descendants in both grid and list (D43). Collapsed branches are included, and a folder with no direct assets can still show its descendants' assets. Search applies within the whole selected subtree. Expanding/collapsing a branch does not change the asset view or selection; selecting a child narrows the view to that child's subtree. All, Unassigned, devices and Collections keep their existing scopes. Browsing uses stored catalogue relationships and works without accessing original media.

In Grid or List, press **Space** with multiple assets selected to open a
preview carousel (D178). **Left** and **Right** move through the selection
in browser order and wrap at either end. **Escape** returns to the same
selection. See [Larger previews](sync-user-guide.md#larger-previews) for
zoom controls and missing previews.

In Grid or List, select one or more assets and press **Ctrl+1** through
**Ctrl+5** or **Cmd+1** through **Cmd+5** to give them that many stars
(D175). This works with Details hidden. Pressing the same shortcut again
keeps the rating. To clear it, focus a star in Details and press Delete.
Leave text fields and close menus or modal dialogs before using the shortcut.
If you have an unfinished keyword, add or clear it first.

Under **Details → Annotations → Keywords**, type a keyword and press
Enter in the field or click **Add** to apply it to every selected asset.
With one asset selected, click the bin beside a keyword to remove it from
that asset, or click **Clear all** to remove all its keywords.

Choose a color swatch in the **Category** group or in the **Category** submenu
of an item's right-click menu in Grid or List. Right-click a selected item to
edit the whole selection, or right-click an unselected item to edit it alone.
The selected category is named, and items with different categories
show Mixed. The slashed swatch at the start of the palette clears the entire
selection. Grid and List thumbnails show the assigned color, and hovering
over the marker shows its name. Choose
**Category** in a Smart Collection rule to match a named color or None.

The **Collections** section below the folder tree lists albums and opens a **New Collection…** modal (D26). Its name field receives focus; **Create** or Enter submits through the engine, and **Cancel**, Escape or a backdrop click dismisses it without saving. Empty names disable Create. While saving, the modal stays open with disabled controls; success closes it, and a failure preserves the name with an inline error for retry. Native Import/Update actions disable while the modal is open. Each collection is a single row filling the available sidebar width, including selection/drop highlights, with its catalogue-wide member count aligned at the right (D30); empty collections show 0. Long names truncate within the row; hover to read the full name. A plain click selects one collection; clicking it again clears the filter and returns to All, preserving the search text. Shift-click selects an inclusive range in displayed name order; Ctrl-click (or ⌘-click on macOS) toggles individual collections. Ctrl/⌘+Shift-click adds a range to the existing selection. With several collections selected, assets from any selected collection appear once and search narrows that combined view (D28). Membership is edited through drag-and-drop or the asset context menu below.

In the grid or list, Ctrl/⌘-click toggles assets, Shift-click selects a range, and dragging from empty space selects a rectangle. The mouse wheel scrolls while rectangle selection is active. Selected assets can be dragged together onto a manual Collection in the sidebar (D27). The target highlights while hovered; dropping adds membership and preserves the assets' folders and other collections. Escape or dropping elsewhere cancels. Right-click an asset for a **Collections** submenu (D29) with a checkbox for each manual Collection. The checkbox summarizes membership across the selected assets: checked for all, unchecked for none, indeterminate for some. Clicking unchecked adds all selected assets; clicking checked removes them; clicking indeterminate adds only the missing assets. Right-clicking an already selected asset preserves the selection; right-clicking an unselected asset targets that asset alone. Both gestures use the `collection` engine command on the same background worker as annotation edits. Drag/drop and menu writes disable while a command is running or the creation modal is open; errors appear in the status bar. Reopen the context menu to retry a failed membership read.

**Keyboard access to Collections.** In Grid or List, Tab to the photo and press
Shift+F10 or the Menu key. Use Up/Down to reach **Collections**, press Right to
enter the submenu, then use Up/Down and Space to toggle a manual Collection.
Escape dismisses the menu. Opening it on a selected photo keeps the group
selection. If removing the photo takes it out of the current view, focus moves
to the next photo, the previous photo at the end of the list, or the search
field when the view is empty. Assistive technology can also request the asset’s
context menu through AccessKit.

## 5. Debugging tricks

Thumbnail orientation (D31): import/update apply the asset's EXIF orientation, including mirror transforms, to stored JPEGs. Existing thumbnails with `orientation_applied = false` are oriented from `asset_meta.orientation` when displayed in the grid or details panel; originals can be offline and no re-import is required. Already oriented thumbnails are never transformed twice. Missing/invalid orientation leaves pixels unchanged. Asset dimensions remain the source dimensions. A changed file that loses EXIF clears stale extracted metadata during update, preserving user annotations.

- **Debug builds and breakpoints.** `cargo build`, `cargo run` and the default test profile keep full debug information for all workspace crates, including `ivc`. These builds remain unoptimised with debug assertions enabled. Third-party dependencies use line tables for source locations in backtraces. For a session that needs local variables or parameters inside a dependency, enable full debug information for that crate, for example `cargo --config 'profile.dev.package.egui.debug="full"' run -p icatalog-ui`. Cargo rebuilds the affected artifacts. [Cargo profile overrides](https://doc.rust-lang.org/cargo/reference/profiles.html#overrides)
- **VS Code (recommended):** install the CodeLLDB extension (`vadimcn.vscode-lldb`, recommended in `.vscode/extensions.json`). `.vscode/launch.json` (committed) provides: *Debug icatalog-ui (GUI)*, *Debug icatalog CLI (edit)*, *Debug engine tests*, *Debug edit integration tests* and *Attach to icatalog-ui*. Pick one, set a breakpoint (e.g. in `crates/icatalog-engine/src/commands/edit.rs`) and press F5. Edit the `args` in the config to point at your catalogue. `dbg!(x)` and `eprintln!` work as console-style output and appear in the Debug Console.
- **Terminal:** `rust-lldb target/debug/icatalog-ui -- catalogue.sqlite`, then `breakpoint set --file edit.rs --line <n>` (or by symbol), `run`, `bt`, `frame variable`. `rust-gdb` is the same for gdb users.
- **GUI workers (D23/D25/D122).** Import, Update, edits and Collection changes run on a background thread. Further edits and window close wait for completion. Debugger breakpoints may suspend all threads. Import and Update report progress and support cooperative cancellation. The browser loads up to 512 assets per page and draws visible rows. See [large-library browsing and scans](#large-library-browsing-and-scans-d122).
- **Panic backtraces.** Set `RUST_BACKTRACE=1` and inspect stderr. Rust's default panic hook runs before unwinding, even when the dispatch guard catches the panic and returns an error.
- **Logging:** nothing wires a logger yet, so there is no `RUST_LOG`; use `dbg!`/`eprintln!` or the debugger for now.
- **Legacy files:** the `ivc` crate has `examples/dump.rs` for inspecting `.ivc` files; check `ivc-file-research/AGENTS.md` for current usage. Format spec: `ivc-file-research/docs/ivc-format.md`; sample oracles: `ivc-file-research/crates/ivc/tests/samples.rs`.
- **Parallel agents.** Follow the [worker isolation and cleanup rules](agents.md#coordination-rules) for Cargo and Task.
- **Devlog:** `log/devlog.md` (local, gitignored) records a terse entry per task; read its "Still open" bullets when picking work.
- **Panics and errors.** Errors, panics and failed commits roll back the engine command's uncommitted SQL writes (D23). Earlier commits stand. Originals may already have moved, and journal cleanup can fail after commit. Inspect both paths and [check pending operations](#organise-originals-on-disk-d146) before retrying. Sync has its own [replacement policy](sync.md#download-backup-and-replacement-safety).

## 6. Definition of done

Before finishing a task (**Decided**):

- Gate commands from section 2 pass.
- Tests added: synthetic/round-trip for catalogue and sync; a regression test for every crash fix.
- No claim of sync, schema or wasm behaviour that is not built and tested; EXISTS vs PLANNED stays honest.
- Tree builds at every step; no `unwrap`/`expect`/`panic!`/`todo!`/`unsafe` in non-test code.
- Test images are public-domain, never personal photos.
- Update the relevant guides and reconcile roadmap status in the same change
  (D123). Follow the [instruction maintenance rule](../AGENTS.md#6-maintaining-instructions-and-docs)
  when deciding where a change belongs.
- Record checks, remaining work and the roadmap reconciliation in `log/devlog.md`.

### Testing changes across operations

Use these cases when a change touches the behaviour in the first column. Use a disposable catalogue and synthetic media. For timing-sensitive cases, keep the first view, token or replica open, perform the intervening change with a second connection or controller, then resume the first action. This makes the sequence repeatable without sleeps.

| When changing | Regression to exercise | Observable result |
|---|---|---|
| Asset deletion, import or sync identity | Leave an annotation edit on an offline replica. On the server, forget the source, reimport the same bytes and edit the new asset until its revision matches the old baseline. Sync the replica. | The new asset keeps its server annotation. The user can recover the old pending edit. |
| Interrupted uploads (D172) | Drop the reply after the server commits a rating, reopen the replica and undo the change. Retry with another pending edit. Repeat with a newly uploaded Collection deleted locally before retry. | The backup preserves the local state. Review the undo as a conflict and apply the local choice. Other edits survive. |
| Collection conversion (D231) | Change manual members after opening the rule editor. For a Smart Collection, switch which assets match while keeping the count unchanged. | Saving refuses the stale conversion. The rule draft remains available and the changed members or rules remain intact. |
| Absent Collections (D230) | Edit a Collection offline. Delete it on the server and reuse its numeric ID. Repeat with a new offline Collection whose member disappears. Change the backup membership between review and Apply. | Apply refuses a changed draft. With the original backup restored, accepting the absence preserves the draft in the backup and leaves the replacement untouched. |
| Staged sync recovery | Substitute a different local draft with the same catalogue ID and generation before recovery. Separately, finish a staged replacement in another session and start a new upload before the old session finishes. | The different draft stays in place. Stale completion cannot clear the new upload record. |
| Actions on a selected asset or source | Keep the selection or Rename dialog open while a second session deletes the row and creates a different one with the same numeric ID. Exercise each affected route, including Open Original, Open With and the application picker callback. | A stale action requests a new selection. The replacement source keeps its name and the launcher receives no path. Exercise the matching-identity success case too. |
| Reviewed operations and recovery | Inspect pending operation A. From another session finish A and stage B. Submit A's Recover or Cancel, even when B names the same paths. | The engine rejects the stale confirmation while holding the operation lock. B's journal and files survive both actions. |
| Move, rename, create or relink | Place the catalogue and its external preview store inside an imported root. Try moving the store or a containing folder, creating a folder at a missing asset's path, and relinking to an Unassigned asset through a case or Unicode alias on a filesystem that treats the names as equivalent. | The command refuses collisions before mutating files or catalogue rows. The original path stays available for restoration and the existing preview still opens. Record which filesystem semantics the test exercised. |
| Deleting catalogue entries with stored previews | Give two assets a shared embedded blob. Remove one owner, then the last. Inspect a newly produced sync snapshot as well as the live catalogue. | The surviving owner can still read the preview after the first removal. After the last removal the JPEG is absent from the embedded blob table and the new snapshot. External cache retention follows its separate storage policy. |
| Refreshing a view or saving shared settings | Type a keyword without submitting it and exercise both successful and failed Refresh. Separately, load settings in two controllers, enable Protect originals in one, change the theme in the older one, then reopen settings. | The draft survives or Refresh is guarded. The next launch sees both explicit preference changes. |

Two existing tests illustrate the pattern. `confirmed_delete_refuses_reused_collection_id` replaces a selected Collection before confirming deletion. `resolver_list_is_paginated_and_stale_session_ids_are_rejected` submits an obsolete sync session ID. [Collection tests](../crates/icatalog-engine/tests/collections.rs) · [Sync tests](../crates/icatalog-sync/tests/sync.rs)

When reviewing, name the scenario and the assertion that would fail on the faulty implementation. Distinguish an observed result from a code trace or a platform case that still needs a run.

## 7. Repo caveats

The repo is under git with a root `.gitignore` covering `target/`, `log/`, `*.sqlite` and `*.icatalog` (in addition to `ivc-file-research/samples/.gitignore`). `log/devlog.md` (local, gitignored) records a terse entry per task.

Use `.icatalog` for new catalogue filenames (D89). On the [desktop](#4a-driving-the-gui),
New creates a catalogue at the selected path, Open validates an existing one
and Connect proposes `Library.icatalog`. The CLI accepts explicit filenames without changing their
suffix; existing `.sqlite` catalogues remain valid. Every existing file is
checked for the initialized iCatalog schema and identity before any migration
can write to it. Linux desktop packages and the macOS bundle associate
`.icatalog` with the native app. Finder launches and running-app open events
open verified existing catalogues; a busy command or unsaved dialog/draft
leaves the current catalogue in place and reports a retryable message (D97).
Windows ZIPs include `associate.ps1` for optional per-user registration.

## 8. Release builds and packages (D34, D133)

### GitHub Actions triggers (D228)

Branch pushes do not start builds. Pull requests still run UI and NAS
checks when opened, reopened or updated. For manual runs, go to **Actions**,
choose a workflow, select **Run workflow** and pick `main` or another branch
containing the workflow. The workflow must also exist on the default branch.

| Action | Result |
|---|---|
| **UI checks** | Workspace checks on Windows, macOS and Linux, Linux screenshots and Windows ZIP associations |
| **NAS static CLI** | Both musl targets, archive and service tests, Docker and Compose |
| **NAS container** | Standalone Docker and Compose checks for both architectures |
| **Release builds** with a blank tag | Full hosted test and packaging matrix for the selected commit, with workflow artifacts only |
| **Create draft release** with a new tag | Set the binary versions on the selected branch, tag the result, create a draft, run the full matrix and attach the packages |
| **Release builds** with an existing draft tag | Build and check the tagged source and attach packages to that draft |
| Publish a prerelease (preprod) or stable release (prod) | Automatically check and rebuild the released commit without modifying public downloads |

In [Create draft release](https://github.com/calligrumpy/iCatalog-app/actions/workflows/draft.yml),
choose a branch and enter a new tag such as `vX.Y.Z-alpha.N`. When
the version changes, the workflow commits both binary manifests and
`Cargo.lock` to that branch. It rejects unrelated lockfile changes. If the
versions already match, it reuses the selected commit (D229).

The workflow checks the branch tip and pushes the branch and new tag
atomically. Branch rules must allow the version commit. If the branch has
advanced, review the new tip and start a fresh run. Re-running an old build
uses the original commit. The workflow generates editable draft notes and
marks suffixed versions as prereleases. Pull the version commit before
continuing local development on the release branch.

**If a draft build stops**, check which steps completed before retrying.

- If the tag exists but the draft is missing, create a draft for that tag in
  Releases and run [Release builds](https://github.com/calligrumpy/iCatalog-app/actions/workflows/release.yml)
  with the existing tag.
- If the **draft** job succeeded and the annotations confirm that GitHub
  could not assign a runner, choose **Re-run failed jobs** on the same run.
  This keeps the draft, tag and successful jobs. Upload waits for all required checks.

To retry a single cancelled job from the CLI, use the database IDs from
GitHub CLI. The number in a job's browser URL can differ from its database ID.

1. Find the run with `gh run list --workflow draft.yml --json databaseId,headBranch,createdAt,conclusion`.
2. Substitute its `databaseId` for `<run-id>` in `gh run view <run-id> --json jobs --jq '.jobs[] | {name, databaseId, conclusion}'`.
3. Use the cancelled job's `databaseId` for `<job-id>` in `gh run rerun <run-id> --job <job-id>`.

[GitHub does not trigger Actions when saving a draft](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#release).
The project workflow calls the build directly. Drafts saved in the Releases
editor need an existing Git tag and a manual **Release builds** run.

Review the notes and verify the downloads. Run `task release:publish -- <tag>`
from the current checkout to check all ten packages and the checksum manifest
against GitHub's recorded digests and publish the existing draft by ID.
Add `--check` to verify only. Publication triggers a separate read-only run.
Use the local task with your GitHub account or the GitHub UI because
[GitHub suppresses release events from the built-in workflow token](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow).
See `.codex/skills/icatalog-publish/SKILL.md` for the complete procedure.

To recover an existing release after fixing the workflow or packaging, push the fix, select **Actions → Release builds → Run workflow** on `main`, enter the existing tag and explicitly select `recovery`. Recovery permits upload to published releases and replacement of same-named assets; use it only when that replacement is intended. The workflow checks the tag and pins application source to its resolved commit. Build and install jobs take `packaging/` and `Taskfile.yml` from the dispatched workflow revision but preserve `packaging/icons/` when the tag contains the SVG. For older tags without artwork, the Linux launcher uses the workflow revision’s icon. There is no need to move the tag or delete the release. **Re-run failed jobs** on the original run uses its original workflow and cannot pick up the setup fix.

If creating a tag outside **Create draft release**, first set the versions in both `crates/icatalog-cli/Cargo.toml` and `crates/icatalog-ui/Cargo.toml` to the release version and update `Cargo.lock`. Tags must be `vX.Y.Z` or `X.Y.Z`, optionally with a prerelease suffix (e.g. `v0.2.0-rc.1`); build metadata (`+...`) is not supported. Windows MSI prereleases use `alpha.N`, `beta.N` or `rc.N`, with N from 1 to 199. The MSI numeric version maps X.Y.Z to X.Y.(1000×Z+999), alpha.N to X.Y.(1000×Z+N), beta.N to X.Y.(1000×Z+200+N), and rc.N to X.Y.(1000×Z+400+N). X and Y must be at most 255 and Z at most 64. This ordering lets stable upgrade an RC and blocks an older RC from replacing stable. Mismatches and unsupported MSI versions fail before packaging. Other crates can retain their own versions.

| Platform | Rust target | Release asset |
|---|---|---|
| Windows 64-bit | `x86_64-pc-windows-msvc` | `icatalog-<version>-windows-x64.zip`, `icatalog-<version>-windows-x64.msi` |
| Windows ARM64 | `aarch64-pc-windows-msvc` | `icatalog-<version>-windows-arm64.zip`, `icatalog-<version>-windows-arm64.msi` |
| macOS ARM64 | `aarch64-apple-darwin` | `icatalog-<version>-macos-arm64.tar.gz` |
| Debian 12+ x86-64 | `x86_64-unknown-linux-gnu` | `icatalog-<version>-linux-amd64.deb` |
| Fedora x86-64 | `x86_64-unknown-linux-gnu` | `icatalog-<version>-linux-x86_64.rpm` |
| Arch x86-64 | `x86_64-unknown-linux-gnu` | `icatalog-<version>-linux-x86_64.pkg.tar.zst` |

Both binaries and the Craft, Heifer and UI-font licence notices are included. The Windows MSI is the recommended download: run the self-contained package for your architecture. WiX embeds its cabinet in the MSI, and the release test installs a copy isolated from the build directory so a missing cabinet cannot pass unnoticed. It installs for the current user without administrator rights under `%LOCALAPPDATA%\Programs\iCatalog`, adds a Start menu entry, and registers `.icatalog` for Open with and Default apps without changing the user's chosen default. Windows Installer handles upgrades and uninstall. The ZIP remains a portable option with `icatalog.exe`, `icatalog-ui.exe`, `associate.ps1` and `README.txt`; the release build statically links the MSVC runtime. After extracting the ZIP to a permanent folder, run `powershell -NoProfile -File .\associate.ps1 Register` there, then choose iCatalog in Settings → Apps → Default apps or Open with. Run `powershell -NoProfile -File .\associate.ps1 Unregister` before moving/removing the folder. MSI and ZIP registrations have distinct identities, so either can be removed independently. The macOS archive contains `iCatalog.app` and the standalone `icatalog` CLI; move the app to Applications, then select it in Finder's Open with if needed. The app is ad-hoc signed for Apple Silicon execution, without Developer ID signing or notarization. Windows publisher signing is not configured. There is no macOS Intel or universal artifact.

Linux builds on Ubuntu 22.04 (glibc 2.35 baseline). [FPM 1.17.0](https://fpm.readthedocs.io/en/v1.17.0/cli-reference.html) packages the same binaries in all three native formats, including runtime dependencies and an applications-menu launcher. Packages install `/usr/bin/icatalog`, `/usr/bin/icatalog-ui` and `/usr/share/applications/icatalog.desktop`. Arch constraints must contain no spaces (`glibc>=2.35`); a post-package `.PKGINFO` check rejects malformed dependencies and a missing glibc minimum. Debian/RPM prerelease versions use `~` in place of `-`; Arch uses `_`. Files retain the Cargo version in their names. Install with `sudo apt install ./<asset>.deb`, `sudo dnf install ./<asset>.rpm` or `sudo pacman -U ./<asset>.pkg.tar.zst`.

The build matrix uses native [GitHub-hosted runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners): `windows-2022`, `windows-11-arm`, `macos-15` (ARM64), and `ubuntu-22.04`. Hosted jobs install the [Task 3.53.1 release binary](https://github.com/go-task/task/releases/tag/v3.53.1) for their runner architecture and verify its pinned SHA-256 checksum. Tagged release builds install Task after applying the workflow revision's packaging overlay. Windows jobs also install the pinned WiX 5.0.2 tool to build native x64/ARM64 MSIs. Each job runs catalogue migrations, media decoders, engine commands, CLI/packaging and the complete sync/authentication/recovery tests on its native target, including both Windows architectures. Extracted Windows/macOS archives must create and reopen a synthetic catalogue, include their association metadata/helper, and the macOS executable must contain only ARM64. The Windows release jobs silently install/uninstall the MSI on disposable runners and verify the installed CLI, Start menu entry, file registration and cleanup; they do not launch the graphical app. The Windows UI workflow runs the ZIP helper against the disposable runner's user registry and checks its scoped cleanup. Disposable Debian 12, Fedora 43 and current Arch containers install the packages with dependency resolution, check ELF dependencies for both binaries, and create/reopen a catalogue with the installed CLI. `task ui:smoke` covers Finder delivery on a logged-in Mac.

Normal draft uploads require successful UI, desktop build, Linux install and NAS jobs, including Docker and Compose. Explicit recovery retains the historical desktop, install and NAS packaging checks and omits the newer UI and container checks. The upload job gets `contents: write`, generates `SHA256SUMS` and attaches all ten packages plus checksums (eight desktop packages and two CLI-only NAS archives). Normal uploads do not overwrite assets; explicit recovery enables replacement. The upload rechecks draft status immediately before uploading, though GitHub does not make that check and the upload atomic. Builds retain workflow artifacts for 14 days. Build jobs have read-only repository permissions and require no signing secrets.

For release verification, check that the draft contains exactly the ten
expected packages and `SHA256SUMS`. Compare the downloaded files with the
manifest and run `task release:publish -- <tag> --check` to verify it against
GitHub's recorded digests. The [Release builds history](https://github.com/calligrumpy/iCatalog-app/actions/workflows/release.yml)
shows package builds, installation checks and uploads for each run.

Local packaging uses the same tasks as the workflow:

```sh
task release:build -- --target aarch64-apple-darwin
task release:package -- aarch64-apple-darwin
task release:test
```

Use the matching target on Windows/Linux. Windows needs PowerShell (`pwsh`), .NET and WiX 5.0.2 (`dotnet tool install --global wix --version 5.0.2`); set `$env:RUSTFLAGS='-C target-feature=+crt-static'` before the Windows build to match CI. Desktop Linux needs the existing UI development libraries plus Ruby/FPM 1.17.0, `rpm`, `bsdtar` (`libarchive-tools` on Ubuntu) and `zstd`; the workflow records the exact install commands. Packaging reads `target/<triple>/release` and writes `target/release-assets`. `ICATALOG_RELEASE_BINARY_DIR` and `ICATALOG_RELEASE_OUTPUT_DIR` override those directories for artifact tests or inspection. Desktop packaging requires both executables; NAS packaging requires only the CLI. Both perform no downloads and clean their temporary staging directories.

Hosted recovery has passed all four desktop builds, all three Linux
installation checks and the final upload. See [the release history](https://github.com/calligrumpy/iCatalog-app/releases)
for published assets. Section 8a covers the NAS archives and section 8b
covers container packaging.

### Updating the desktop icon (D234)

1. Edit [`app-icon.vectorcraft`](../packaging/icons/app-icon.vectorcraft). Export
   the square artboard to [`app-icon.svg`](../packaging/icons/app-icon.svg)
   with text converted to paths. The app uses that SVG directly. Home draws it
   at 40 points beside the iCatalog title and hides it when space is tight.
2. Build normally (D235). Cargo regenerates the Dock PNG or Windows executable
   resource when the SVG changes. `task ui:watch` also picks up SVG exports.
   Keep the two source files in version control. Generated icons stay in Cargo's
   build directory.
3. Run `task ui:visual` and inspect the Home screenshots before updating
   baselines. Run `task release:test` for the host packaging checks.

On each desktop platform, `task release:build -- --target <triple>` automatically
runs `task ui:icons` for the same target. The helper checks that the release
executable embeds the SVG, then stages the artwork and executable checksum
in `release/icons/`. Packaging rejects a changed SVG or a replaced executable.
After a new export, rerun the complete release build before packaging.

On macOS the helper uses Apple's `iconutil` to unpack the generated ICNS
and check all ten sizes in a fresh directory. The MSI and Windows
executable use the same seven ICO sizes. Windows builds need the SDK resource
compiler. Linux installs the SVG as `/usr/share/icons/hicolor/scalable/apps/icatalog.svg`.

## 8a. Static NAS CLI builds (D58)

The CLI-only NAS targets are `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. Build on a native Linux host of the same architecture; macOS, Windows and cross-architecture invocations return an actionable error. On Ubuntu install `musl-tools` and `binutils`, then the matching Rust target. For x86-64:

```sh
sudo apt-get install musl-tools binutils
rustup target add x86_64-unknown-linux-musl
task nas:build -- x86_64-unknown-linux-musl
task release:package -- x86_64-unknown-linux-musl
task nas:test -- x86_64-unknown-linux-musl
```

On ARM64 Linux replace the triple with `aarch64-unknown-linux-musl`. `nas:build` uses the locked release CLI dependency graph, sets target-specific `musl-gcc` C compiler/linker settings for bundled SQLite, and explicitly enables the static C runtime ([Rust linkage reference](https://doc.rust-lang.org/stable/reference/linkage.html#static-and-dynamic-c-runtimes)). It also passes the GNU linker's `--no-dynamic-linker` option: older musl-gcc specs can otherwise retain an interpreter request in static PIE executables, even with no shared-library dependencies ([GNU ld options](https://sourceware.org/binutils/docs/ld/Options.html)). No GUI libraries, system SQLite, FPM or container runtime are needed. The ELF check rejects wrong architectures, non-executables, dynamic interpreters and shared-library dependencies. `nas:test` runs the catalogue migration, media, engine, CLI integration/packaging and sync/authentication/TLS suites for that release target, then extracts the archive, repeats ELF verification and creates/reopens a synthetic catalogue with the packaged CLI.

Archives are `target/release-assets/icatalog-<version>-<triple>.tar.gz`, containing the executable `icatalog` and the `licenses/craft-libs/`, `licenses/heifer/` and `licenses/ui-fonts/` notices. Extract on the matching NAS architecture, place it on PATH and follow [the sync setup guide](sync-user-guide.md). NAS firmware must support running Linux executables for that CPU; a non-root systemd unit and optional HTTPS drop-in are supplied with [explicit installation and upgrade instructions](nas-service.md) (D100). No automatic installer is run.

`.github/workflows/nas.yml` runs both native targets on [GitHub-hosted Linux runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) (`ubuntu-24.04`, `ubuntu-24.04-arm`) for PRs and manual dispatch, retaining checked archives as workflow artifacts. The release workflow calls the same workflow with its pinned application commit and, for manually specified tags, the selected tooling revision; draft upload waits for both NAS jobs. Local verification passed native ARM64 builds/tests and an x86-64 cross-build with emulated CLI/archive tests. The latter skipped two native-host/compiler fixture tests already covered on ARM64; native x86-64 and ARM64 build, static ELF, archive and extracted-CLI checks subsequently passed in [hosted run 43113311921](https://github.com/calligrumpy/iCatalog-app/actions/runs/43113311921) at `a26a708` on 2026-11-11. Both archives were uploaded as workflow artifacts; both NAS archives were published in [v0.2.0](https://github.com/calligrumpy/iCatalog-app/releases/tag/v0.2.0).

## 8b. NAS Docker/Compose packaging (D60)

`task docker:build -- <musl-triple> [image]` validates and packages an existing
static CLI into a non-root scratch image. `task docker:test -- [image]` runs the
ignored real-container regression with generated media and disposable data.
`ICATALOG_CONTAINER_ENGINE=podman` selects Podman for the container test.
For Compose stop/down/up and persistence checks, use the Docker CLI with
Compose v2 and set `ICATALOG_TEST_COMPOSE=1`. This also exercises the secure
override with copied client credentials across service replacement. The normal workspace
gate includes fast build-input regressions without requiring a container engine.

On PRs, manual NAS runs and normal release builds, each NAS job uses its checked static CLI for the
Docker image and Compose lifecycle tests. For a standalone run, manually dispatch
`docker.yml` to build and test both architectures. These workflows build images
locally on the runners. Native Docker
runtime and Compose up/stop/down/replacement checks passed on both architectures
in [hosted run 43113311871](https://github.com/calligrumpy/iCatalog-app/actions/runs/43113311871)
at `a26a708` on 2026-11-11. Earlier local runtime verification passed native ARM64
and emulated x86-64 applications, plus official Compose v2 against Podman's Docker
API, using Linux-local fixture storage.
Read [NAS Docker setup](nas-docker.md) for prerequisites,
ownership, mounts, explicit init/import, desktop connection and upgrades.

## 9. Open questions

- Final CLI argument syntax.
- Samples corpus: resolved (CC0, committed; `ivc-file-research/samples/fetch.sh` is an optional re-fetch/verifier; see `docs/decisions.md` D9).

## Scale validation

`task test:scale` generates 10,000 unique 8×8 PNGs across 100 folders, imports thumbnails, browses/searches, edits annotations, rescans unchanged and added/changed/missing files, reopens the catalogue and checks SQLite integrity. The separate sync case transfers 10,000 assets with 1 KiB synthetic thumbnail blobs and checks a small annotation upload, a 90% or greater reduction in download bytes versus full transfer for a single rating change, and idle sync. These are functional scale checks, not representative RAW/photo decode benchmarks. The normal UI tests also render a headless grid over 10,000 rows and assert that fewer than 100 thumbnails are requested in a 900×600 viewport.

On Apple Silicon over loopback, the D162 single-rating test downloaded 147,854
bytes, including the manifest, compared with 15,773,696 bytes for a full pull.
That is 99.1% fewer bytes. The measured end-to-end times were 2.68 s
incremental and 1.22 s full. These times cover a synthetic catalogue on a
local link and leave NAS and network performance to be measured separately.

## List view

Desktop text (D33/D119): normal-width Inter body/buttons/grid captions and List metadata use 12 pt, small text 10.5 pt, Inter semibold headings 15 pt and JetBrains Mono monospace 12 pt, following PhotoCraft's Pro desktop theme. No expanded display face or special tracking. Both themes retain strong text/selection contrast, hinted glyphs and disabled fractional variants. egui fonts remain as glyph fallbacks; theme-specific atlas gamma is retained. Font provenance and checksums are in `licenses/ui-fonts/README.md`; OFL notices ship in desktop/NAS/container packages. eframe supplies native monitor scaling; the app does not override pixels per point. Headless tests cover both themes at 1×/1.5×/2× and check row/caption bounds and contrast. List rows retain 136 logical points vertically and a minimum 840-point content width before horizontal scrolling.

List displays each asset as a thumbnail row with three columns: filename, rating, captured/modified dates and file size; document type, camera, lens and focal length; dimensions, colour model and ICC profile description (D32). Modified dates display in the system's local time zone; capture dates retain their stored local time. Both use regional date/time formatting (D53). Unavailable values show an em dash, and truncated values have tooltips. List uses the browsing width; **Details** opens the existing inspector for editing. Narrow windows scroll horizontally with a visible scrollbar. Selection, rectangle selection, collection drag/drop and context actions work across the row.

Import and Update capture colour/profile data for supported images. Run **Catalogue → Update** (or `task cli:run -- update my.sqlite`) to fill these fields in an older catalogue. An unchanged asset keeps its identity; Update rebuilds thumbnails from older generator versions (D105), otherwise retaining their bytes. Lost profiles clear on changed files; RAW preview colour is not used as RAW source metadata. Browsing itself reads stored metadata and works with offline originals.

Details inspector and app dialogs (D47): `spacing.rs` applies local layout settings without changing the sidebar or grid/List browsing density. The inspector adds a 6-point inset, 8-point row gaps, extra section separation, wrapping annotation controls and vertical scrolling. App dialogs use 12-point inner margins, 8-point vertical/12-point horizontal item gaps and 8×4-point button padding; Smart rule grids use 16-point column/4-point row gaps (D57) to fit 800×600. Rename and Edit Rules show Name beside the input, aligned with the rule columns in Edit Rules; New Collection keeps its stacked Name layout. Native file/folder pickers keep OS spacing. Real-widget checks cover both themes at 1×/1.5×/2×, a short inspector with scrolled keyword editing, Smart rule columns/actions and long sync diagnostics. Screenshot baselines include metadata and a scrolled light inspector.

Edit Rules (D48) uses the reusable `fieldset::show` component for the instructions and ten rule fields, with a Rules legend and an accessible Group. Name, preview and action buttons remain outside. Editor content is 464 logical points wide so fieldset padding preserves input widths/alignment; all fields/actions fit 800×600. Creation and Rename layouts are unchanged. Headless checks cover group membership, alignment and bounds in both themes/scales; visual checks include a light editor.

Collections panel (D112): the scroll area fills its independently resizable dock panel below New Collection. There is no standalone asset-total footer or 180-point list cap; per-Collection member counts remain. Headless checks cover rows near the bottom of short/tall windows and scrolling/selecting later Collections; screenshots include an expanded populated list.

App dialog close controls (D50): `dialog::header` adds a 24-point X at the top right of collection creation/rename/rule editing and Connect/Sync. Close dialog is its accessible name/tooltip. Clicking discards drafts via the existing Cancel/Close path; pending saves/transfers disable it. Headless checks cover placement, activation, draft/result/error dismissal, reopening and blocked workers. Native file/folder pickers keep system controls.

Inspector paths (D51): the shared `middle_ellipsis::label` component keeps paths on one line, retaining both ends with … in the middle when the measured text exceeds the available width. Short paths remain complete. Hover shows the full value and screen readers receive the full label. Tests cover narrow/empty layouts, Unix/Windows/Unicode strings, both themes at 1×/1.5×/2× and the real Grid/List inspector with its tooltip; screenshots cover long paths in both themes. No command or Taskfile change.

File sizes (D52): Details and List use the shared `formatting::file_size` helper, displaying B below 1024 and one decimal place with KiB/MiB/GiB and larger binary units (for example, 1572864 bytes becomes 1.5 MiB). Missing/invalid sizes display — and a known empty file displays 0 B. Unit tests cover boundaries through EiB and hostile values; inspector checks cover both themes at 1×/1.5×/2×. Stored byte counts, CLI output and Taskfile commands are unchanged.

Exposure display (D55): Details uses shared `formatting::exposure_time` beneath Lens. Fractional seconds are trimmed to two decimal places to match the owner's example (0.16666666666666666s → 0.16s). Below 0.01s, retain two significant digits (0.004s remains 0.004s); remove redundant trailing zeros. Nonfinite/nonpositive values display —. Unit checks cover long fractions, short/long exposures and extreme floats; real-widget checks verify the complete exposure line in both themes at 1×/1.5×/2× and unchanged stored precision. Stored metadata, CLI output and Taskfile commands are unchanged.

Regional dates (D53/D54): shared `dates::DateFormatter` formats Modified and Captured in Details/List as numeric dates with padded day/month, four-digit years and an at separator: 06/10/2026 at 22:30:05 in Britain, or 10/06/2026 at 10:30:05 PM with US/12-hour settings. macOS uses Foundation's current locale with a localized ddMMyyyy date template and medium time style, preserving regional/calendar/12/24-hour preferences. Windows normalizes the numeric fields of its user short-date pattern and retains the native long-time formatter. Linux reads LC_ALL, LC_TIME, then LANG (including encoding suffixes) and uses Chrono's matching locale data and the system local zone, normalizing date fields to padded numeric day/month and full year while preserving regional order/separators. Unknown Linux locale identifiers use POSIX formatting; unavailable native formatters fall back to ISO text with an explicit UTC suffix for Modified. Invalid/missing values show —. Captured is parsed as a camera-local wall-clock value and is never shifted to the viewer's time zone; Modified is an epoch instant and is shifted, including DST. Display caching is bounded to 512 entries and expires after 30 seconds of use. Stored dates, sorting/filtering and CLI output are unchanged.

Headless date checks cover British/American/German date order and clocks, time-zone/date rollover, daylight-saving capture gaps, malformed/extreme input, cache bounds/expiry and real Grid/List display. macOS tests compare against the current native formatter and exercise native regions and London DST. Screenshot fixtures explicitly inject British locale/UTC offset so host region/time-zone changes cannot rewrite baselines. Native Windows/Linux runtime checks still require those platforms; the wasm target remains uninstalled and no wasm status is claimed. Existing Taskfile commands/gates are unchanged.

## Automated UI checks

- `task ui:test`: headless interaction tests against the real eframe App using `egui_kittest` 0.37. Included in `task ci` through the workspace test suite. Exercises folder selection, search/Enter/clear, grid selection, rating/category/keyword edits and reopened database state, disabled controls during a blocked write, failed-edit recovery, collection modal submission/cancellation/input blocking/error retry, membership/filtering/reopen and failed-write recovery, drag/drop and context-menu targeting/cancellation/busy/error behaviour, collection Shift ranges and Ctrl/⌘ toggles with combined search in grid/list, and scrolling through 10,000 assets with bounded thumbnail caching.
- `task ui:visual`: GPU-backed screenshot comparisons for grid, selected details, list, an 800×600 narrow window and populated collections, the New Collection modal, a collection context menu, an active drop target and multiple selected collections. Baselines live in `crates/icatalog-ui/tests/snapshots/`. Theme (dark), fonts (embedded Inter/JetBrains Mono with egui fallbacks), scale (1), operating-system conventions and fixtures are fixed, with additional List baselines for light theme and 2× Retina rendering (D33). No native window is needed, but a graphics adapter or software Vulkan renderer is required. These tests are opt-in locally; the PR workflow runs them with Mesa on Linux.
- `task ui:visual:update`: deliberately regenerates baselines. Inspect every changed PNG before committing; do not use update mode to make CI green. Missing/different baselines fail normal comparisons and produce `.new.png`/`.diff.png` evidence. Generated comparison/backup images are gitignored. Initial baselines were inspected on macOS. Earlier Linux CI evidence for `catalogue-narrow` and `catalogue-collection-counts` showed thumbnail rounding of at most 2/255, so those snapshots use weighted squared YIQ tolerance 1.0 on Linux (D24). The [2026-11-11 hosted failure](https://github.com/calligrumpy/iCatalog-app/actions/runs/43104237092) exposed six more snapshots with only isolated thumbnail/glyph differences of at most 2/255 per channel. D96 gives three of them Linux tolerance 1.0 and the other three 3.0, as measured from the uploaded `.new.png` and `.diff.png` artifacts. D121 extends Linux tolerance 3.0 to List metadata/narrow/light, sync-conflict and light preview after the same measured two-channel-level rounding in run 46077916213. D129 applies Linux-only 1.0 to twelve additional affected snapshots and 3.0 to List retina, based on the same maximum two-channel-level differences in hosted run 46971395371. D227 sets Linux tolerances for the unavailable preview (dark 3.0, light 1.5) and dark preview removal dialog (1.0) using [run 51571037366](https://github.com/calligrumpy/iCatalog-app/actions/runs/51571037366). Other snapshots/platforms retain 0.6 and no failing pixels are allowed. D96 did not replace baselines; D112 deliberately updates them for the reviewed dockable layout. [Hosted validation passed](https://github.com/calligrumpy/iCatalog-app/actions/runs/43106450737).
- `task ui:smoke`: opt-in native macOS test. Copies the actual binary into a temporary app bundle with a unique executable name and bundle identifier, so System Events cannot confuse it with an already running iCatalog. It uses generated BMPs and a temporary catalogue, checks that the application menu is named **iCatalog**, invokes Catalogue → Update, verifies the new asset in SQLite, generates previews for both assets, cancels the removal confirmation, opens/cancels Import's native folder picker with Escape, and exits using Command-Q. The catalogue is reopened to verify persistence. The Rust driver guards its PID target, waits for foreground/menu readiness, opens each menu before choosing its actions, and retries Escape until the picker dismisses (including its opening animation). It polls observable state with deadlines and terminates only its own child processes on failure. Diagnostics: `target/ui-smoke/native-stderr.log` and `target/ui-smoke/native-automation.log`; automation timeouts include the last completed stage.

Native prerequisites: a logged-in graphical macOS session; Accessibility permission for the runner/terminal app under System Settings → Privacy & Security → Accessibility, and permission to control System Events under Automation when prompted. Missing permission fails with the OS diagnostic rather than skipping. The test brings its temporary window to the front, so run it on an idle/dedicated desktop. It does not test choosing a directory through the picker, every platform's dialogs, or closing during an active import.

`.github/workflows/ui.yml` runs the full gate on Windows x64, macOS ARM64 and Linux x64 on PRs, manual runs and normal release builds. Linux also runs screenshot comparisons, uploading image differences on failure. The Windows gate covers the sync hard-link and archive regressions through `task ci` and checks the ZIP file-association helper in a PowerShell step. The Windows and macOS full gates passed in [hosted run 49129955386](https://github.com/calligrumpy/iCatalog-app/actions/runs/49129955386) on 2026-12-13. `.github/workflows/ui-native.yml` is manually dispatched on a dedicated self-hosted Mac labelled `ui` with Rust/Task installed and desktop permissions pre-authorized; its hosted execution remains unverified. The self-hosted job is not triggered automatically for untrusted PR code.

UI and NAS jobs restore compiled Rust dependencies from a cache keyed by the
runner, Rust toolchain and Cargo inputs. NAS keys also cover the target and native
build script. Successful standalone UI and NAS dispatches on `main` populate the caches. A new commit to a PR
cancels that PR’s superseded UI and NAS runs. The full platform matrix applies
to every PR.

For a hosted timing comparison, record the duration from workflow start to the
last completed check, the sum of job durations and the cache size and restore
time. Compare a successful cold run with a cache hit at the same source revision.

All images are generated checkerboards; no personal catalogues/photos or third-party image assets are used. UI controls carry accessibility names so tests locate widgets by meaning, not hard-coded screen coordinates (the scroll test only positions the pointer within the centre viewport).

### Desktop sync controls and recovery (D46/D99)

If you have no local catalogue, follow the [CLI clone steps](sync-user-guide.md#3-clone-a-local-catalogue-on-each-client).
With an editable catalogue open, use **Server → Connect to Server…** to clone
to a different, unused filename. Home has no active Connect action. To sync
an existing replica, open it with `task ui:run -- local.icatalog` and choose
**Server → Sync… → Sync now**.

Desktop operations use the L3 command registry and run off-thread; no CLI sync/restart is needed. Catalogue-ID-bound versioned `.sync.toml` settings remember the server URL and opt-in check-on-open flag. Token/CA file paths are optional under `remember_security_files`, while token contents are never persisted. Legacy `.sync-url` files migrate with check-on-open and security-path remembering disabled. At open, the app first checks the companion journal for interrupted recovery/conflicts; those states open read-only without restarting the transfer. For `snapshot_ready`, **Resume interrupted sync** verifies/reuses the staged download; `retry`/`applied` offer **Sync now**, and `applying` offers **Apply saved choices and sync**. If no local recovery is pending, check-on-open runs for tracked replicas, then offers Sync now or Browse read-only when sync is needed. A durable required marker prevents editing until a successful conflict-free sync. Read-only mode gates edits while retaining sync and recovery actions; the user's browsing choice is not a saved preference.

The conflict view pages results and shows readable asset/Collection names, stable keys, differing local/server values, and shared values that match. The CLI and desktop shorten long values and preview at most five set items. `sync-resolve --action list` returns recovery status, session ID, total conflicts and bounded records. CLI requests use zero-based pages and default to 50 records per page (range 1–200). Displayed page numbers start at one. `show`, `choose` and `apply` require `--session-id`; later `list` pages may use it too. Use the ID returned by the most recent `choose` for subsequent actions (D184). Choose Local or Server for each differing field, or Combined for keyword and member sets. If local membership includes a removed asset, choose server membership. [Compare complete records before choosing](sync-user-guide.md#if-sync-reports-conflict-keys-and-a-backup). Use `--action apply --url …` with any required security files to apply choices transactionally and retry sync.

`sync-resolve --action recover` explicitly resumes a verified `snapshot_ready` stage without network I/O. For `retry`/`applied`, run ordinary `sync`; for `applying`, repeat `apply` with the session ID. For a server-deleted asset, review the draft and recovery backup, then choose Accept server deletion (`--field existence --choice server` in the CLI) and apply. The backup retains the offline annotations. For a [conflicting Collection absent from the server](sync-user-guide.md#if-a-conflicting-collection-is-absent-from-the-server), review the saved members or rules and select **Accept server absence**. Use the same CLI field and choice with the Collection key. Apply leaves the draft in the recovery backup (D230).

`task ui:test` exercises sync check, read-only and recovery behavior with localhost fixtures.
The address-change regression waits for the opening check to finish before
opening Sync. It verifies that editing the address clears the draft token and
CA paths and leaves the saved preferences unchanged.
`task ui:visual` includes the dialogs. `task ui:smoke` checks the native Server
entries and cancellation of both dialogs.

If clone fails with a catalogue-download HTTP 500, inspect the `serve` terminal and verify its configured catalogue path still exists. Moving/trashing a served folder does not close the process's SQLite handle: `/info` can continue to respond while snapshots fail. Stop `serve`, restore the source to a writable location and restart with that path. Sync regression tests cover a moved server folder, a descriptive error response, absent destination/staging files and a successful retry after restoration.


## 11. Authenticated HTTPS sync (D98)

For [automatic private HTTPS](nas-docker.md#automatic-https-for-a-private-nas)
use `serve --auto-tls-host <name-or-IP> --security-dir <existing-directory>`
in place of all manual security flags. The **Choose client folder…** picker
in Connect, Sync and Settings selects both files without copying them.
`task test:sync` checks generation, reuse and refusals, including Unix
directory (0700) and file (0600) permissions. `task release:test`
covers authenticated CLI restart, token rotation and offline draft retention.
`task ui:test` exercises selection, cancellation, invalid folders and path consent.

`serve` accepts optional `--token-file`, plus paired `--tls-cert`/`--tls-key` PEM
files. `clone` and `sync` (including `sync --preview`) accept `--token-file` and
`--ca-file`. Use HTTPS for remote credentials. An authenticated HTTP listener and
client are allowed only on literal loopback for a same-host TLS reverse proxy.
The existing unauthenticated HTTP commands remain available. The
[sync user guide](sync-user-guide.md#secure-server-and-clients) covers token
creation, certificate trust, desktop file selection and rotation.

`task test:sync` covers synthetic local HTTP/HTTPS servers, authentication failures,
TLS trust/identity rejection, preserved replicas and rejected upload behavior.
`task ci` runs the full workspace gate and `task test:http`, which checks the
patched HTTP dependency's bounded-reader unit tests and HTTP/TLS early rejection
regressions using its committed test lockfile. The CLI checks malformed security
files without creating a clone or changing an existing catalogue; desktop checks
exercise Security settings and worker parameter forwarding. Native TLS uses
Rustls and bundled roots, without a system OpenSSL runtime requirement. The
patched `tiny_http` source is documented in `vendor/tiny_http/ICATALOG-PATCH.md`
and `ATTRIBUTION.md`.

The D98 security checks and reviewed desktop visuals pass locally on macOS.
`task nas:test` also runs the sync/TLS suite on each native musl target.
On 2026-11-13, commit `36bf941` passed native ARM64 Linux validation in the local
Podman VM: `task nas:build`, `task release:package` and `task nas:test` for
`aarch64-unknown-linux-musl`. Static ELF checks, all 10 authentication/HTTPS tests,
27 sync integration tests and extracted-archive creation/reopen passed. The archive
SHA-256 is `477b66f85c02ff1568ab06ac7728dd6052a2f2623007dcc2bd3f9d74c3404f2a`.
Local logs and the archive are retained under `target/tls-nas-validation-20261113/`.
Hosted validation subsequently passed on both native x86-64 and ARM64 at
`f59b12b` on 2026-11-13: [NAS run 43439617184](https://github.com/calligrumpy/iCatalog-app/actions/runs/43439617184)
passed static builds, CLI/packaging checks, all 10 authentication/HTTPS tests,
27 sync integration tests and extracted-archive creation/reopen on each target.
Both archives were uploaded as workflow artifacts. The opt-in large-snapshot
test remains outside this suite. [Container run 43439617255](https://github.com/calligrumpy/iCatalog-app/actions/runs/43439617255)
also passed Docker round trips and supplied Compose up/stop/down/replacement
checks on both architectures using the TLS-enabled build; those container
fixtures use HTTP. Full hosted logs are retained in the same local directory.
No release or image was published.

## D99 hosted validation and v0.2.0 preparation

Commit `a117808` passed native x86-64 and ARM64 [NAS validation](https://github.com/calligrumpy/iCatalog-app/actions/runs/43640244806) and [Docker/Compose validation](https://github.com/calligrumpy/iCatalog-app/actions/runs/43640244692) on 2026-11-14. Each NAS target passed 10 authentication/HTTPS tests and 37 sync integration tests, including durable recovery, plus CLI/archive checks. The large-snapshot test remains opt-in. Both static archives were retained as workflow artifacts; local copies are under `target/d99-nas-validation/artifacts/`. These checks cover D99. [v0.2.0](https://github.com/calligrumpy/iCatalog-app/releases/tag/v0.2.0) adds D100 service setup and D101 preview viewing; the [release run 43758179438](https://github.com/calligrumpy/iCatalog-app/actions/runs/43758179438) passed the full desktop and native NAS matrix, including both systemd lifecycle checks and three Linux installation checks. `task nas:service:test -- target/<triple>/release/icatalog` runs an isolated unit/account lifecycle check with sudo on a disposable Linux systemd host; the NAS workflow runs it on both native architectures. Never run this CI check on a production service host.

The release runner moved to `macos-15` after GitHub retired macOS 14 runners on 2026-11-02 ([GitHub announcement](https://github.blog/changelog/2026-10-01-github-actions-macos-14-runner-image-retirement/)). The target remains ARM64 and the deployment minimum remains macOS 11. The systemd smoke check accepts successful inactive-unit cleanup without relying on retained `ExecMainStatus`; failure diagnostics include unit state and journal output.

D105 dependencies use exact Git revisions rather than the unreleased upstream v0.1.0 tag. Rust 1.95 or newer is required by the adopted Craft/egui graph. See [Media support](media-support.md) for regeneration, root patches, platform qualification and format limits. Existing `test:media`, `test:engine`, `ui:test`, `ui:visual`, `ui:smoke` and `release:test` tasks cover this integration; no new command surface is introduced.


### Dockable desktop workspace (D112)

The workspace fills the area between the menu and status bars without an outer
margin. Panel content retains its inset spacing and docking resize handles.

Drag the Folders, Collections or Details tabs to rearrange them, combine them into
tab groups or float them inside the window. View → Panels shows/restores hidden
panels; View → Reset Layout returns to the built-in arrangement. The browser
stays open. Details has the same visibility in Grid and List; narrow browser
panes put its toggle under View options and search on a second toolbar row.

Layout changes are saved after 500 ms of inactivity and on orderly exit to:

- macOS: `~/Library/Application Support/icatalog/workspace.json`
- Windows: `%APPDATA%/icatalog/workspace.json`
- Linux: `$XDG_DATA_HOME/icatalog/workspace.json`, or `~/.local/share/icatalog/workspace.json`

An invalid or newer file is preserved until Reset Layout; a warning explains the
fallback. Saving failures leave the preceding file intact. The layout is local to
this computer and shared across catalogues. `ICATALOG_UI_STATE_DIR` can select an
absolute alternate directory for isolated testing; relative values disable saved
workspace storage with a warning. Headless fixtures use in-memory controllers or
temporary directories. Native smoke launches also isolate workspace settings.

`task ui:test` covers workspace persistence, protected-browser permissions,
tabbing/floating, real pointer dragging, asset drops into floating Collections,
panel restoration and busy/modal guards. Existing visual comparisons cover the
new default layout, with workspace-specific screenshots for floating/tabbed and
hidden panels. Native smoke checks the View menu and Reset Layout alongside the
existing picker and Finder behaviour.

D113 gives both system appearance modes a PhotoCraft/LightCraft-inspired desktop
style: charcoal or silver panels, recessed inputs, neutral thumbnail selection
and Grid/List icons with visible labels. D119 now supplies compact 12 pt
interface text; native DPI scaling remains. Headless checks include palette contrast and keyboard view
switching; screenshots cover dark/light, narrow/Retina and floating panels.

Folder-tree styling (D114): device/folder rows use unboxed chevrons and monochrome
icons; expanded branches show an open folder. Click a chevron to expand/collapse,
or a folder icon/name/right edge to select its subtree. Focused chevrons also
respond to Enter/Space without changing selection. Selecting a collapsed device
reopens it. Branch and leaf labels align at each level; long names retain full-name
hover text. Checks cover both themes at 1×/1.5×/2× and reviewed folder screenshots.

Browser search (D115) joins the field directly to a magnifying-glass Search
button. Press Enter in the field, click Search, or focus Search and press
Enter or Space to submit. The in-field cross appears for nonempty text and
shows a pointer cursor on hover. Clearing keeps the current folder/Collection
scope and returns focus to the field. Narrow panes keep this joined control on
its own toolbar row.


## Current platform qualification (D121)

On 2026-11-28, commit `19d98c0` passed native x86-64/ARM64
[NAS archive/service checks](https://github.com/calligrumpy/iCatalog-app/actions/runs/46146619030)
and [Docker/Compose lifecycle checks](https://github.com/calligrumpy/iCatalog-app/actions/runs/46146619043).
The expanded D121 native suites additionally exercise catalogue migrations,
media decoders and engine commands; container checks now preserve nested grouped
Smart Collection rules and membership through sync and replacement.
The final [artifact-only release matrix](https://github.com/calligrumpy/iCatalog-app/actions/runs/46172707782) passed the expanded suites on Windows x64/ARM64, macOS ARM64, desktop Linux x64 and native NAS musl x64/ARM64; Debian 12, Fedora 43 and Arch package installation checks also passed. [Branch UI checks](https://github.com/calligrumpy/iCatalog-app/actions/runs/46147477437) and [grouped Collection container lifecycle checks](https://github.com/calligrumpy/iCatalog-app/actions/runs/46147477461) passed. The first expanded Windows runs exposed Unix-only assumptions in two catalogue test assertions; those tests now verify host-specific paths. No release was published. These checks validate build, synthetic tests and package installation, not native Windows/Linux GUI interaction, real camera libraries or wasm.


## Large-library browsing and scans (D122)

The desktop browser queries at most 512 asset records per page. Previous/Next
buttons appear for larger result sets; search and folder/Collection changes
return to the first page, and selection applies to the visible page. The
filtered count shares the SQL predicate with the page query. Visible thumbnail
bytes are read from the catalogue and decoded in a bounded worker; texture
creation remains on the UI thread. Import/Update report live file counts in the
status bar and completion metrics in a dismissible card (D134). Cancel scan requests cooperative cancellation; when the worker
finishes, its transaction rolls back and the catalogue refreshes. CLI behavior
and schema/sync protocol are unchanged.
Windows x64 and ARM64 use the same WinRT notification code (D141), with an
explicit app ID on the MSI Start menu shortcut and per-user registration for
portable launches. Delivery is best effort; native builds and installer checks
passed in [artifact-only run 47569668986](https://github.com/calligrumpy/iCatalog-app/actions/runs/47569668986), but do not prove that a toast appeared on a logged-in desktop.

With multiple assets selected in Grid or List, Details shows the shared
rating and category or Mixed when they differ (D139/D152). Clicking a
star or category swatch applies it to every selected asset. Clear rating
sets all to zero. Add keyword applies one exact name to every selected
asset while retaining their other keywords.
