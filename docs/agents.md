# iCatalog development agents

Ten project-scoped Codex agents are defined in [`.codex/agents/`](../.codex/agents/).
They are reusable development roles, invoked for a task. They do not run in the
background, select backlog work, or add an AI dependency to iCatalog.

| Agent name | Use for | Main area |
|---|---|---|
| `legacy_format` | Clean-room format research, byte evidence, parser fixes and malformed-input regressions | `ivc-file-research/` |
| `media_formats` | Creative/media format evidence, saved previews, bounded decoding and synthetic regressions | `icatalog-media` and assigned engine tests |
| `catalogue_sync` | SQLite migrations, transactions, revision compatibility, sync conflicts and recovery | Catalogue, engine and sync crates |
| `native_ui` | Native egui interaction, accessibility, layout and visual checks | `crates/icatalog-ui/` |
| `release_deployment` | Desktop/NAS packaging, Docker/Compose and CI validation | `packaging/`, release workflows and assigned tasks |
| `reviewer` | Functional review for crashes, data loss, compatibility, layering, tests and documentation | Read-only inspection of the assigned change |
| `codebase_reviewer` | Functional review across subsystems, entry points and shared invariants | Read-only inspection of the requested codebase or area |
| `accessibility_reviewer` | Keyboard-only workflows, focus, visual cues, AccessKit semantics and screen-reader feedback | Read-only review of native desktop interactions |
| `tester` | Test coverage, regression scenarios and verification | Read-only testing of the assigned behavior |
| `security_reviewer` | Explicitly requested security review of trust boundaries, file handling, sync, dependencies and deployment | Read-only inspection of the assigned target |

The main conversation remains the coordinator. It chooses the relevant roles,
assigns file ownership, integrates results and owns the final workspace checks.
An area in this table is expertise, not blanket permission to edit every file there.

## Using the roles

Current local Codex clients discover standalone TOML definitions in `.codex/agents/`.
Each file supplies `name`, `description` and `developer_instructions`, following the
[official custom-agent format](https://learn.chatgpt.com/docs/agent-configuration/subagents).
Model and reasoning settings are omitted so the roles inherit the session's choices.
Permissions, tools and credentials remain subject to the parent session's controls.
The reviewers' and tester's no-edit rules are instructions, not independent read-only sandboxes.

Start a new Codex session in this repository after adding or changing definitions
if the current session has not discovered them. Ask for an agent by its name, for example:

> Have legacy_format investigate one UNKNOWN field in the format specification.
> Return sample-byte evidence and a proposed interpretation before changing the parser.

> Have media_formats investigate a creative document's saved preview using authorized
> samples, then cover supported and hostile cases with synthetic fixtures.

> Implement Docker/Compose packaging with release_deployment, then have reviewer
> examine persistence and restart behaviour using disposable data.

> Have native_ui implement this dialog change while catalogue_sync independently
> reviews whether the existing command supports it. Assign disjoint files.

> Have reviewer review the current diff for crashes, data loss and missing tests.

> Use codebase_reviewer for a [subsystem-by-subsystem review](#reviewing-by-subsystem)
> of iCatalog. Start with the catalogue and combine the findings and coverage
> from all passes into one report.

> Have accessibility_reviewer start in Grid with a disposable catalogue and an
> existing manual Collection. Using only the keyboard, select a photo, change its
> rating, add it to the Collection and return to browsing. Report where focus
> lands and how the user can confirm each change. Identify which observations
> came from the accessibility tree and which came from a running screen reader.

> Have tester assess the sync recovery tests, run relevant checks, and report
> missing regression scenarios and platform gaps.

> Have security_reviewer check whether the sync changes preserve the documented
> token handling rules. Use disposable data and report evidence and gaps.

If a runtime cannot select custom roles, the coordinator can read the corresponding
TOML and include its `developer_instructions` in a normal subagent's assignment.
Report that fallback accurately rather than claiming native role loading succeeded.
Do not add an API service or a second orchestration framework to use these briefs.

## Choosing a reviewer (D225)

General reviews exclude security review, even when the request covers the whole
repository. Keep crashes, malformed input, data loss and recovery in functional
scope. For example, check whether a failed sync preserves local edits.

| Request | Assignment |
|---|---|
| Review this sync diff | `reviewer` |
| Review the entire codebase | `codebase_reviewer` |
| Review sync security | `security_reviewer` |
| Review this diff for correctness and security | Separate `reviewer` and `security_reviewer` passes with distinct findings |

Only assign `security_reviewer` when the user explicitly requests security review.
Include the request, target and relevant trust boundaries in its brief. Keep
[required independent passes](../AGENTS.md#8-parallel-agents) in place.

For security reviews, name the protection to verify and include only the context
needed to check it. For example, ask whether saving sync settings keeps tokens
out of the settings file. See [OpenAI’s guidance on additional safety checks](https://help.openai.com/en/articles/20001326-additional-safety-checks-for-biological-and-cybersecurity-requests-in-chatgpt-codex-and-the-api)
for how to narrow a blocked request or report a possible mistake.

## Reviewing by subsystem

For a broad review (D149), the coordinator gives the existing read-only
[`codebase_reviewer`](../.codex/agents/codebase_reviewer.toml) one focused
assignment at a time. Use `reviewer` for a specified change and for the
[required independent passes](../AGENTS.md#8-parallel-agents).

**1. Map the request.** Record the revision and working-tree state. List the
workflows, entry points and guarantees shared across subsystems. Use the
following passes for the application, selecting only relevant ones for a
narrower request. For a repository-wide review, also account for the legacy
parser, build and release tooling, deployment and any other areas in scope.

| Pass | What to follow |
|---|---|
| Catalogue | Open, migration and writes through commit or rollback. Check identity, revisions and preservation of existing data. |
| Engine | Command enablement, validation and dispatch through database and filesystem effects. Check interrupted operations and recovery. |
| Desktop | Selection, drafts and confirmations through worker completion and refresh. Check what survives a failed or stale action. |
| Media | Metadata, thumbnails and previews from input to output. Check format compatibility, resource bounds and preservation of originals. |
| Sync | Local edits through upload, conflict resolution, backup and replacement. Check retries and recovery of pending work. |
| CLI | OS arguments and paths through command dispatch, output and exit status. Check invalid input and partial failures. |

**2. Assign a workflow.** Name the expected outcome, relevant callers, files
to inspect and checks to run. Split large passes by user action, as in this
desktop assignment.

> Review desktop keyword editing in `icatalog-ui`. Follow **Add** through the
> engine's `edit` command to the catalogue. If another session replaces the
> selected asset before the click, the replacement must remain unchanged and
> the draft must remain recoverable. Check `rejected_keyword_edit_preserves_the_draft`
> for both outcomes and reproduce with a disposable catalogue if practical.
> Report findings, evidence and gaps without changing the code.

**3. Trace and verify.** Prioritise data loss, crashes and incorrect writes.
Follow normal and failure paths across crate boundaries. Apply the
[state-change cases](development.md#testing-changes-across-operations) where
relevant. For each defect, inspect sibling actions and other callers that rely
on the same guarantee, then continue through the assigned scope. Use synthetic,
disposable data for reproduction. Distinguish observed failures from code
traces and unverified platform behaviour.

**4. Record coverage after each pass.** The coordinator keeps a running table
in the review report, including passes with no findings. Carry unresolved
questions into the next relevant assignment. If the revision or working tree
changes, identify which conclusions need rechecking.

| Pass and status | Workflows and callers examined | Checks and results | Findings, gaps and follow-up |
|---|---|---|---|
| Desktop (example, partial) | Add keyword → `edit` | Read test assertions only | Test changes the UID in place. Check deletion and recreation with a reused row ID. |

**5. Reconcile across subsystems.** Compare the coverage table with the
original scope. Check that each shared guarantee was traced from the caller
to the point of effect. Follow up on gaps where possible and name any blocked
or unexamined paths. Group duplicate findings by cause, retaining every
affected entry point. Report findings in severity order with file and line,
trigger, user impact, evidence and missing regression coverage. State remaining
uncertainty even when no defects were found. The coordinator owns any fixes.

## Maintaining project instructions

The original project guidance drew on [PhotoCraft's guide](https://raw.githubusercontent.com/storytold/photocraft/main/AGENTS.md).
iCatalog's instructions stand alone. They do not depend on PhotoCraft's
separate `craftrules` checkout.

Follow the [maintenance rule](../AGENTS.md#6-maintaining-instructions-and-docs)
when a task changes behaviour. For example, a new CLI action belongs in the
[CLI reference](development.md#cli-command-reference) and its technical guide.
Change the root instructions only if the work also changes a lasting rule,
such as which layer owns commands.

[Codex loads project instructions](https://developers.openai.com/codex/guides/agents-md/)
from the repository root through the working directory, sharing a default
32 KiB budget. Check each affected path separately. From the root, run
`wc -c AGENTS.md ivc-file-research/AGENTS.md` for the legacy parser path.
If space runs short, move reference material into the appropriate guide
and link it from the relevant instruction.

## Coordination rules

Read the root `AGENTS.md` first, then this guide and relevant layer documentation.
The format role also reads `ivc-file-research/AGENTS.md`. Current code, decisions
and the roadmap establish what exists; role files must not freeze schema/protocol
versions or promise planned features.

- Delegate when independent work or a separate review materially helps. Usually
  use one or two specialists and keep small fixes in the main conversation.
- Give every assignment a goal, acceptance criteria, permitted files, dependencies
  and expected checks. Resolve overlapping writes before starting implementation.
  Keep root manifests, registries, `Taskfile.yml`, shared docs and devlog with the
  coordinator unless explicitly assigned to one worker.
- Workers do not delegate further. They report cross-layer needs to the coordinator
  instead of editing another worker's files or expanding the task.
- Set `CARGO_TARGET_DIR=target/agent-<name>` in each worker's environment for
  Cargo and Task. An inline assignment changes the command covered by an
  approval. If the isolated task needs escalation, use an existing approval
  for that exact invocation or request one scoped to it. Keep the coordinator's
  `task ci` invocation unchanged. Follow the [worker cleanup rules](../AGENTS.md#8-parallel-agents).
- Use synthetic catalogues and generated/public-domain media. Role assignment
  does not authorize changing personal libraries, deploying services, publishing
  artifacts, committing or pushing. Specific user authorization can separately
  extend that scope; the coordinator handles it.
- Workers run relevant checks and report exact commands, results and skipped checks.
  The coordinator runs `task ci` after integration, plus relevant visual, native or
  packaging checks, updates matching docs and appends `log/devlog.md`.
- Before reporting completion, the coordinator reconciles all roadmap entries
  affected by the task, following [the completion checks](../AGENTS.md#7-before-you-finish-a-task) (D123). Search existing
  pending claims as well as adding completion evidence: remove completed work
  from Next/backlog and retain only the unfinished portion of partial items.
  Record the reconciliation in the devlog. This is required without a separate
  user request; passing tests do not verify prose status.
- Obtain an independent `reviewer` pass for the changes listed in
  [AGENTS.md section 8](../AGENTS.md#8-parallel-agents). Run it after the relevant implementation settles;
  its findings do not replace tests. The coordinator resolves findings before finishing.
- Consider `accessibility_reviewer` for custom controls, navigation or dialog
  changes, and workflows that use drag, hover or context menus. Give it a start
  state and a user-visible outcome. Assign resulting UI fixes to `native_ui`.
- For an [explicit security review](#choosing-a-reviewer-d225), `security_reviewer`
  uses the [OWASP API Security Top 10](https://owasp.org/www-project-api-security/)
  and applicable [ASVS](https://asvs.owasp.org/) requirements as prompts, not a
  compliance claim. A review does not replace testing or a human assessment.

## Assignment and handoff

A useful brief is: “Use `<role>` for `<goal>`. Own `<files>`; treat `<other files>`
as read-only. Success means `<observable behaviour>`. Verify with `<checks>` and
report any dependency on another role.”

Implementation handoffs include changed files and behaviour, test evidence,
compatibility/recovery implications, unresolved questions, and affected roadmap
entries/decision IDs with any status claims that need updating. Workers without
shared-doc ownership report those changes for the coordinator to apply.
Format findings also
include sample names and byte offsets; UI changes identify inspected screenshots;
release work identifies host/target and artifacts. Reviewer handoffs lead with
concrete findings ordered by severity, with file/line, trigger and user impact.

For work spanning a selection, confirmation, sync baseline or shared settings file,
include the intervening action and expected outcome in the assignment. For example,
ask the reviewer to trace what happens if a second session replaces a pending
operation between inspection and Recover. Identify the check that covers that
sequence and any affected entry point that still lacks coverage. Choose the
applicable [state-change test cases](development.md#testing-changes-across-operations).
