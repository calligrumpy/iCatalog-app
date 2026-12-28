# iCatalog architecture

This guide describes the workspace crates, their layers and the boundary
between the engine and the UI. **Decided** refers to [project decisions](decisions.md)
or [project rules](../AGENTS.md). **Proposed** describes a design under
consideration. **Open** marks an unresolved question.

## 1. Purpose and stack

**Decided.** iCatalog is a Rust-only rebuild of the iView Media Pro media catalogue/organiser: CLI first, egui desktop, wasm browser build as a goal. No JavaScript/TypeScript, no Tauri, Electron or webviews, ever. The own catalogue format is **SQLite**; planned legacy `.ivc`/`.mpcatalog` support is **import-only** through `ivc`. Development is **clean-room**. Machine names are lowercase (`icatalog`, `icatalog-*`, `ivc`); the repo root is `iCatalog/` (D4).

New catalogue filenames prefer `.icatalog` (D89). Existing `.sqlite` files and
other explicit names remain supported. The catalogue layer verifies an existing
file's initialized schema and identity before migrating it; the extension is
only a desktop association hint.

Development tooling (D59) includes on-demand Codex role definitions in
`.codex/agents/`, with scope and coordination in [Development agents](agents.md).
They do not participate in the application runtime, crate graph or sync protocol.

## 2. Crate map

Status column: EXISTS means present in the repo today; PLANNED means not created.

The shared user-facing name is `icatalog_catalog::APP_NAME`. The catalogue crate is the lowest existing app layer shared by the UI, engine and sync code that display it, so window/menu titles and runtime messages use the same constant without another dependency. Executable, crate and file names remain lowercase; documentation and Cargo descriptions use the product spelling directly.

The on-demand `check-updates` command lives in `icatalog-sync`, using the existing HTTPS stack and an in-memory session so it needs no catalogue. Desktop and CLI supply their package version. The desktop About window shows the installed version and starts the check on a worker when requested; the window is available from Home and an open catalogue. The check compares published semantic versions, includes prereleases only for prerelease installations, and links to the GitHub releases page without installing anything. The request is bounded and timed out; no automatic checks are made.

Source management (D143) uses the L2 `source` command from both shells. L1 owns source and asset writes. L2 verifies the filesystem and binds confirmation to the reviewed catalogue generation and operation. The desktop Folders panel runs the command on its background worker and presents the preview and confirmation.

Folder operations (D146) run through the L2 `folder` command. When external previews are enabled, folder operations protect paths containing a directory named `previews` and directories containing one inside imported sources because catalogue symlink aliases can place preview stores there. The check stops with an error after 100,000 entries. L1 changes
folder and asset locations in place. L2 reserves the catalogue writer, validates
source ownership and records the intent in a bounded sidecar before touching
media. Native moves refuse to replace existing paths. Recover and Cancel check
the reviewed operation ID while holding the file-operation lock (D148).
Recovery checks recorded file identities and applies catalogue paths in one transaction. Sync honours
the pending journal and shares the file operation lock during catalogue
replacement. The engine enforces the process media policy for both shells.

| Crate | Layer | Depends on | Role | Status |
|---|---|---|---|---|
| `ivc` (`ivc-file-research/crates/ivc`) | L0 | nothing in the workspace | Legacy `.ivc` parser | EXISTS |
| `icatalog-catalog` | L1 | `rusqlite` (`bundled`, `functions`) | [SQLite schema and migrations](schema.md) + model + CRUD + `AssetQuery`/`CatalogStats` (`query_assets`, `stats`) | EXISTS |
| `icatalog-media` | L1 | `image` 0.25, `kamadak-exif`, `heifer`, `sha2`, [Craft libraries](media-support.md) (no workspace dependency) | Raster probe, EXIF read, grid JPEG thumbnails, content hash, RGBA decode (D8, D13); optional EXIF orientation for thumbnails/display (D31); `raw` (embedded JPEG preview of DNG/CR2/NEF/ARW/PEF/RAF/CR3) and `xmp` (packet locate + tolerant parse) modules (D17) | EXISTS |
| `icatalog-engine` | L2 | `icatalog-catalog`, `icatalog-media` | Session `Context`, application command registry and `dispatch_guarded` panic guard (D12/D23) | EXISTS |
| `icatalog-sync` | L3 | `icatalog-catalog`, `icatalog-engine`, `tiny_http`, `ureq`, Rustls and security configuration helpers | Protocol v2 (D20/D44): NAS-side `serve`, verified replica `clone` (D45), revision-checked annotation/Collection uploads, catalogue/preview pulls, embedded replica baseline, per-entity conflict backups, verified atomic replacement; exposes its own command registry | EXISTS |
| `icatalog-cli` | L4 | `icatalog-engine`, `icatalog-sync` | Binary `icatalog` dispatches [engine and sync commands](development.md#cli-command-reference) by ID. Catalogue creation is explicit (D72). | EXISTS |
| `icatalog-ui` | L4 | `icatalog-catalog`, `icatalog-engine`, `icatalog-media`, `icatalog-sync`, `eframe`/`egui`, `craft-ui`, `craft-dialogs`, `muda` (native macOS menu), `fmv-macos-events` (Finder document/quit events), `chrono` (date validation/locales), Foundation/Windows native regional date APIs | Binary `icatalog-ui`: thin native egui desktop shell for [desktop workflows](development.md#4a-driving-the-gui). The browser build is planned. | EXISTS (native) |
| `testkit` | test-only | as needed | Test helpers | PLANNED |
| `xtask/` (repo root) | tooling | none | `cargo xtask layers`, `ci` | PLANNED |
| `packaging/` | tooling | OS archivers, FPM for desktop Linux, musl-tools/binutils for NAS, Docker/Podman for containers | Desktop archives/packages and Linux launcher (D34); native static x86-64/ARM64 musl CLI builds/archives and ELF checks (D58); static CLI scratch image and Compose example (D60) | EXISTS |

One Cargo workspace includes the standalone parser and the `crates/*` glob.
The layer order is fixed. Which app crate will depend on `ivc` for legacy
import mapping remains open.

Release automation packages the L4 binaries without adding an app crate.
The [release workflow](development.md#8-release-builds-and-packages-d34-d133)
builds desktop packages and calls the native NAS workflow for static musl CLI
archives. Tagged builds use the tag's application code and the dispatched
revision's packaging and Taskfile. Hosted jobs verify pinned Task binaries
(D158). The [NAS checks](development.md#8a-static-nas-cli-builds-d58) verify
architecture and static linkage, including bundled SQLite. See the release
guide for the platform matrix, MSI validation and publication history.

Container packaging (D60) reuses those static binaries and validates their ELF before copying only the CLI and empty mount directories into an allowlisted temporary build context. The scratch image runs the CLI as a numeric non-root user. Compose injects init for signal forwarding, persists the whole catalogue directory (including external previews), mounts media and the root filesystem read-only, and defaults host publication to loopback. `serve` selects `Context::open_existing` and `Catalog::open_existing`, retaining migration behavior while disabling SQLite file creation; a wrong mount cannot initialize a catalogue. No new app dependency, schema, protocol or command id. A separate native x86-64/ARM64 workflow exercises container/Compose lifecycle and does not publish images. See [NAS Docker setup](nas-docker.md).

Smart Collection Format alternatives (D109) retain the bounded text column and existing command/sync representation. A catalogue-owned SQLite scalar function matches tokens and extension aliases; preview, membership, counts and filtered queries share that predicate. The engine formats the list summary; the desktop only transports the input. No schema migration or dependency is needed.

Smart Collection previews (D37) dispatch the read-only `collection preview-smart` action from a separate desktop worker after a 200 ms typing pause. The CLI opens the file read-only for this action, so previewing a compatible older catalogue leaves pending migrations untouched. The engine validates the draft and produces its count and readable grouped AND/OR summary. The catalogue counts against the shared saved-membership SQL predicate. The shell holds draft/worker state and discards stale responses. No temporary collection is created. D117 extends the shared model and schema for grouped rules.

Preview generation and storage conversion prune blobs no longer referenced by
assets within the command transaction (D67); shared preview hashes remain.

Smart Collection editing (D38) submits the editable Name and full rules through one `collection set-rules --id … --name …` command/transaction. Optional name validation reuses rename/create; omission preserves the existing name. The shell handles double-click selection/opening and the shared modal/worker, including busy guards and retained inputs on errors. No new layer, command id, dependency or schema.

Desktop shell input initialization (D39) reads the macOS double-click interval through the existing safe AppKit binding and sets egui's input option; unavailable intervals fall back to 500 ms. Other platforms keep their current settings. No engine/model behavior or new dependency is involved.

Collection double-click routing and deselection arbitration (D40/D41) live only in shell gesture state: a selected row delays its plain-click toggle for the configured double-click interval. A double-click or intervening action cancels it; committed timers request repaint. Normal Collections open the shared Rename modal and Smart Collections open Edit Rules. Both use existing engine commands/workers; model/command behavior is unchanged.

## 3. Layers

```text
L4  icatalog-cli        icatalog-ui (native egui desktop, browser planned)
L3  icatalog-sync       (client and server)
L2  icatalog-engine     (session and command registry)
L1  icatalog-catalog    (SQLite and model)    icatalog-media (decoding and metadata)
L0  ivc                (standalone legacy parser, no application dependants)
```

**Decided rules:**

- A crate may depend only on lower layers. `ivc` depends on nothing in the workspace.
- Nothing below `icatalog-ui` may use egui, eframe, winit, rfd or muda.

**Enforcement.** EXISTS: a layer test at `crates/icatalog-cli/tests/layers.rs` parses each `Cargo.toml` and fails on an upward workspace dependency or on egui/eframe/winit/rfd below `icatalog-ui`. **Proposed:** later replaced or joined by `cargo xtask layers` (PLANNED). New crates must be registered in the test.

## 4. Engine/command seam

**Decided** (golden rule: everything is a command). A command has: an **id**, a **label**, a params doc, an `enabled` check and a `run` function, plus tests. The CLI and the GUI both dispatch commands by id. CLI subcommands are thin wrappers over commands. Sync is a command too, so CLI and GUI behave identically.

The engine owns the session `Context` and a static registry of commands
keyed by ID (D12). Commands validate string-keyed `Params` and return a
[typed outcome](../crates/icatalog-engine/src/command.rs) or an error. The
`Outcome` variants are `Text`, `Table`, `Sync`, `Preview`, `PreviewGeneration` and `Semantic`.
The desktop consumes structured results directly and the CLI renders text.
`dispatch` normally runs each engine command in a [SQLite transaction](schema.md#2-migrations-philosophy)
and rolls back uncommitted SQL writes on error, panic or failed commit (D23).
Resumable description generation snapshots the selection and commits each
verified result in its own transaction (D163).
Semantic indexing and search also keep inference outside SQLite transactions.
The final scoped lookup in `find` runs in one read snapshot (D239).
Originals may already have moved. Journal cleanup runs after commit and can
report an error even when the catalogue and files are already in place.
[Inspect pending operations](development.md#organise-originals-on-disk-d146) before retrying.

Update refreshes known paths across the scan before comparing additions with
stored content hashes. It rechecks directory identity when returning to the
queued paths (D212).

Import treats a confirmed filename alias as an existing path. Update adopts
the current spelling after reading the original while keeping the asset UID
and annotations. Unicode folding narrows the candidates and the filesystem
must confirm the same directory entry (D216).

Scoped Update maps alternate source-root paths to the recorded source, preserving asset identity. Where overlapping source roots use different aliases, it refreshes an existing nested-source row when the selected path has no row of its own. Update checks paths beneath imported source roots without following nested links and rolls back if a scanned mount changes during the command. During `update`, catalogue errors propagate to that transaction; media that passes header probing but fails full decode is skipped before asset fields change. The rescan checks thumbnail derivation and streams a bounded content hash before treating matching size and mtime as unchanged (D70). Import and Update also bound the later full-file read to the observed size plus one byte; a source that changes size during scanning is not ingested and does not change its existing asset (D73). Image bytes are decoded when content changes or a thumbnail needs repair. `dispatch_guarded` also catches panics outside command execution. Sync retains its separate file-replacement protocol.

Import uses exact path and current content-hash checks for duplicates (D66).
Historical UIDs remain stable after Update and do not suppress reimport of
their old bytes.

The XMP subset resolves scoped namespace declarations before reading
properties. It recognises XMP Rating and Label, Dublin Core subject and
description, and RDF list items. Undeclared conventional prefixes remain
usable in fragments. Each tag permits 64 namespace declarations (D220).

The media layer's tolerant XMP entity decoder scans only the bounded entity
name window after each `&` (D91), so malformed metadata cannot make import
time grow quadratically with packet length.

RAW preview extraction ranks valid embedded JPEGs by pixel area, using encoded
size only to break ties (D92). Candidate and byte-size caps remain in the media
layer; only the selected JPEG is copied into catalogue ingest.

The L3 registry owns `check-updates`, `clone`, `sync`, `sync-check`,
`sync-resolve` and `serve` (D18/D99/D142). It exposes `commands()`,
`find_command` and `dispatch_guarded` like the engine. The L4 shells merge
both registries and dispatch engine-first. See the [CLI reference](development.md#cli-command-reference)
for parameters and examples. `crates/icatalog-sync/tests/sync.rs` covers
hostile sync parameters separately from the engine suite.

The L4 CLI and desktop entry points use `args_os` (D61). CLI parsing preserves catalogue path bytes, validates text arguments and rejects long options absent from that command's registry `ParamSpec` before opening the catalogue (D71). Filesystems that refuse a byte-exact catalogue path produce an ordinary open error; no lossy substitute is used. The engine's `Params` and catalogue asset paths remain UTF-8 strings; accepting arbitrary filesystem bytes for imported media would require a separate model design.

CLI `check-updates` uses an in-memory context without a catalogue argument.
`init` can create a catalogue. `clone` prepares a destination without opening
it. Other commands taking a catalogue path require an existing file (D72).

The desktop validates a selected import directory before placing it in the
string-keyed command parameter, reporting a normal error for a non-UTF-8 path
(D68).

Catalogue opening treats `file:` as a literal relative filename and rejects
special in-memory disk paths (D65); explicit test sessions use
`Catalog::open_in_memory` or `Context::open_in_memory`.

Replica cloning (D45) uses `Context::for_destination`, an in-memory session carrying the intended output path. The CLI selects this constructor for `clone`, then uses normal registry dispatch, so merely invoking the command cannot create/open/migrate the destination file. The L3 clone command and ordinary sync share staged download validation and baseline preparation. Clone publishes the verified file using a same-filesystem hard link, which atomically refuses any existing destination, then reopens the session on the completed replica. Existing files, symlinks, SQLite sidecars, and the bare `:memory:` path are rejected before transfer (D69). No schema, dependency or HTTP endpoint change; Desktop clone/connect controls are implemented in D46.

Ordinary sync and preview fetches require a regular catalogue pathname before
any network work. Catalogue sync rechecks immediately before replacement
(D74/D81). Symlinks, and multi-link files on Unix and Windows, are refused
because replacing one pathname would split the replica from its other name.
Windows link counts come from a safe handle-information wrapper in a
Windows-only engine dependency.

Explicit desktop startup paths, Finder events, Open, sync workers and
recovery reopens require an existing, initialised catalogue (D75/D135).
New stages and publishes a fresh catalogue. A missing or empty file during
sync keeps the recovery error visible.

May never leak into the engine: egui/eframe/winit/rfd types, window or widget state, terminal formatting. Only pure view/window state belongs to the shell.

Invalid command parameters must return an error. The [adversarial engine suite](../crates/icatalog-engine/tests/adversarial.rs) exercises each engine command.

## 5. UI shell

Before dispatching an edit, desktop engine workers reopen the current
schema without migrating it and check that the open file still matches
the desktop connection (D181). This includes Collection deletion, scans,
source changes, preview management and operations on originals.

With a catalogue open, the native macOS menu and egui fallback group actions
under File, Catalogue, Server and View (D169). The [desktop menu guide](development.md#4a-driving-the-gui)
lists the actions. The shell routes both menus to the existing handlers.

- **EXISTS (D135):** A no-argument native desktop launch shows a catalogue-free, two-column home screen: a narrow action rail with primary Open and secondary New, and a wide pane for recent catalogues. Recent rows show a full-width contrasting hover background and remain unframed at rest. New uses the existing `init` command and safe publication path; Open and recent entries validate an existing, initialized catalogue before switching. Explicit command-line paths and Finder document events open directly. A bounded recent list is stored atomically in local desktop settings, outside catalogue and sync data. Missing or invalid recent entries leave the home screen usable and show an error.
- **Desktop icon (D234–D236).** The UI enables the `app-icon` feature of
  `icatalog-media`. Only the build script and package helper enable
  `icon-build`, keeping the ICO codec out of the runtime media feature set.
  Its bounded renderer takes only a pixel size and uses the embedded `app-icon.svg`
  with resvg's font and raster image features disabled. The native viewport gets
  a 256-pixel rendering. On macOS it uses the same PNG as the bundle's 256-pixel
  icon to preserve the Dock margin. The build script writes this PNG or the
  Windows ICO to `OUT_DIR`. The release helper uses the same renderers.
  It writes premultiplied ARGB for the two small non-Retina ICNS slots
  and PNGs for the other eight. It verifies the embedded SVG and records
  the executable checksum alongside a copy of that SVG. Desktop packaging
  checks both before using the icons. Home caches its own texture until the physical size
  changes. The decorative icon leaves the heading's accessible name intact.
  Catalogue import support is unchanged.
- **EXISTS (D136):** File → Close releases the current desktop catalogue and returns to Home in the same window. The native macOS menu and in-app menu route to shell navigation, guarded against pending commands and drafts. Home retains the menu receiver, Finder event inbox and local appearance, workspace and recent-list controllers. A catalogue reopen failure also offers Close on its recovery screen; no engine command or catalogue write is involved.
- **Browsing (D15/D23/D122).** The native egui desktop reads local catalogue data through `query_assets_page`, `thumbnail`, `annotation` and `asset_keywords`. It loads up to 512 assets per page, draws visible rows and caches visible and selected thumbnails. Display decoding uses `icatalog-media::decode_rgba_with_orientation` (D8/D31).
- **Commands.** The shell dispatches `init`, `import`, `update`, `edit` and `collection` through the shared engine. A background worker serialises scans and edits and reports failures. Import and Update provide per-file progress and cooperative cancellation. Desktop keyword actions use exact names to preserve commas (D64).
- **Collections (D25–D29).** The sidebar creates Collections through a modal. Manual membership changes use the same worker for drag-and-drop and context menus. Shift selects a range and Ctrl/⌘ toggles Collections. The shell passes the selection through `AssetQuery::collection_id` or `collection_ids` and receives the combined assets without duplicates.
- **Smart Collections (D35/D117).** Schema v9 introduced typed All/Any trees. Catalogue SQL evaluates membership, counts and mixed unions. Create and Edit Rules share the rule editor. Smart rows accept neither membership drops nor checkboxes.
- **Touch (D130/D131).** Touch gestures suppress rectangle selection. The shell delays a new touch press by one frame so egui can register scroll targets before hit-testing. Switching back to mouse restores dragging. Headless tests exercise batched events.
- **Decided (goal):** wasm browser build via trunk + wasm-bindgen, Rust only, using the same engine and model as desktop (D3).
- **Open:** the exact data-driven mechanism (e.g. menus generated from the command registry) is not designed.

UI verification (D24/D97): `egui_kittest` is a UI-only dev dependency. Headless tests instantiate the same eframe App without installing OS menus; screenshot tests use its real renderer at fixed viewport/theme/scale. Native smoke launches the production binary, operates macOS menus/dialog cancellation through System Events, and checks Finder cold/running document delivery through LaunchServices. Test fixtures and snapshot baselines live under `crates/icatalog-ui`; no test logic enters the engine or catalogue layers.

Folders rows (D42) use selectable buttons filling the remaining sidebar width, with left-aligned names, truncation and full-name hover text. All/Unassigned fill the content area; device and folder rows retain separate disclosure arrows and indentation. The device/folder tree scrolls inside its own dock panel below fixed All/Unassigned controls (D112). Selection and collapse behavior remain shell state. The UI-only `navigation` module (D114) paints original monochrome icons and unboxed Craft IconButton chevrons. Selectable rows retain their full remaining width and accessible names; decorative icons share the row hit target. Branches/leaves reserve identical disclosure width, with 14-point nesting and accessibility expanded state on disclosure controls.

On refresh the browser checks the selected folder's source identity, relative
path and parent in the same snapshot as the query. If the folder disappeared
or changed, the scope resets to All (D215).

Folder browsing (D43) sets `AssetQuery::folder_recursive` for desktop selections. The catalogue query follows `folder.parent_id` with a recursive CTE using `UNION` to deduplicate visited ids and terminate cycles. It filters the selected folder and descendants before ordering/paging, composing with search and other filters. Expansion state does not affect membership. Exact-folder queries remain the API default; the shell holds only selection/expansion state. No schema, command or dependency change.

Asset name/path/description substring filters and Smart Collection text/camera/lens rules
use a Rust Unicode case-folding SQLite function registered on each catalogue
connection (D83/D84). Their predicates remain in SQL before ordering and paging.
The engine `edit` command skips annotation writes when a requested rating or
label already has that value (D82), preserving timestamps and generation.

The Collections scroll area fills its own dock panel below New Collection (D112), replacing D49/D62’s shared-sidebar allocation. The standalone asset-total footer/separator is removed. The New Collection button remains above the scrolling rows, which retain per-Collection counts and selection behavior. This is shell layout only.

Collection renaming (D36) uses `collection rename --id … --name …` for both manual and Smart Collections. Every sidebar row offers Rename…; the shared collection modal and worker submit the same engine action as the CLI. Catalogue CRUD updates only `collection.name`; collection ids, membership and rules remain stable. No migration or dependency is needed.

For conversion (D231), the desktop menu and CLI dispatch `collection`
with `convert-smart` or `convert-manual`. The desktop reuses the grouped
rule editor or confirms the catalogue-wide count. L2 checks the reviewed
identity and pending recovery state in the command transaction. L1 replaces
the definition in place. L3 transfers the complete definition with the
existing Collection record and checks the server revision.

Collection deletion uses `collection delete --id …` for either kind. The native sidebar context menu opens a confirmation before dispatch. The catalogue's foreign keys cascade membership and Smart rules, while assets remain. D125 allows replica deletion as a revision-checked Collection delta; v10 tombstones retain deleted UIDs for safe retry and conflict detection. Server catalogue deletion reaches clients through normal catalogue pulls.

Visual comparisons allow no failed pixels. Selected Linux screenshots use measured per-pixel YIQ tolerances of 1.0, 1.5 or 3.0 for Mesa/Metal rounding differences of at most two channel levels (D24/D96/D121/D129/D227). Other snapshots and platforms retain 0.6. D112 intentionally updated reviewed baselines for the dockable layout. See development.md for the evidence.

Open With and recent catalogues reload their lists under a sibling file lock
before saving. Application edits locate the original name and path in the
latest list and reject a changed entry (D223).

Open original, Reveal, Open With and the preview viewer carry the open
catalogue's file identity through picker completion, navigation and worker
dispatch. A replacement copy requires reopening the catalogue (D217).

Details, selection summaries, memberships, List metadata and thumbnail loads
check displayed asset UIDs and hashes in the read transaction. Stale rows
schedule a refresh once open menus and viewers close (D214).

List view (D32) renders a thumbnail and three metadata columns per asset: filename/rating/captured and modified dates/filesize; document type/camera/lens/focal length; dimensions/colour model/ICC description. It uses the browser pane width; Details visibility is shared across Grid and List and initially enabled (D112). Narrow windows and an open inspector use horizontal scrolling. Metadata reads are cached only for visible/selected rows and invalidated after refresh; errors are surfaced without repeating failed reads every frame. List display works from stored catalogue data, including offline media.

Desktop appearance (D113) uses neutral charcoal/silver chrome, recessed fields, a
distinct photo canvas and thumbnail cards. Craft WidgetPalette applies widget
states; the shell supplies dock strip colours and original painted toolbar icons.
Grid/List icon controls retain accessible names and keyboard activation. Palette
checks cover readable text across widget states and both themes.

Desktop typography (D33/D119) is configured once for both egui themes in the UI-only `typography` module. PhotoCraft's Pro desktop reference supplies the font roles and sizes: normal-width Inter regular for body/buttons/List metadata at 12 pt, small text 10.5 pt, Inter semibold headings 15 pt and JetBrains Mono monospace 12 pt. There is no display-width expansion or tightened tracking. D119 supersedes D118's artcraft-native branding typefaces. Text/selection contrast, font hinting, disabled fractional glyph variants, theme-specific atlas gamma and eframe's native monitor scaling are preserved. Original egui fallback stacks remain for symbols/uncovered glyphs, alongside eframe's system fallback. Fonts are pinned OFL-1.1 assets; their notices ship with release packages. No dependency or engine command is added.

Inspector/dialog spacing (D47) is scoped to those UI children through the UI-only `spacing` module. The inspector uses an inset scrolling region and wrapping annotation rows; collection and sync modals set their own frame margins and field/button spacing. Smart rule grids use explicit column/row gaps to preserve the 800×600 form layout. Sidebar, grid and List spacing stay independent. Native OS pickers are unchanged; no new command, layer, dependency or schema is involved.

The UI-only `fieldset::show` component (D48) groups related controls with inset content, a theme-styled outline with a legend gap, a real label and an accessible Group. Edit Rules wraps only its instructions/rule inputs; Name, preview and actions remain outside. The editor reserves the inset when aligning Name and widens its content to 464 logical points. No layer, command, dependency or schema change.

The shared `footer::show` component (D173) draws the bottom panel and sets
the hover cursor after the screen draws its content. Home shows the footer
only for messages or warnings. The catalogue always shows it and owns its
progress, sync controls and file details. Grid and List share the same
footer for semantic search feedback (D243). The browser toolbar keeps
its height when a search starts or completes.

App modal headings use the UI-only `dialog::header` component (D50): the title and a right-aligned, accessible X button. Collection and sync shells merge its click with their existing Cancel/Close signal; pending writes/transfers disable the button. Dismissal does not dispatch a command or cancel a running worker. Native picker controls are unchanged.

The shared UI-only `middle_ellipsis::label` component (D51) fits a single line to its available width using measured text layout, retaining the start and end around an ellipsis. The Details inspector uses it for the asset path; hover and accessibility expose the full value. UTF-8 character boundaries are preserved, and very narrow layouts cannot force panel growth. No engine command, model or dependency change.

The UI-only `formatting::file_size` helper (D52) is shared by List rows and the Details inspector. It formats stored byte counts with binary units and keeps unknown/invalid values explicit. This is display formatting; stored sizes and command output are unchanged.

The Details inspector uses separate Category and Keywords fieldsets for both
single and multiple selections. The desktop category palette (D152) shows
the names shared by the catalogue.
The paged asset query supplies the category IDs for Grid markers in the same
read as the asset rows. List uses its existing annotation cache. The inspector
and asset context menu share the palette and edit command. The context menu
captures the selected asset identities when it opens and passes them to the
engine for validation when a choice is applied.
After an annotation edit, the browser refreshes category markers and Smart
Collection membership. It reuses loaded thumbnails when the edit's catalogue
generations account for the refresh and SQLite reports no concurrent writer on
the edit connection. If another writer intervened, it compares
the bounded stored thumbnail bytes and decode orientation for cached tiles,
then reloads only changed renditions. Per-request decoder tokens prevent a
late result for a removed or replaced tile from overwriting a current image.
Smart rules and conflict details display category names backed by the existing
numeric `label` field.

When a browser refresh observes a new catalogue generation, Details reloads
annotations even if the displayed asset UID and media bytes stayed the same.
Clear all sends the displayed asset UID and catalogue generation to `edit`
(D192). The optional `--expected-generation` guard checks the generation
inside the command transaction before editing any selected asset. A stale
request leaves the keywords intact and refreshes Details for review.

If the selected asset UIDs change while a keyword draft is open, the footer
keeps the text available for copying or explicit discard (D196). This also
works after a failed Add removes the last asset from view. Only the original
selection can submit the draft.

The UI-only `rating` module (D56) shares five-star display/editing across List, Details and Smart rule forms. List calls its display-only variant inside the existing selectable/draggable row; Details and Create/Edit Rules call its editor with five accessible 24-point star buttons in a labelled Group. The editor returns a changed response and updates only local `Option<i64>` view state: Details maps clearing to rating 0 and dispatches `edit`; Smart rule inputs preserve None versus Some(0) and serialize through existing collection commands/previews. Disabled parent UIs suppress edits. D56 added no engine command, dependency or schema change. D57 adds Maximum Rating to the same shared rule form and existing collection commands. The L1 model validates inclusive optional 0–5 bounds (and their ordering for legacy field input); D117 grouped bounds are independent predicates. All live queries/previews share the same matcher. Schema v8 rebuilds the rules table to permit maximum-only rules, preserving existing rules, Collection identities/revisions, membership and replica baseline bytes. D117 replaces the fixed form with scrollable rule/group rows; Name, preview and actions remain outside the scroll area at 800×600.

The same UI-only formatting module exposes `exposure_time` for Details (D55). It trims decimal seconds to two fractional places, or two significant digits below 0.01 seconds, removing trailing zeros. Nonfinite/nonpositive values show —. It shortens the decimal representation without input-derived indexing, float-to-integer casts or multiplication overflow; stored exposure metadata stays unchanged.

The UI-only `dates::DateFormatter` (D53/D54) is shared by List and Details. It presents numeric regional dates with padded day/month and four-digit years, joined to the system-format time with at. Foundation uses a localized ddMMyyyy template; Windows normalizes native short-date pattern fields; Linux normalizes regional date tokens without changing order/separators. It validates epoch timestamps and ISO local capture values with Chrono, then formats through Foundation on macOS, Windows.Globalization on Windows, or Chrono's regional locale data on Linux (LC_ALL, LC_TIME, LANG precedence; system local zone). Modified is an instant rendered in local time; Captured remains a wall-clock value even in a daylight-saving gap. A 512-entry cache expires after 30 seconds of use so native preferences are re-read. Native failures use an explicit ISO fallback (UTC marked for Modified); invalid input shows —. Test fixtures inject fixed locale/offset settings without process-global changes. No engine, storage or command change.

Schema v7 introduced revision, replica and preview tables (D20/D44). Catalogue triggers track generations and entity revisions; the sync layer owns the bounded binary wire codec and baseline comparisons. Collection UIDs and asset UIDs identify wire state; local row IDs remain local.

Preview byte decoding/hashing stays in `icatalog-media`; the engine's shared `previews` module manages embedded/external files and verification, and the `previews` command generates, removes and converts stored previews. Generation uses the imported asset format to select the shared adapter, distinguishing raster TIFF decoding from RAW preview extraction/basic conversion because TIFF signatures alone do not distinguish them. Sync calls that same storage seam to serve/cache referenced previews using GET only.

D57 keeps the v2 envelope and legacy records intact, adding Collection kind 3 only for rules with a maximum; new readers still decode kind 2 baselines with no maximum. Older readers reject kind 3 before applying a batch, preserving the client draft. D117 adds grouped Collection kind 4 and schema v9; D125 adds deletion kind 5 and schema v10. D152 adds ten colour categories in schema v11. D198 repairs oversized legacy Collection UIDs in schema v12. D240 adds image embeddings in schema v13. Server and clients need v13 support to exchange current catalogues, even though the protocol remains v2.

The native viewer reads stored previews (D101). Established replicas support
annotation and Collection edits. Media generation and removal run on the
server or a standalone catalogue. Background sync remains open.

D162 adds an optional block transfer inside L3. The NAS hashes a consistent
SQLite snapshot and serves requested 4 KiB blocks. The client uses matching
blocks from its reserved replica to rebuild and verify that snapshot. Both
transfer methods enter the same staged baseline, backup and replacement path.
The optional transfer preserves the catalogue schema and v2 edit format.
Full transfer fallback still requires compatible catalogue versions.

## 6. `ivc` seam and clean-room boundary

The standalone `ivc` parser (D6) lives in `ivc-file-research/`. No application
crate depends on it yet. Its [parser API](../ivc-file-research/crates/ivc/src/lib.rs)
returns a catalogue with a header, items, chunks and trailer. Items expose
paths, names, dimensions, PICT bytes, optional embedded JPEGs, tail blocks
and IPTC records. Strings use lossy UTF-8 decoding while the original
encoding remains under investigation. See the [format specification](../ivc-file-research/docs/ivc-format.md).

**Planned.** Application import will map parser output into SQLite in one
direction. PICT pixmap decoding and Mac Roman identification remain open.
Study the legacy behaviour and file format only. Never copy code or assets
from iView, Microsoft Expression Media or Phase One Media Pro. The application
will never write legacy catalogues.

## 7. Media decoding seam

EXIF orientation transforms stay in `icatalog-media` (D31): `thumbnail_jpeg_with_orientation` generates oriented JPEG pixels, while `decode_rgba_with_orientation` supports older stored thumbnails. Import/update pass the same orientation written to `asset_meta`, including for RAW previews. BMP/GIF skip unsupported EXIF parsing after content probing, so valid images do not count as metadata errors (D93). The desktop supplies stored orientation only when `thumbnail.orientation_applied` is false, so grid and detail textures share the result without double rotation. No original media access or catalogue writes are needed for this display fallback.

**Implemented** (D8/D13/D17/D105):

- Production media and metadata dependencies stay in `icatalog-media` (L1). The engine's test-only `image` dev-dependency generates synthetic fixtures (D171).
- The engine supplies bytes or a seekable reader to `icatalog-media` and stores the returned data through `icatalog-catalog`. Media APIs take no filesystem paths. Neither L1 crate depends on the other. Section 6 describes the proposed legacy input path.
- Current pixel decoding uses `image` (default features off, explicit codecs, `Limits`), with EXIF via `kamadak-exif`. D104 permits reviewed additional format/rendering adapters; avoid redundant codecs and qualify wasm size/compatibility before adoption.
- ArtCraft siblings are sources (study, vendor or git-dep; commit-pinned; feature-flagged). D17 replaced the original planned LightCraft route with the existing hand-written RAW-preview and XMP readers. D105 adds exact-revision craft-libs dependencies for extraction and bounded fallback conversion.
- wasm: `icatalog-media` default features must build for `wasm32-unknown-unknown`; the ffmpeg escape hatch is native-only, user-installed, deferred.

Source colour metadata (D32) uses `icatalog-media::read_color_info`: bounded header/ICC description reads through the existing image stack, including v2 `desc` and v4 `mluc` names. The engine stores small UTF-8 display values in the existing `metadata_raw` table, under `image_info`. Import and changed-file Update refresh those values, clearing lost profiles; Update also backfills absent values for older entries without regenerating thumbnails when content is unchanged. Changed-file Update also replaces the `xmp_packet` scheme, clearing it when the new bytes have no XMP (D80), while preserving user annotations. RAW preview colour is not attributed to the original RAW. D32 added no dependency or schema migration; D105 dependencies are described below.

**Implemented (D105): extraction first, basic rendering as fallback.**
`icatalog-media::prepare_media` returns iCatalog-owned source identity, optional
true pixel dimensions, metadata, provenance and oriented JPEG bytes. Import,
Update and Generate Previews share it. The [support matrix](media-support.md)
records each format's extraction/render path and resource limits. Upstream types
stay inside the media crate. The native unwind guard reports decoder failures;
component budgets do not constitute process isolation.

D232 adds a bounded HEIF container reader for HEIC and AVIF stills. It
resolves the primary item and linked metadata in conventional files and
uses Heifer to unpack compact `mif3` files. Both paths ask Heifer for a
thumbnail or primary. D233 checks the local extents of linked alpha images
and their tiles before decoding. For transparent primaries that need resizing,
the adapter averages samples composited over white, keeping one row of sums
across grid regions. The JPEG encoder honours the catalogue
orientation without repeating the decoder's rotation or mirror. Import,
Update, Refresh and Generate Previews share this path. See
[coverage and limits](media-support.md#heic-and-avif-stills).

D106 adds `.clip` saved canvas PNGs using craft-sqlite's pure Rust wire helpers
at the same Craft pin. The media adapter reads bounded rowid table/overflow pages
without executing SQL or opening a database file. Only one observed canvas and
saved preview are supported; [format evidence](clip-format.md) records the schema,
limits and v1 sample validation. There is no layer renderer or catalogue migration.

D108 adds `.reb` saved canvas PNGs through bounded craft-zip/craft-xml reads at
the same pin. Only observed format-8 metadata and saved pixels are interpreted;
no layer rendering or external file access. [REB evidence](reb-format.md) records
limits and the supplied 8.3.4 sample comparison.

D110 adds `.ptg` saved full-canvas PNGs via a bounded top-level chunk reader
inside `icatalog-media`. Only the observed Vitae header/producer and canvas
geometry are accepted; nested layer/tool images are skipped. No new dependency
or Craft pin change. [PTG evidence](ptg-format.md) records bounds and validation.

D111 adds `.procreate`/`.procraft` saved QuickLook PNGs through craft-zip and
craft-plist at the same pin. Only the observed binary keyed-archive document
versions 1/2, units 0 and orientations 1/4 are interpreted; saved pixels already
have display orientation. No layer renderer or new engine command is needed.
[Procreate evidence](procreate-format.md) separates the private real-file
validation from the owner-authorized ProCraft corpus fixtures.

D174 adds [Moko](moko-format.md) with fixed ZIP entry names and a typed
`serde_json` manifest reader. Moko, Rebelle and Procreate/ProCraft share
ZIP preflight, entry budgets and PNG geometry checks in
`icatalog-media::zip_preview`. Each adapter validates its own metadata.

D237 adds [InDesign saved previews](media-support.md#indesign-documents-and-templates)
in `icatalog-media::indesign`. The reader locates the active XMP packet,
uses the pinned Craft XML parser to resolve RDF namespaces and passes decoded
Base64 to the bounded JPEG reader. It never opens linked artwork.

Update checks the thumbnail generator version for the detected format
(4 for HEIC and AVIF, 3 otherwise). For
stored previews, Generate checks the generator marker, recorded source hash,
preview checksum and JPEG header dimensions. It can reuse a preview without
decoding its pixels. See [preview cache checks](media-support.md#preview-cache-checks)
for the limits and the distinction between generation and viewing.

The desktop alone uses craft-ui docking, icon buttons/sections, toolbar fitting
and widget palettes, plus craft-dialogs queued native pickers (D105/D112).
The UI-only workspace controller holds stable panel IDs and permission-checks
layout actions. DockContent adapts existing panel bodies; catalogue edits continue
through the existing engine/sync workers. The browser cannot close, float or hide
behind tabs. Modal/pending-operation guards also block rearrangement.

A bounded, versioned workspace.json in the per-user application-data directory
remembers one arrangement across catalogues. Invalid settings fall back visibly
without overwriting the original; Reset Layout explicitly allows replacement.
A 500 ms debounce and atomic temporary-file replacement handle saves. Geometry
and visibility remain shell state, separate from catalogues and sync preferences.
Tests inject temporary paths or use in-memory workspace controllers.

Desktop Settings (D124) adds UI-only appearance and connection-preference sections.
The appearance controller reads bounded versioned settings.json beside workspace.json,
sets egui's System/Light/Dark preference and atomically saves explicit selections.
It survives catalogue switches; headless fixtures use memory or injected temporary
paths. Sync settings reuse the existing catalogue-bound .sync.toml helpers, with
an explicit save and draft-only editing. Session-only security paths live in the
active shell and are omitted from disk unless remembering is enabled. Commands,
network transfers and catalogue data remain owned by their existing layers.


Picker results carry typed intent and are applied only while the originating
interaction remains valid. Existing engine command dispatch and annotation/replica
permissions remain authoritative. egui/eframe and kittest remain at 0.37 with the
existing pinned egui/winit patches; no media dependency revision changes.

### Semantic search (D239)

The native `descriptions` build uses Immich's SigLIP 2 Base export in
`icatalog-media`. Rust `ort` loads each pinned ONNX graph from verified
in-memory bytes. The image encoder uses the full oriented preview resized
to 224 × 224 RGB. The text encoder lowercases, removes ASCII punctuation,
collapses whitespace and pads to 64 tokens. Both return unit vectors.
One text encoder stays warm across submitted searches in a process.

`semantic index` snapshots the same bounded asset identities as caption
generation. It checks the source hash and format-specific generator marker
and skips current [SQLite embeddings](schema.md#v13-image-embeddings-d240).
It can import an old D239 file when the catalogue, model, preview digest,
file checksum and vector validation agree. Otherwise it reads a verified
JPEG and releases the reader for inference. Under a writer reservation
it rechecks the open file, catalogue, asset UID, source and preview before
committing each result. Cancellation retains completed rows. Only standalone
and server catalogues can index. Replicas receive the rows through sync.

`semantic search` and default `find` stream up to one million current
vectors from SQLite and score by dot product. Searches need the text
encoder and tokenizer, with no access to originals or preview files.
On desktop a background command returns scores keyed by asset ID and
embedding checksum. Submitting another search or clearing it discards any
late result. Scope and sensitivity changes reuse the scores, even when
the current cutoff rejects every image. Within the same snapshot as paging, the engine
checks the catalogue ID and joins current source and preview references.
It compares unrounded scores to the inclusive minimum (D241), then keeps
up to 20 qualifying images in scope, breaking ties by ascending asset ID.
`AssetQuery` preserves that order and adds remaining literal hits by ID
before counting and paging. An empty visual-only result bypasses the asset
query because an empty ID list alone would select all assets. A fresh
search is needed for newly indexed previews.

The desktop saves non-default sensitivity in the optional `image_search`
field of `settings.json` using the same lock and merge as appearance and
originals protection. CLI overrides last one invocation.

For combined searches, desktop pages and CLI `--show-scores` project the
current description predicate alongside each asset in the same SQL query.
This catches overlapping matches even when a ranked ID or filename alone
satisfies the filter. The engine's `SearchMatch` combines those IDs with
the retained scores and Unicode case-folded filename and path matches
(D244). Details uses the last successfully loaded page and submitted query.
See [setup and limitations](development.md#semantic-search).

### Local descriptions (D161/D163/D164/D165)

The native `descriptions` feature enables CPU inference in `icatalog-media`. The
explicit setup example verifies pinned weights and a tokenizer for each
model. BLIP Base uses Candle Transformers. Florence-2 Base FT uses a Rust
DaViT encoder and BART language model built with Candle. It resizes the
whole frame to 768 × 768 and runs the detailed caption task with bounded
greedy decoding. SmolVLM-500M-Instruct uses Candle's SigLIP vision encoder
and Llama decoder. It resizes the entire frame to 512 × 512 and groups each
4 × 4 block of patches to produce 64 image tokens. The decoder receives these
inside a single chat turn. Greedy decoding stops at a likely sentence break,
the end of the assistant turn or 64 new tokens, whichever comes first.
Generation uses the local cache and verified, already oriented
JPEG previews. Generation checks the same format-specific generator version
as preview reuse (D233). No original file is opened. The desktop worker and CLI
dispatch the same `describe` command. Before generation the desktop worker
checks the open file identity, since a replacement copy can have the same
catalogue ID.

The engine snapshots asset IDs, UIDs and source hashes under a short read
transaction. It resolves manual or Smart membership at job start. Model
loading and inference run outside SQLite transactions. Each result takes
a fresh writer reservation, checks catalogue and Collection identity,
asset UID, source and preview hashes, then saves one record. Cancellation
between images preserves completed results. A retry skips current results
from the same model and pipeline unless the caller requests regeneration.
Details passes the displayed record for comparison before regeneration.
The writer rechecks the previous record after inference and avoids a write
when the new record is identical. The media layer resets decoder state
between images.

All builds can read descriptions. Catalogue queries match current text
before counting and paging, and the desktop shows it separately in Details.
See [storage](schema.md#generated-descriptions-d163) and
[setup and benchmarking](development.md#local-image-descriptions).

Browser inference and static NAS packaging remain open. For the proposed
People workflow, evaluate whether preview resolution suffices for small
faces in group photos. Keep face embeddings in local analysis storage
outside the synced SQLite file.

## 8. wasm constraints

Shared code targets `wasm32-unknown-unknown`, excluding CLI and server-only
parts. Browser compatibility remains unverified. The sync client's
`Transport` trait (D18) provides a boundary for a future browser transport.
The native HTTP dependencies and server module still need to be isolated
for a browser build. See [the browser backlog](roadmap.md#5-open-backlog).

## 9. Browser storage

**Open** (D3). The browser keeps a local copy and syncs over the same HTTP(S) API. Which storage holds the SQLite data (e.g. OPFS), and how `rusqlite` `bundled` (C code) maps to wasm, are undecided. See `docs/sync.md`.

## 10. Open questions

- Which application crate should own the future `ivc` import mapping?
- Command-registry API and param typing: RESOLVED (D12).
- Data-driven UI mechanism.
- Browser storage and SQLite-on-wasm approach.
- Whether the sync service is mandatory or also a share-file mode (see `docs/sync.md`).

## 11. Desktop client sync (D46)

Server → Connect to Server… selects a new local destination and dispatches the L3 `clone` command with `Context::for_destination`; a successful clone becomes the active catalogue. Server → Sync… dispatches the L3 `sync` command on the background worker. The UI depends downward on `icatalog-sync` and routes engine-first through both registries. It implements no transfer or conflict policy. Before sync the shell drops its old SQLite connection, replacing it with a temporary in-memory destination context; it blocks catalogue reads and editing while the worker runs. It reopens the on-disk catalogue afterward on success or error, invalidates caches and refreshes browsing/inspector state. A reopen failure offers a retry instead of continuing against the placeholder. Transfers prevent window closing until completion.

The modal retains inputs on errors and shows the complete command output, including deferred/offline results, backups and conflict keys. First sync of an untracked copy requires acknowledging the backup-first behaviour. Local sync preferences are an optional bounded UTF-8 `<catalogue>.sync.toml` file: read failures are visible, writes stage/flush/rename atomically, and failed preference writes are separate from transfer results. Successful clones and ordinary sync attempts remember their address; failed clones leave the current catalogue and its preferences untouched. CLI `--url` semantics are unchanged. No schema, protocol or new third-party dependency.

## 13. Desktop sync checks and recovery (D99)

Every browser refresh restores selected Collections by the UIDs displayed
before the operation, including Sync, Apply choices and sync, and staged
recovery (D186, D197). The sidebar and asset query share a SQLite read
transaction. Vanished Collections drop out of the filter, falling back to
all assets when none survive. A replacement that reuses a local row number
cannot inherit the selection or a Shift-click range anchor.

L3 exposes typed check, sync and conflict-resolution outcomes to the desktop
without changing HTTP protocol v2. `sync-check` is read-only against the
catalogue; `sync-resolve` lists/shows durable conflicts, records field choices
and applies recovery. The journal and required-sync latch live in a separate
bounded `<catalogue>.sync-state.sqlite` companion file, not in the catalogue
schema or snapshot. The UI's opt-in check-on-open preference, explicit
sync/read-only choice, read-only editing gate, progress and conflict workflow
remain L4 presentation and command dispatch. A required marker persists until
a successful conflict-free sync. Versioned `<catalogue>.sync.toml` settings
can remember token/CA file paths only when the user enables that option; token
contents are never persisted. Schema migrations and server protocol do not
change.

D172 keeps the keys of attempted uploads in the same companion. L3 compares
local undos with the verified server snapshot before replacement, including
when an upload reply was lost. See [retry handling](sync.md#conflict-policy-and-retries).

D151 records a server-deleted asset in the companion journal with its stable
key, local draft and bounded display name. The verified server snapshot
replaces the replica after backup. L3 validates the backup and UID when the
user accepts deletion, and L4 renders the saved draft and the single choice.
D230 extends this path to server snapshots missing a locally edited or new
Collection. The local draft supplies its name and full membership or rules.
L3 keeps the absence marker in the companion and validates the draft against
the backup. L4 uses the entity kind to describe the choice.

## 12. Sync transport security (D98)

For opt-in private issuance (D226), L3 `security::automatic` uses `rcgen` to
issue one server certificate and system randomness for a 32-byte token. The
dedicated server directory persists separately from the catalogue. Rustls
checks the issued certificate against the distributed CA and configured host
on each startup. The desktop stages both paths from a client folder together
and leaves credential loading to the existing transport.

L3 owns token-file loading, URL validation, TLS configuration and HTTP
authentication. L4 passes optional token/CA filenames through the existing
clone/sync commands. The desktop can reuse these paths during the catalogue
session and saves them across sessions only by explicit opt-in (D99/D124).
The server loads a token and optional PEM certificate/key at startup. Client
operations load their configuration before making requests. No credentials enter
SQLite, sync records, URL preferences or command output. The schema and protocol
remain unchanged.

Native transport uses Rustls with bundled public roots and optional additional
private CA certificates. Redirects are disabled and remote bearer credentials require HTTPS.
Literal-loopback HTTP supports same-host reverse proxies. Rejected authentication
and TLS verification return errors while preserving the local replica; offline
connection failures retain the existing deferred-sync behavior.

A root Cargo patch selects `vendor/tiny_http`, an excluded third-party source
dependency with original MIT/Apache-2.0 licences. It adds safe response-and-close
handling for rejected uploads, lazy request-body reads, bounded drain buffers and
fallible Rustls 0.23 PEM configuration. The byte-level sync codec and transactional
catalogue update path are unchanged. Patch details and attribution live beside
the source and in `ATTRIBUTION.md`. Native HTTPS, authentication, malformed
configuration and interrupted/rejected upload regressions run with sync tests.

## Stored-preview generation, removal and viewing (D101/D102/D167/D168)

The desktop sends `previews generate` to the background command worker. It
reopens the current schema without applying migrations. The engine verifies
the expected catalogue ID and any selected asset UIDs inside the transaction
before reading originals or writing previews. Whole-catalogue jobs visit
512 assets at a time. The existing scan channel carries progress and
cooperative cancellation. `Outcome::PreviewGeneration` supplies generated,
cached and unavailable counts while preserving the CLI summary.

Whole-catalogue and selection jobs use the scan result card. The viewer offers an
explicit single-asset job for missing previews, checksum failures and invalid
headers or dimensions. On success it reloads the same asset UID through
`preview`. The generator checks JPEG header dimensions before reusing
hash-verified cache entries. Before creating or repairing an external
preview, check original paths including aliases of the parent directory
and missing originals (D189). A bounded set of possible JPEG names avoids
repeated catalogue scans for ordinary destinations. Cancellation rolls
back SQLite changes and may leave external cache files for reuse.

For both generation and removal, the worker compares the file identity captured
by the open session with the file it reopened. A copy can share a catalogue
ID and generation. The removal dialog captures the scope and generation
before confirmation. The command rechecks the catalogue ID, generation and
any selected UIDs in the transaction before deleting preview references,
generator markers and unreferenced blobs. The command never deletes files.

The read-only `preview --id` engine command returns typed `PreviewImage` pixels, identity and dimensions. It reads only referenced SHA-256-verified embedded/external bytes through the shared preview store. `icatalog-media::decode_preview_rgba` accepts JPEG only with a 1920-pixel edge limit and a bounded decoder allocation; the engine checks dimensions against the reference. Stored orientation is already applied. No original media, migration, generation or network operation is attempted. The CLI opens a read-only Context and prints metadata. The desktop uses a read-only worker and keeps one texture, with Fit/100% viewing, scrolling, and Close/Escape. D102 adds an explicit Fetch preview control on editable replicas with an external reference. It dispatches the existing GET-only `sync --preview` command on a worker, then retries the read-only preview command. The initial request and retry both carry the selected asset UID, so reusing a row ID cannot display the replacement’s preview. Ephemeral security-file selections remain in the viewer; read-only and recovery states can view cache but cannot fetch because the current cache operation may write SQLite. CLI fetching remains available.

The desktop carousel (D178) snapshots the selected IDs, UIDs and display names
in browser order. Navigation changes the viewer index independently of browser
selection. Each slide uses the same UID-checked command and its own fetch
source. While a read is running, further navigation updates the target and
queues at most one read. The viewer discards the superseded result before
texture upload. Dismissal clears the queue and retains the running worker
until it finishes.

The UI-only `search_control` helper (D115) groups the browser TextEdit and the
magnifying-glass button, which exposes the accessible name Search. The helper
reserves field padding for the Clear search button and reports submit/clear
intent to the shell refresh path. Long text scrolls within the edit area, and
clearing restores edit focus. The shell snapshots the trimmed query only
on Enter, Search or Clear (D203). Catalogue refreshes, including worker
completion and navigation, reuse that query and preserve the editable draft.

Smart Collection rows use the already-bundled monochrome sparkle glyph as a
decorative marker (D116); manual Collections use a bundled briefcase glyph.
A 16-point icon sits at the left before the name for both types;
fixed icon/count slots leave the name free to truncate. The visible
`(Smart)` suffix is removed; accessible row names and
full-name/type tooltips retain the distinction. No model or command change.


### Grouped Smart Collection rules (D117)

`SmartExpr` is a typed All/Any/Predicate tree at L1. `SmartRules` retains its flat
fields as a compatibility representation and exposes a mutually exclusive
optional expression; conversion canonicalizes representable All groups into
legacy fields. JSON input/output is bounded and owned by the catalogue layer
(`serde_json`); engine commands accept `rules-json` instead of flat flags and
reuse catalogue validation and summaries. The native editor holds only draft
rows/groups and sends the same command parameters as the CLI.

Schema v9 stores a Smart marker and normalized typed nodes. Trusted SQL evaluates
leaf predicates and a bounded SQLite aggregate evaluates the group structure;
preview binds equivalent nodes through a CTE. Membership queries retain fixed
SQL shape, including unions of up to 32,000 selected Collections. The evaluator
does not parse JSON or re-enter the database per asset. No stored SQL or
materialized membership is introduced. Missing/corrupt rule structure is an
error. Limits are 128 nodes, eight group levels, 64 KiB encoded input and the
existing 1,024-byte text bound.

Migration preserves identities, revisions and replica baseline bytes. Rule
replacement is transactional and unchanged saves write nothing. Sync kind 4
carries grouped expressions; legacy-compatible rules retain kinds 2/3. Grouped
conflicts expose the whole Rules value independently of Name; persisted legacy
field choices remain supported only for representable flat rules.

Read-only legacy v6–v8 connections project their old flat rules through a TEMP
node view, preserving recovery-backup browsing without modifying the file.
Catalogues at v9 or later never use that fallback. Conflict previews keep compact
values; expandable full Rules details expose conditions beyond the preview.


Pending `snapshot_ready` recovery defers Context migration until the recorded
file generation/digest have been verified and the journal finalized. During
writable open, brief probes allow SQLite to roll back interrupted writes in
the catalogue and its companion before checking the recovery phase (D187).
The retained connection stays read-only while recovery is pending or the
companion cannot be validated. Migration resumes after successful recovery.


D122 keeps large-library browsing in the existing layers. The catalogue owns
filtered count and bounded asset-page queries. The native shell holds only the
current 512-row page and page-local selection, while its thumbnail worker
decodes bounded visible rows and returns pixels for UI-thread texture upload.
Import/Update commands report scan progress through a task-local Context sink;
the shell worker requests cancellation through an atomic flag. Command dispatch
rolls back the entire scan transaction if cancellation is observed. No schema,
sync transport or new command id is involved.

D139 extends `edit` with bounded multi-asset ids. One dispatch transaction applies
each edit to every selected asset, retaining independent annotation revisions for
sync. A catalogue aggregate query supplies common or mixed rating and label
values to the Details panel, which caches them for the exact selection.

The desktop checks for rating shortcuts after drawing the workspace so text
fields and menus get the first chance to handle input (D175). Grid and List
use the same selection regardless of Details visibility. As with inspector
edits, the shell attaches the selected asset UIDs and the engine verifies
them inside the `edit` transaction before changing any rating.
