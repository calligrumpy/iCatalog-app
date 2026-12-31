# iCatalog roadmap

Purpose: what is built, what is in progress, and what comes next, app-side. Crate map and layering live in `docs/architecture.md`; numbered decisions in `docs/decisions.md`; the format study in `ivc-file-research/AGENTS.md`. Status vocabulary: **Decided** (owner order), **Proposed** (breakdown), **Open** (unresolved). Every milestone must pass the workspace gate, `task ci`.

App-side crates that exist today: `icatalog-catalog`, `icatalog-media`, `icatalog-engine`, `icatalog-sync`, `icatalog-cli`, `icatalog-ui` (plus `ivc`, in `ivc-file-research/`).

## 1. Priority rule

**Decided:** format knowledge first, then the data model, then the interfaces. App-side order: schema, engine + CLI, sync, egui (desktop, then wasm); M4 was pulled ahead of M3 by owner request (D15). Crash-safety fixes outrank feature work (golden rule).

## 2. Done

- **Contact Sheets (D254)** — [Export a multi-page PDF](development.md#export-a-contact-sheet-d254)
  from the CLI or **File → Export Contact Sheet…**. The full applied search,
  manual and Smart Collection views support configurable paper size, orientation
  and grid dimensions. Headless checks cover desktop export across 513 results.
  A macOS CLI run with 15 CC0 RAW samples produced two inspected pages.

- **Synthetic iView samples (D250)** — [Generate selected files and a ZIP](iview-samples.md#generate-synthetic-samples)
  with references, checksums and an observation sheet. On macOS the full set
  produced 47 entries and the portable subset 42. Nine full-set entries
  imported into iCatalog and all nine produced previews.

- **On-demand RAW samples (D249, D251, D252)** — [Selective download and offline tests](media-corpus.md#on-demand-camera-raw-samples)
  cover 15 CC0 files on macOS. Thirteen use saved JPEGs, including a
  portrait Samsung DNG. Two DNGs exercise sensor conversion. The Canon
  EOS D60 CRW and EOS R CR3 both produce previews with a 1,920-pixel long
  edge. The OM-1 ORF now reports its original dimensions.

- **Desktop app icon (D234–D236)** — Home shows the SVG beside the iCatalog heading
  in the right pane. The same artwork supplies the window icon, macOS app,
  Windows executable and installer, and Linux launcher. Desktop builds and
  release builds automatically pick up changes to the SVG. Packaging checks
  that the artwork matches the executable. Recovery preserves tagged artwork.

- **Desktop menus (D169)** — File opens and closes catalogues and exports contact sheets (D254). Catalogue groups scans, results and whole-catalogue preview actions. Server groups connection and sync. View controls panels and layout. The native macOS and in-app menus share these groups. Headless interaction and visual checks passed. An in-process AppKit check verified all seven moved menu events. The macOS smoke test passed with Accessibility access, including opening and dismissing Contact Sheet setup. Saving through the native PDF picker remains unverified.

- **Folder operations and Protect originals (D146)** — CLI and desktop can create and rename subfolders and move originals within a single source. The engine preserves asset identity and records interruptions for explicit recovery. Recover and Cancel check the ID of the reviewed operation under the file-operation lock (D148). Desktop Settings, a launch flag and the Docker environment can protect originals while catalogue editing stays available.

- **Reveal originals (D145)** — the Grid and List asset menus can show an accessible original in Finder, Explorer or the Linux file manager.
- **Refresh a single asset (D144)** — Grid and List offer Refresh on the asset context menu. The CLI exposes the same command. Refresh checks the selected original and applies Update's metadata and thumbnail handling without scanning its folder.
- **Source management (D143)** — manage whole imported roots through the desktop Folders panel or the `source` CLI command. Inspection works on replicas. Rename preserves the label across reimport. Relink verifies originals and preserves asset identity, while Forget offers to keep entries in Unassigned or remove them from the catalogue. Importing a removed original gives it a fresh identity so an offline edit cannot overwrite its new annotations (D147).
- **About and release checks (D142)** — the desktop About window shows the installed version from Home or an open catalogue; an explicit Check for Updates action and catalogue-free `icatalog check-updates` command compare published GitHub releases by semantic version. Stable installations consider stable releases, while prerelease installations also consider prereleases. The request is bounded and timed out, and results link to the releases page without installing anything. Unit, CLI argument and headless UI checks cover the feature. A live CLI check on 2026-12-22 returned the [releases page](https://github.com/calligrumpy/iCatalog-app/releases) after the repository move. The live check did not exercise the native About menu.
- **Desktop catalogue home (D135)** — no-argument launch shows New, Open and a local recent-catalogue list in a two-column layout; recent rows highlight on hover. Explicit paths and Finder documents open directly. Headless checks cover the home controls and recent selection, with reviewed visual snapshots.
- **Close to Home (D136)** — File → Close in native and in-app menus releases the current catalogue and returns to Home; pending work and drafts block closing. Headless checks cover the menu, guard and recent reopen.

- **M0 housekeeping** — repo under git; root `.gitignore` (`target/`, `log/`, `*.sqlite`, `*.icatalog`); `crates/*` workspace members; `log/devlog.md` (local, gitignored).
- **Shared Clippy policy (D155)** — all workspace crates, including `ivc`, inherit the panic lints and use one root `clippy.toml` for test allowances. The CI gate checks all targets, including executable examples.
- **Development agents (D59/D120/D132/D149/D150/D153/D225)** — ten project-scoped Codex roles in `.codex/agents/` cover legacy-format research, media formats, catalogue/sync, native UI, release/deployment, independent change, codebase, accessibility and security review, and test coverage and verification. [Security review](agents.md#choosing-a-reviewer-d225) is a separate pass on explicit request. Roles run on demand and do not change feature priorities.
- **M1 schema** — `icatalog-catalog`: [schema and migrations](schema.md) through v12 (D198), the model + CRUD for every table (including `source` with device provenance and source-rooted folders, D21), `AssetQuery`/`CatalogStats`; round-trip, FK-cascade, constraint, raw-bytes, migration and never-panic tests. The one open piece — the `ivc` import mapping — is M2 work, not schema work.
- **Native platform qualification (D121)** — expanded migration/media/engine suites passed on Windows x64/ARM64, macOS ARM64, desktop Linux x64 and NAS musl x64/ARM64, alongside grouped Collection container persistence and three Linux package installation checks. [Evidence and limits](development.md#current-platform-qualification-d121). This covers builds, synthetic tests and packaging; browser, real-library benchmarks and native Windows/Linux GUI interaction remain open.
- **Desktop Settings (D124)** — Appearance System/Light/Dark with computer-local persistence; explicit per-catalogue connection settings, opening-check and opt-in security paths; native menu and Command-comma shortcut. Saving preferences does not start sync.
- **Browsing and scan responsiveness (D122)** — 512-item desktop paging, background visible-thumbnail decoding, and per-file Import/Update progress with cooperative cancellation and transactional rollback are implemented.
- **Scan completion (D134/D141/D167)** — Import, Update and batch preview generation results appear in a dismissible desktop card and remain available through Catalogue → Last scan result for the current catalogue. macOS, Linux and both Windows architectures can request a short system alert when the window is in the background. Windows delivery uses a shared per-user app ID for MSI and portable builds; visible toast display needs a logged-in desktop check.

Desktop asset context menus can open an accessible original in the system default application (D126); double-click continues to show the stored preview. The read-only `original <catalogue> --id <asset>` command reports an accessible local path. Open With adds computer-local preferred applications managed in a Settings table with editable names and paths (D127/D128), plus an Other… chooser or native application picker.

## 3. Implemented milestones and remaining gaps

- **Vector graphics (D247–D248)** — [Static SVG rendering and saved CorelDRAW
  and FreeHand MX thumbnails](media-support.md#vector-graphics) work in Import,
  Update, Refresh and Generate Previews. Synthetic tests cover all three.
  One [FreeHand MX sample](media-corpus.md#freehand-mx) also passed CLI
  import and offline viewing.

- **InDesign previews (D237)** — [Saved JPEG extraction](media-support.md#indesign-documents-and-templates)
  for `.indd` and `.indt`. Real InDesign 20.3 and 21.0 documents supplied
  grid thumbnails and offline previews. An older file without a supported XMP
  preview was skipped.

- **M2 engine + CLI** — *landed:* the `icatalog-engine` command registry + `dispatch_guarded` panic guard; the `icatalog` commands `init`, `open`, `import` (D13, now source-rooted folders with `--kind`, D21), `list`, `find`, `contact-sheet` (D254), `status`, `update` (D14, offline sources are not marked missing, D21), `edit` (D16), `previews` generation, removal and storage actions (D20/D44/D167/D168) and `collection` actions including delete (D25/D125 and later Collection decisions; `list`/`find --collection`); the layer test; `icatalog-media` raster ingest (`image`), EXIF (`kamadak-exif`) and grid thumbnails; per-reason skip reporting in `import`/`update`; the adversarial-params fuzz test (`crates/icatalog-engine/tests/adversarial.rs`); non-UTF-8 OS arguments are handled without a CLI panic (D61). *Open:* legacy `.ivc`/`.mpcatalog` import (deprioritised) and the PICT pixel decoder (`ivc` work, tracked in `ivc-file-research/AGENTS.md`).
- **M4 egui (desktop)** — *landed:* `icatalog-ui`, a thin native egui shell (D15) that browses assets, shows a stored thumbnail + metadata, edits rating/category/keywords, and dispatches `init`/`import`/`update`/`edit`/`collection`/`contact-sheet` as engine commands. The left panel has a source-rooted folder tree grouped under collapsible device headers (D21; selecting a device shows all its sources' assets), the centre a grid/list view with search, and the right a details panel. Selecting a folder includes all descendants, including collapsed branches, and search narrows the subtree (D43). Manual Collections can be created through the sidebar's New Collection modal (D26), show catalogue-wide asset counts (D30), and are selected in the sidebar, with grid/list drag-and-drop (D27), multiple asset selection and tri-state collection membership checkboxes in the context submenu (D29). Shift-click ranges and Ctrl/⌘-click toggles combine selected collections without duplicate assets (D28). *Open:* the wasm build (trunk + wasm-bindgen; compatibility remains unverified).
- **D139 multi-asset annotations** — *landed:* Desktop Details supports rating, category and keyword addition for multiple selected assets through one atomic edit command. Shared values are shown directly and differing values are marked Mixed. Category and Keywords have separate fieldsets for single and multiple selections. The CLI accepts `edit --assets` for the same operation.
- **D152 color categories** — *landed:* assign or clear one of ten named colors for the current selection in Details or the Grid and List context menus. Grid and List show the assigned marker. Smart Collections match a chosen category. The CLI retains `--label` with IDs 0–10. Schema v11 preserves existing assignments and revisions.
- **M3 sync** — *landed (D20/D44/D125):* protocol v2 server-authoritative catalogue sync, direct `clone` setup without a manual copy (D45), desktop Connect/Clone and explicit Sync dialogs with remembered local addresses (D46), revision-checked rating/label/keyword and Collection uploads including replica-originated deletion, an embedded replica baseline, idle no-ops, draft backups for recoverable conflicts and idempotent lost-response retry. D172 preserves offline undos across interrupted uploads and checks them against the verified download. Divergent values require conflict review. Snapshot POSTs are retired. Server data writes advance generation transactionally; consistent downloads are checked for integrity, foreign keys and header/database agreement before backup and replacement. Collection UIDs distinguish concurrent creations; v10 tombstones protect deletion retries. Explicit `previews status|generate|remove|external|embed` manages oriented 1920-pixel JPEGs with embedded/external storage; referenced previews are fetched using GET only and verified/cached by SHA-256. Replica media writes are blocked; annotation/Collection editing stays available. NAS packaging includes static archives (D58) and Docker/Compose (D60). Both NAS archives shipped in v0.2.0. D162 adds incremental catalogue pulls with automatic full fallback between compatible peers. D230 adds [recovery for conflicting Collections absent from the server](sync-user-guide.md#if-a-conflicting-collection-is-absent-from-the-server). *Open:* automatic background sync, external preview garbage collection and container publication. D100 supplies systemd service setup; D101 supplies stored-preview viewing.
- **D99 sync safety workflow** — *landed:* catalogue-ID-bound `.sync.toml` preferences with opt-in check-on-open and optional token/CA path remembering; local recovery inspection before server checks; explicit Sync now/Browse read-only choice; durable required-sync latch; byte-counted progress; typed `sync-check`/`sync-resolve`; and field-level conflict choices with transactional Apply and immediate retry. Companion SQLite journal records conflict drafts/choices and staged replacement identity/digest so interrupted recovery can verify before install. Resolver sessions return bounded pages (maximum 200), readable names, changed local/server fields and shared fields; `show`/`choose`/`apply` require the current session ID. Each changed choice returns a new ID covering all pages (D184). `list` reports interrupted recovery phase; `recover` explicitly resumes a verified `snapshot_ready` stage without retrying the network transfer. Desktop routes phases to Resume interrupted sync, Sync now, or Apply saved choices and sync. Token contents are never persisted; no schema/protocol change or deployment. `task ci`, `task ui:visual`, native macOS `task ui:smoke` and independent recovery review passed. D151 adds recovery for offline annotation drafts on server-deleted assets. The resolver requires an explicit server deletion choice, and the backup retains the draft. Details: `docs/sync.md`.
- **Media breadth (D8/D17/D104/D105/D232/D253)** — *landed:* EXIF-oriented raster/RAW thumbnails, first-ingest annotations from embedded XMP and [read-only sidecars](media-support.md#xmp-sidecars), extraction-first Craft media adapters and basic RAW conversion fallback. PSD/PSB, KRA/ORA, Affinity, PDF/Illustrator/EPS and saved PhotoCraft/VectorCraft renditions share Import/Update/Generate. Conventional and compact HEIC and AVIF stills support primary image decoding, metadata and stored previews. The grid can also use linked thumbnails. [Coverage and limits](media-support.md). *Open:* other D103 families/variants; video; broader camera fixtures; browser qualification and representative media-library benchmarks. Interactive RAW editing remains out of scope.

Smart Collections (D35/D117) are implemented in the catalogue, engine/CLI and desktop: bounded All (AND)/Any (OR) groups across format, capture dates, camera/lens, rating/category, keyword and filename/path text. Rules and groups can be added, removed and nested; repeated fields are supported. Format lists (D109) remain alternatives within one rule. Schema v9 migrates existing rules to equivalent All groups. Live previews, membership/counts and mixed collection unions use one matcher. CLI `--rules-json` and `rules --output json` provide grouped input/export; legacy field flags retain AND behavior. Sync uses a distinct grouped-rule record and preserves old baselines. NOT remains outside the rule editor.

**Collection conversion (D231)** works in the CLI and desktop. Manual
Collections can adopt live rules. Smart Collections can save their current
catalogue-wide matches as manual members. Both actions keep the name and UID.
Sync resolves differences in kind by choosing one complete definition.
See [Collection workflows](development.md#manual-and-smart-collections).

Smart Collection previews (D37) show a live catalogue-wide match count and readable grouped AND/OR summary in Create/Edit Rules before saving. The CLI opens the catalogue read-only for `collection preview-smart`, leaving pending migrations and generation untouched. Background previews debounce typing, discard stale results and report invalid rules/read errors; long summaries scroll while fields and buttons remain visible in 800×600 windows. D117 adds the grouped storage and sync representation.

Grid and List asset menus support keyboard and AccessKit activation, including toggling manual Collection membership (D154).

All collections can be renamed (D36) through `collection rename` or the sidebar's right-click Rename… modal. Renaming preserves ids, membership, rules, counts and active selections; failures retain the entered name for retry. No schema change.

Smart Collection names and rules can be edited together (D38) through the shared editor and optional `set-rules --name`. Double-clicking a Smart Collection selects it and opens Edit Rules; Save/Enter commits both changes atomically. Invalid input/failures retain the draft; pending commands block opening another editor. Normal Collections open Rename on double-click (D41). macOS double-click timing follows the system preference with a 500 ms fallback (D39); slower-click and batched-input regressions supplement the original fast-click tests.

Smart Collection selection stays stable between double-clicks (D40): only plain-click deselection of an already selected smart row is deferred until the double-click interval expires. New selections and modifier gestures remain immediate. D41 extends the same behavior to normal Collections, whose double-click opens Rename with the current name selected. Tests assert collection and asset selection between clicks and cover cancellation of obsolete toggles, rename/Enter/cancel/reopen and busy guards.

D23 hardening is implemented: atomic SQL writes per engine command, reported UI refresh/startup errors, background import/update/edit/collection, visible-row rendering and bounded thumbnail caching. Regression coverage includes partial writes, panic/commit rollback and 10,000-row viewport bounds; `task test:scale` adds opt-in generated-image and sync workloads. D122 adds 512-item desktop paging, asynchronous visible-thumbnail decoding, and per-file Import/Update progress with cooperative cancellation and command rollback. Representative RAW-library benchmarks remain open.

D24 UI checks exist: real-widget interaction/persistence tests in the workspace gate, opt-in GPU screenshot comparisons (including populated/multiple collections, creation modal, context menu, drop target and long-name collection counts, D25-D30), and a separately invoked native macOS menu/picker-cancellation/quit smoke test. Regression coverage includes membership-cache invalidation and busy/read-error handling, count/name spacing and rectangle selection while scrolling. D130/D131 adds touchscreen swipe scrolling from Grid/List assets and gaps, with native event batching covered by headless regressions. Tests also cover repeated swipes, rapid taps, cancellation/focus loss before the deferred press, and mouse dragging after touch. Owner retry on Windows reported improved one-finger scrolling; broader physical touchscreen qualification remains open. D96 resolved six Linux screenshots that differed from reviewed baselines by at most two channel levels, using measured Linux-only tolerances of 1.0 or 3.0 while retaining 0.6 elsewhere, zero failed pixels and unchanged baselines. The hosted workspace, visual and Windows hard-link checks passed. Self-hosted native workflow execution and native Windows/Linux GUI interaction coverage remain open; D121 completed native build, synthetic-test and package qualification.

PRs, manual runs and normal release builds run the workspace gate on Windows x64, macOS ARM64
and Linux x64. The [Windows and macOS gates passed](development.md#automated-ui-checks)
on 2026-12-13. Native Windows/Linux GUI interaction remains unverified. The
engine rescan test target avoids Windows installer-name detection, and
absolute-path UI fixtures use platform-native temporary directories.
D227 extends the measured Linux screenshot tolerances to the dark and
light unavailable previews and the dark preview removal dialog.

The native Update smoke timeout is resolved: the test uses a unique temporary app identity with guarded PID targeting to avoid confusing another running iCatalog, and waits for foreground/menu readiness and picker dismissal. Three consecutive final local smoke runs passed Update persistence, Import cancellation and Command-Q; the workspace gate passed. Automation stage logs now survive failures/timeouts. Self-hosted native workflow execution remains unverified.

List rows (D32) show thumbnails plus filename/rating/captured and modified dates/filesize; document/camera/lens/focal length; dimensions/colour/ICC profile. List uses the browser pane width and horizontal scrolling in narrow windows. Details is initially visible, with visibility shared across Grid and List (D112). Import/update capture supported source colour information, and Update fills older entries without regenerating unchanged thumbnails. RAW source colour remains unavailable rather than inferred from its preview. Tests cover layout, missing metadata, edit refresh, profile removal/backfill/reopen and narrow/list visual baselines.

Collections fill their own resizable dock panel (D112, superseding D49), with scrolling for long lists and retained per-Collection member counts. The standalone asset-total footer and separator are removed. Checks cover short/tall windows, later-row selection after scrolling and populated-list screenshots.

Folders navigation fills the available sidebar width (D42), including All/Unassigned, device headers and indented folder names. Disclosure arrows remain separate; long names truncate with hover text. Headless checks cover right-edge selection, nesting, collapse/reopen, both themes and display scales; screenshots cover device headers in both themes.

Folders and Collections now occupy independently resizable dock panels (D112), each with its own scrolling. All/Unassigned remain fixed above the folder tree. A headless 800×600 check scrolls to late rows in both lists and selects them.

Details inspector and app dialogs have roomier local text layouts (D47): inset inspector content, larger line/section gaps, wrapping annotation controls and vertical scrolling; wider Collection/Smart rules/Connect/Sync dialog margins and field/button gaps. Rename/Edit Rules place Name beside its field, with Name outside the scrolling editor in Edit Rules. Smart rule fields/actions still fit at 800×600. Tests cover both themes/display scales, scrolled keyword editing and long sync diagnostics; screenshots include metadata and the scrolled inspector. Sidebar, grid/List and native OS picker spacing are unchanged.

Edit Rules has a reusable Rules fieldset around the scrollable grouped rule editor (D48/D117), with accessible grouping and a legend in the border. Name, match preview and actions stay outside. Input alignment and 800×600 fit are preserved; both themes/scales and grouped rule editing are covered. Creation uses the same grouped editor; Rename retains its compact layout.

App dialogs have top-right X close controls through a shared heading component (D50). They use existing Cancel/Close semantics, discard unsaved drafts and disable closing during pending saves/transfers. Checks cover placement, pointer/accessibility activation, error/result dismissal and busy guards; screenshots cover each modal.

Details inspector paths truncate in the middle through the shared `middle_ellipsis::label` component (D51), retaining both ends on one line and the full path on hover and for accessibility. Measured-width, Unicode, narrow-layout and Grid/List inspector checks cover both themes/display scales; screenshots cover long paths in both themes.

Details file sizes use the same shared human-readable formatter as List (D52), with binary units, one decimal place above bytes and explicit unknown values. Unit-boundary/hostile-value tests and inspector theme/scale checks cover the display; stored sizes and CLI output are unchanged.

Details exposure seconds are concise through shared `formatting::exposure_time` (D55): trim to two decimal places, preserving two significant digits for exposures below 0.01s and removing redundant zeros. Invalid values remain explicit; tests cover extremes, real inspector display and preserved stored precision.

Smart rules also support an optional inclusive Maximum Rating (D57) in Create/Edit Rules and CLI `--max-rating`. Either bound can stand alone; 0 includes unrated assets, equal bounds select an exact rating, and legacy CLI flags reject inverted ranges without changing stored rules/name. In D117 grouped expressions, bounds are independent predicates; contradictory All bounds match nothing. Schema v8 preserves existing rules/UIDs/revisions/baselines; sync extends Collection records while retaining old baseline decoding and safe refusal by older servers. Tests cover migration/rollback, shared queries/previews, CLI, sync/conflicts and both-theme 1×/1.5×/2× editing. D117 replaces the fixed rows with a scrolling group editor that retains 800×600 usability.

Ratings use reusable five-star components in List, Details and Create/Edit Smart Collection rules (D56/D57). List stars are display-only. In Grid and List, Ctrl+1–5 or Cmd+1–5 sets the rating for one or more selected assets even with Details hidden (D175). Editors support pointer and keyboard selection and clearing, preserving unrated assets and the distinction between no bound and an explicit zero bound. Existing edit and collection commands persist changes.

Details and List share regional date/time display (D53/D54) with numeric regional date order, padded day/month, full years and an at separator before the system-format time: Foundation on macOS, native user formatters on Windows, and locale-environment settings on Linux. Modified uses the system local zone; Captured preserves its stored camera-local wall time. Invalid values remain explicit, the display cache is bounded and refreshed, and UI fixtures use deterministic regional settings. Tests cover regions/clocks, offsets/DST semantics, invalid input and native macOS output. Stored dates, search/sort and CLI behavior are unchanged; native Windows/Linux runtime verification remains platform-specific.

Desktop typography (D119) follows PhotoCraft Pro: Inter regular 12 pt body/buttons/List metadata, Inter semibold 15 pt headings, small text 10.5 pt and JetBrains Mono 12 pt monospace. Normal width/tracking replace D118’s expanded display face; glyph fallbacks and packaged OFL notices are retained. Desktop legibility (D33) retains stronger normal/secondary/selection contrast in both themes, hinted glyphs without fractional variants, and roomier rows. Native display scaling is preserved. Layout checks cover both themes at 1×/1.5×/2×; light and Retina List screenshots supplement existing baselines.

Desktop release automation (D34/D133/D137/D228/D229) builds Windows x64 and
ARM64 ZIPs and MSIs, a macOS ARM64 app and CLI archive, and Linux x86-64
Debian, Fedora and Arch packages. D58 adds static NAS CLI archives for
x86-64 and ARM64. macOS Intel and universal builds are out of scope.
Developer ID signing, notarization and Windows publisher signing remain open.

[Create draft release](development.md#github-actions-triggers-d228) sets the
Cargo versions on the selected branch, tags the release commit and runs the
hosted checks. Drafts saved directly in the Releases editor need a manual
build. Hosted validation covered the version update, all ten packages,
Windows installer and Linux installation checks, draft upload and download
verification against `SHA256SUMS`.

After verification, `task release:publish` publishes the existing draft by ID
(D160). The automatic read-only build after prerelease or stable publication
remains unverified. Explicit recovery allows replacing assets or uploading
to a published release. Hosted recovery and the Arch metadata regression
have passed.

New catalogue filenames prefer `.icatalog` (D89). Linux desktop packages and
the macOS bundle register that extension; Finder cold/running open events
switch the native desktop to a verified existing catalogue (D97). The Windows
ZIP includes an opt-in per-user registration helper for Open with and Default
apps; Windows retains the user's default-app choice. Existing `.sqlite` names
remain supported and are verified from their contents before migration.

Docker/Compose NAS packaging (D60) exists for x86-64/ARM64 static CLI builds. The scratch image uses a non-root numeric user and a minimal generated build context. Compose persists the catalogue directory, mounts media/rootfs read-only, injects init for stop-signal forwarding and defaults to loopback publication. `serve` refuses missing catalogues without SQLite creation; initialization/import remain explicit. Disposable runtime checks cover previews, permissions, clone/edit/Collection sync and persistence after server replacement; native CI also exercises the supplied Compose lifecycle. [Native Docker and Compose checks](nas-docker.md#verification) passed on both architectures. Registry publication remains open. D100 supplies a systemd unit and manual setup guide; an automatic installer is not implemented.

HTTPS and shared-token authentication (D98) protect native server and client
connections. Serve accepts a PEM certificate/key pair and optional token file;
clone/sync accept token and private-CA files, including desktop file selection.
Credential-bearing remote connections require HTTPS; literal-loopback HTTP supports
a local TLS reverse proxy. Certificate verification and redirects stay strict,
failed credentials preserve local work, and no secret enters catalogue snapshots
or URL preferences. D226 adds [optional private HTTPS](nas-docker.md#automatic-https-for-a-private-nas)
with first-run certificate and token generation, a persistent Compose mount
and a desktop client folder picker. Local CLI restart and rotation tests,
desktop checks and Podman Compose configuration passed. [Hosted Compose checks](nas-docker.md#verification)
verified authenticated HTTPS after service replacement on x86-64 and
ARM64. Automatic renewal, public certificate
issuance, user accounts and desktop secret storage are not included.
The vendored HTTP dependency has
bounded rejected-upload handling and fallible TLS configuration. Native ARM64 Linux
static build, archive smoke and HTTPS/authentication/sync checks passed at `36bf941`
on 2026-11-13. [Hosted TLS validation](nas-docker.md#verification) passed
on native x86-64 and ARM64, including authentication, sync, static archive
checks, artifact uploads and the Docker and Compose lifecycle.

D100 adds a non-root systemd unit with token-protected loopback HTTP, an optional HTTPS drop-in, and explicit installation/upgrade/removal instructions. D101 adds double-click/context-menu stored-preview viewing with Fit/100%, background bounded decoding and read-only access. Space opens a single stored preview (D176) or a carousel of the selected assets in Grid or List order (D178). Left and Right wrap around the selection, as do the triangle buttons centred on each side of the preview (D179). The viewer centres the filename below the image and the carousel position in the footer (D180). Fit and 100% centre the preview wherever it fits and preserve scrolling at full size (D177). Opening the viewer never loads originals or fetches automatically. D102 adds an explicit Fetch preview action to eligible replica viewers. D167 adds explicit generation for the entire catalogue, Grid/List selections and a missing or damaged preview in the viewer on editable standalone or server catalogues. Generation supports progress and cancellation. D168 adds confirmed removal for the entire catalogue or selected assets. Grid thumbnails, shared previews and external files are retained.

D112 adds the saved Craft workspace: independent Folders, Collections and Details
panels, movable/tabbed/floating inside the main window, with View → Panels and
Reset Layout controls. Grid/List stays protected in the centre. D119 supplies
the current typography at the existing Craft pin; toolbar overflow and
WidgetPalette extend shared-component use. One bounded local workspace file follows catalogue switches;
invalid settings are preserved with a visible fallback. Native detached windows
and named presets remain outside scope.

D113 styles that workspace with PhotoCraft/LightCraft-inspired charcoal/silver
surfaces, recessed inputs, neutral thumbnail cards/selection and accessible
Grid/List icon controls. D119 subsequently updated typography; command paths
and the Craft pin remain unchanged. D124 adds a persistent System/Light/Dark choice in Settings.

D114 extends the desktop styling to the Folders hierarchy: unboxed disclosure
chevrons, original monochrome icons and aligned branch/leaf indentation, retaining
separate expansion/selection targets and keyboard controls.

D116 identifies Smart Collections with the bundled monochrome sparkle icon in
place of the visible `(Smart)` suffix. Accessible names and tooltips retain the
type, and member counts keep their reserved space. Manual Collections use a
matching bundled briefcase icon.

The workspace now meets the window edges and menu/status bars without an outer
margin; panel content insets and docking resize handles remain.

## 4. Next

Close the remaining M2/M3 gaps listed below. Legacy
catalogue import remains deprioritised. Install `wasm32-unknown-unknown` if
needed and run the first wasm check before claiming browser compatibility.

D121 native build/package qualification and D122 browsing/scan responsiveness
are complete. Remaining validation work is representative media-library
benchmarking, broader fixtures, browser qualification and native Windows/Linux
GUI interaction. Automatic background sync remains a future backlog item;
it is outside the completed D20/D44/D98/D99 scope. The owner sets the order of
these remaining tasks.

## 5. Open backlog

- Engine/CLI: automatic volume identification. Legacy `.ivc`/`.mpcatalog` import mapping and PICT pixel decoding remain deprioritised.
- Legacy compatibility covers [all iView media families](iview-formats.md),
  including custom types. Track preservation of offline entries and saved
  thumbnails separately from reading, viewing and playing the originals.
  Testing the generated inputs in iView, saving mixed catalogues, verifying
  the generator on other hosts and [testing UTM guest automation](iview-samples.md#plan-utm-automation)
  remain open.
- Media: video and broader D105 coverage/fixtures. Remaining creative-document families are listed below.
- RAW samples (D249, D251, D252): broader camera coverage, camera-recorded
  orientation 8, rotated originals without usable previews, colour accuracy and a live
  raw.pixls.us rsync check remain open.
- Validation: representative media-library benchmarks, native Windows/Linux GUI interaction and self-hosted native workflow execution. D121 native build/package qualification is complete.
- Distribution: container registry publication, macOS Developer ID signing/notarization and Windows publisher signing.
- Sync: automatic background sync; automatic GUI preview fetching and external preview garbage collection; share-file mode vs a mandatory service. D125 completes replica-originated Collection deletion.
- cargo-deny. `ATTRIBUTION.md` records the patched HTTP dependency (D98), Craft libraries/forks and embedded font/profile notices (D105) and Heifer (D232).
- `xtask` (`layers`, `ci`).
- Browser: install `wasm32-unknown-unknown` if needed, run the first wasm check, decide local SQLite storage and build/qualify the shared egui browser client.

### Local image descriptions and People (D161, proposed)

1. **Searchable descriptions.** Add an explicit Generate descriptions action
   for selected images or a Collection, shared by desktop and CLI. Use oriented
   catalogue previews where available. Show and search the generated description
   separately from the existing caption. Make batches resumable so users can
   work through an entire catalogue and skip current results.
2. **People.** Detect and group faces locally. Let users name a group and
   confirm or reject suggested matches. One image can include several people,
   and uncertain matches can stay unassigned. Keep face-matching data on the
   machine running analysis. Sync only confirmed person tags once their
   representation and edit rules are defined.
3. **Optional hosted descriptions.** Consider a bring-your-own-key provider if
   local caption quality or throughput leaves a clear gap. Show what will be
   sent and any usage costs before the user starts a hosted batch.

Start by comparing caption usefulness, invented details, memory and batch
throughput on Apple Silicon and a CPU-only NAS. Model choice and cross-platform
qualification are open. See [D161](decisions.md#d161--local-image-descriptions-and-people)
and the [proposed architecture](architecture.md#proposed-image-analysis-d161).

### Creative-document thumbnails and Craft adoption (D103–D105)

D105 implements the shared extraction/render adapter, exact dependency pins,
generator invalidation, GUI components and queued native pickers. See the
[implemented support matrix and limits](media-support.md). Current first-page PDF
rendering does not extract `/Thumb`; source documents without a usable saved image
still need a supported fallback. No full layer, vector or page fidelity is promised.

D174 implements [Moko saved PNG extraction](moko-format.md) for the observed
`mokobrush` version 25 manifest. One v1 sample passed export comparison,
CLI import and offline preview verification.

Remaining work:

- FreeHand support covers the observed MX wrapper with a saved JPEG. Older
  versions, other wrappers and drawings without a usable thumbnail remain open.
- Verify [Inkscape SVG](media-support.md#svg-and-inkscape) with files saved
  by Inkscape. The current layer and metadata check uses a synthetic drawing.
- Verify CorelDRAW with real RIFF and ZIP drawings. Files without a saved
  thumbnail, compressed SVGZ and embedded images in SVG remain unsupported.
- Additional Moko versions, codecs and files without a usable saved preview.
- InDesign templates, multi-page saves and additional versions need more real
  samples. Documents without saved previews still lack a rendering path.
- D111 implements `.procreate`/`.procraft` saved
  QuickLook PNG extraction for observed document versions 1/2 and orientations
  1/4; broader versions, orientations and missing-preview files remain open.
  D110 implements saved full-canvas
  `.ptg` PNG extraction for one observed ArtRage Vitae layout; broader versions,
  missing full-canvas images and layer rendering remain open. D108 implements `.reb` saved
  canvas PNG extraction for the observed format-8 subset, validated with one
  8.3.4 document/export pair; broader versions and variants remain open. D106
  implements saved `.clip` canvas PNG extraction with one supplied v1 sample validated; additional
  versions, multi-canvas/animation files and missing-preview variants remain open.
- Broader camera and application-version fixtures, including new Affinity generations.
  D107 provides a separate optional sample repository and `task test:corpus`;
  the corpus checker supports the supplied CLIP v1, Rebelle 8.3.4, ArtRage Vitae, Moko v1
  and owner-authorized ProCraft 0.8.0 examples. Private third-party Procreate
  artwork is excluded from commits and fixtures.
  Redistribution rights and corpus CI remain open.
- Additional PSD compression/colour modes and format-specific renderers where useful.
- PDF embedded-thumbnail extraction and broader text/font/scanned/encrypted-file fixtures.
- Browser/wasm qualification and representative native media-library benchmarks; D121 covers native builds, synthetic tests and container lifecycle.
- Stronger total decode memory/time isolation. D122 already supplies per-file Import/Update progress and cooperative cancellation between filesystem entries and media operations; interrupting an active decoder remains outside that guarantee.

Conversion runs only where originals are accessible; replicas retain stored-pixel
sync. There are no interactive RAW recipes or original-media transfers.

## 6. How priority is decided

The owner sets priorities. Record new decisions in [the decision log](decisions.md)
and keep this roadmap current. Crash fixes take priority over features.
Follow the [completion checks](../AGENTS.md#7-before-you-finish-a-task) when
reconciling completed work and remaining gaps.
