# iCatalog project instructions

Read this guide first, then the docs for the work at hand. Paths are relative to
the repository root. For legacy format work also read
[the nested guide](ivc-file-research/AGENTS.md) and
[the format spec](ivc-file-research/docs/ivc-format.md).

iCatalog is an open-source, clean-room rebuild of the iView Media Pro media
catalogue and organiser. The primary interface is the `icatalog` CLI, with a
native egui/eframe desktop app. **Rust only.** Never add JavaScript, TypeScript,
Tauri, Electron or a webview framework, including in build or packaging steps.
The planned browser client uses the same Rust model and commands.

- Spell **iCatalog** this way in prose and Cargo descriptions. In Rust use
  `icatalog_catalog::APP_NAME` for user-facing titles and messages. Keep machine
  names lowercase, including binary, crate, file and identifier names.
- Our catalogue is SQLite. Prefer `.icatalog` for new files, support existing
  `.sqlite` files and verify contents and identity before migration (D89).
  Legacy `.ivc` and `.mpcatalog` are import-only. The standalone parser exists,
  with application import still planned.
- Study behaviour and on-disk formats only. Never copy code or assets from
  iView, Microsoft Expression Media or Phase One Media Pro. Third-party assets
  and copied dependency source require a permissive licence and an entry in
  [ATTRIBUTION.md](ATTRIBUTION.md). Retain vendor licences and patch notes.

## 1. Orientation

At task start, identify the relevant milestones and backlog entries in the
[roadmap](docs/roadmap.md). When picking work, check the owner's priorities
there and the latest “Still open” notes in `log/devlog.md`. Fix crashes first.
Check the current code and tests before describing anything as implemented.

| Work | Read |
|---|---|
| Design and priorities | [Decisions](docs/decisions.md), [roadmap](docs/roadmap.md) |
| Crates, command dispatch, UI boundaries, browser plans | [Architecture](docs/architecture.md) |
| Build, test, run, debug | [Development](docs/development.md), [Taskfile.yml](Taskfile.yml) |
| CLI and desktop behaviour | [CLI reference](docs/development.md#cli-command-reference), [desktop workflows](docs/development.md#4a-driving-the-gui) |
| Catalogue model and migrations | [Schema](docs/schema.md) |
| Replication, conflicts, recovery | [Sync protocol](docs/sync.md), [user guide](docs/sync-user-guide.md) |
| Media, format-specific studies and fixtures | [Media support](docs/media-support.md), [corpus](docs/media-corpus.md) |
| Static CLI, releases and deployment | [Packaging](docs/development.md#8-release-builds-and-packages-d34-d133), [NAS service](docs/nas-service.md), [Docker and Compose](docs/nas-docker.md) |
| Delegation and review | [Development agents](docs/agents.md) |

## 2. Workspace and commands

One Cargo workspace covers `ivc-file-research/crates/ivc` and `crates/*`.
Dependencies may only point to lower layers. Register new crates in
[the layer test](crates/icatalog-cli/tests/layers.rs) and inherit workspace
lints with `[lints]` and `workspace = true`.

| Layer | Responsibility |
|---|---|
| L0 | `ivc` is a standalone parser with no workspace dependencies. |
| L1 | `icatalog-catalog` owns SQLite and the model. Only `icatalog-media` may take media or metadata dependencies (D8). The sole exception is `image` as a dev-dependency of `icatalog-engine` for synthetic test fixtures (D171). |
| L2 | `icatalog-engine` owns the session, command registry and application behaviour. |
| L3 | `icatalog-sync` owns the service, transport and its command registry. |
| L4 | `icatalog-cli` and `icatalog-ui` merge both registries and dispatch by ID. Only the UI may use egui, eframe, winit or rfd. |

Every user-visible action goes through a command with an ID, label, documented
parameters, `enabled`, `run` and tests. Put new commands in their own modules.
Keep CLI wrappers thin and the UI data-driven. Only pure view and window state
belongs in the shell. Keep shared code compatible with `wasm32-unknown-unknown`
apart from CLI and server-only parts. Browser storage is undecided. Do not
claim wasm compatibility without running the relevant target checks.

## 3. Golden rules

### Never crash

Treat malformed input, corrupt settings, interrupted transfers, inaccessible
files and full disks as normal errors. Return actionable errors and preserve
the user's work. Crash fixes outrank feature work.

- No `unsafe` anywhere. In non-test Rust, including constants and executable
  examples, never use `unwrap()`, `expect()`, `panic!`, `unreachable!`, `todo!`
  or `unimplemented!`. Propagate the crate's error with `?`, use `ok_or` or
  `let … else`, and use fallbacks only when correct. The sole exception is a
  provably infallible literal with `#[allow(clippy::expect_used)]` and an
  explanatory `expect` message (D155). Return an unsupported error for
  unfinished features.
- Treat input-derived indices, lengths, offsets and counts as hostile. Use
  `get()`, `checked_*` and `saturating_*`. Cap allocations, guard division by
  zero and non-finite casts, and bound recursion with depth limits or seen-sets.
  Handle poisoned locks (`lock().unwrap_or_else(PoisonError::into_inner)`)
  and treat thread joins as results.
- Treat paths, labels and text as untrusted. Never assume UTF-8, existence,
  file type from extension or 4cc, or containment under a catalogued directory.
  Read OS arguments with `args_os`. Preserve catalogue path bytes through open
  and report filesystem errors. Never select a file via lossy conversion.
  Reject non-UTF-8 command names, text and options before string dispatch,
  including desktop Import directories (D61/D68).
- Keep `panic = "unwind"` and the CLI and desktop guards around dispatch and
  import. Engine commands normally run in individual SQLite transactions
  (D23). Resumable `describe generate` snapshots the selection and commits
  each result independently (D163).
  Roll back uncommitted SQL writes on errors, panics and failed commits.
  Preserve recovery information for filesystem changes. Report cleanup
  failures separately from commit failures. Never imply that an outer guard
  undid earlier commits. Sync has separate replacement rules.

### Actions that span two states

For an earlier selection, preview, replica baseline or settings read, identify
what another client could change before execution. Carry the identity of the
selected entity or reviewed operation through every affected caller. Revalidate
it where the command acts, under the transaction or lock protecting the effect.
A row number, path, content hash or revision can recur after deletion and
recreation.

For fixes, exercise the intervening change through the affected entry point.
Assert the outcome for the replacement entity, files and local draft as
applicable. Use the [state-change test cases](docs/development.md#testing-changes-across-operations).

## 4. Files and originals

- Keep catalogue creation explicit. Opening an existing file must never
  initialise a missing catalogue. Clone must refuse existing destinations,
  sidecars and recovery companions, including races during publication.
- Respect media write protection independently of catalogue edits. Preserve
  operation IDs across interrupted moves and recovery. Bind relink and forget
  confirmations to the reviewed operation. See [source management](docs/development.md#manage-imported-sources)
  and [file operations](docs/development.md#organise-originals-on-disk-d146).
- Keep stored-preview viewing read-only. Verify bytes and bound decoding.
  Generation and fetching require explicit actions. Preview removal must
  preserve originals, grid thumbnails, shared blobs and external files.
  See [preview storage](docs/sync.md#preview-storage-and-commands).

## 5. Local copies and sync

Each client works on a local SQLite copy. Standalone catalogues need no server.
For sync, `icatalog serve` owns the canonical NAS catalogue. Never share a live
SQLite database over SMB/NFS. Preserve DELETE journal mode and follow the
[sync protocol](docs/sync.md) for compatibility, limits and recovery.

- Advance generation transactionally on catalogue writes. Use stable UIDs and
  revision checks for annotation and Collection uploads. Assign fresh asset
  UIDs on insertion, preserve them on update and relink, and deduplicate by
  content hash. Never silently overwrite a conflict.
- Keep media-derived data server-owned on replicas. Catalogues and previews
  travel server to client. Preserve pending edits and durable conflict choices.
  Back up untracked local state before first replacement.
- A failed or interrupted sync must never destroy the only copy. Reserve the
  local writer, reject unsafe links, stage and verify downloads, create and
  flush an exclusive timestamped backup, then replace atomically. Keep
  rejected drafts recoverable. See [replacement safety](docs/sync.md#download-backup-and-replacement-safety).
- Never persist token contents. Require HTTPS for remote credentials and
  preserve the literal-loopback exception for local proxies (D98). Keep
  security-file path persistence opt-in.

## 6. Maintaining instructions and docs

**Update the relevant docs in the same change and commit as the code.** Use
the table in section 1 to choose the right guide. Record design choices as
new numbered entries in `docs/decisions.md`. Keep feature status in the roadmap,
usage and validation in the development guide, and implementation details in
the relevant technical guide.

**Edit this file only when a durable project rule, workflow, layer boundary
or documentation pointer changes.** A new feature alone requires no entry here.
Keep command lists, feature descriptions, release history, validation runs and
decision summaries in the linked docs. Link to existing coverage instead of
copying it. Put subtree-specific rules in the applicable nested guide.

When editing instructions, check the combined byte count along each affected
root-to-working-directory path. Leave room under the default 32 KiB project
budget. For the legacy subtree run `wc -c AGENTS.md ivc-file-research/AGENTS.md`.

## 7. Before you finish a task

- Keep the tree building at every step. Add tests with every change. Use
  synthetic and round-trip tests for catalogue and sync. Every crash fix needs
  a small synthetic regression that panicked before the fix. Keep adversarial
  engine and sync command coverage green, including malformed imports and
  nonblocking invalid `serve` parameters.
- Demo and test images must be public-domain. Never use personal photos, commit
  private artwork or put personal details in URLs or User-Agents. The optional
  media corpus is separate from normal CI and the CC0 legacy samples.
- Keep `Taskfile.yml` canonical. When changing a workspace command, crate or gate
  step, update its task and [development instructions](docs/development.md#2a-task-shortcuts)
  in the same commit. Prefer `task <name>` and use `task --list` for discovery.
  Run approved tasks by their full names from the repo root without wrappers,
  redirects or aliases. Avoid inline environment assignments except for
  [isolated worker builds](#8-parallel-agents). Use existing localhost
  approvals and request only narrowly scoped additions when needed.
- Run **`task ci`** for the whole workspace. Run relevant focused, visual,
  native or packaging checks as well. Inspect changed screenshot baselines
  before accepting them. Report skipped or failed checks accurately.
- **Reconcile roadmap status automatically (D123).** Search the whole roadmap
  and relevant guides for the feature, decision IDs and pending claims such as
  Open, Next, Remaining, PLANNED, not implemented and unverified. Check every
  match against code and validation evidence. Move completed work out of
  Next/backlog, split partial items and preserve historical decisions and
  genuine limits. Distinguish build and test results from runtime, real-data
  and browser qualification. Never mark untested work complete or invent
  priorities. Passing CI cannot verify prose.
- Append a terse entry to the local, gitignored `log/devlog.md` with what
  landed, checks and what remains open. After the review include
  `Roadmap reconciliation:` with corrected entries or `no status change`
  and a short reason.

## 8. Parallel agents

Follow [role and handoff rules](docs/agents.md). Keep small fixes in the main
conversation. Delegate independent work when it materially helps, usually to
one or two specialists. Assign explicit file ownership. Workers do not delegate.
The coordinator owns integration, final `task ci`, roadmap reconciliation and,
unless assigned, shared docs and devlog.

- Use `codebase_reviewer` for requested broad reviews, `reviewer` for specified
  changes, `tester` for coverage and verification, and `accessibility_reviewer`
  for keyboard and assistive technology reviews. Assign UI fixes to `native_ui`.
- General reviews exclude security review. Assign a separate `security_reviewer`
  pass only when the user explicitly requests security review. Keep any required
  functional review independent.
- **Obtain an independent read-only `reviewer` pass** for changes to migrations,
  imports, catalogue replacement, sync recovery, deletion of synced entities,
  and commands that move originals or recover interrupted file operations.
- Workers set `CARGO_TARGET_DIR=target/agent-<name>` in their build environment.
  If an inline assignment is necessary, use an approval specific to that
  assignment and task when escalation is needed (D171). Remove each worker's
  generated directory after all work using it finishes. Edit only owned
  files. Re-read shared files before small edits. If another worker's
  unfinished change breaks the build, wait and retry.
- Keep every `Cargo.toml` valid. Write a temporary file outside crate directories
  and move it into place atomically.
- Stay inside the worktree. Run commands from the repo root with relative paths
  or set the tool's working directory for a crate. Use the approved temporary
  directory for scratch work. Explain any necessary access outside the repo
  first. Avoid absolute directory changes and climbing out via `..`.
