# iCatalog sync protocol

For setup and everyday use, start with [Using iCatalog sync](sync-user-guide.md). This document describes the protocol and recovery guarantees.

D20 is implemented in HTTP protocol v2, including Collection edits requested in D44. Schema v7 introduced sync state; schema v8 adds Maximum Rating rules (D57), schema v9 adds grouped All/Any rules (D117), schema v10 adds Collection deletion tombstones (D125), and schema v11 adds ten color categories (D152). Schema v12 repairs oversized legacy Collection UIDs (D198) within the existing protocol limits. Schema v13 adds server-owned image embeddings (D240). Update both peers before upgrading a catalogue. The server owns media-derived catalogue data; replicas upload ratings, labels, keywords and Collections, including revision-checked deletions. Catalogues and previews travel server to client. D18/D19 snapshot uploads and fingerprint sidecars are retired. Desktop check-on-open and durable conflict recovery are described below (D99); D162 adds incremental catalogue pulls for established replicas. D101 provides a native stored-preview viewer.

An interrupted local file operation (D146) must be recovered before a sync
can replace that catalogue. On the machine that can access the originals, inspect
the paths with `icatalog folder <catalogue> pending`, then pass the displayed ID
to `icatalog folder <catalogue> recover --operation <id>`. Protect originals still allows
ordinary sync when there is no pending file operation.

## Model and identity

Multiple-format Smart Collection rules (D109) keep their existing text representation. Update every client and the server before using format lists or extension aliases; older builds retain that text but match it as one literal format and can show different membership. No schema or protocol migration is involved.

Each computer opens a local SQLite copy. `icatalog serve` owns the canonical catalogue on the NAS; `icatalog sync` pushes supported local edits before pulling the latest catalogue. SQLite is never shared directly over SMB/NFS. An unreachable server defers catalogue sync without replacing the local copy.

The service checks the open file's identity before serving catalogue data
or accepting edits, including requests for cached snapshots (D218). If the
path now points to another copy, check the path and restart the service.

Catalogue IDs must match. New IDs contain 1–1024 printable ASCII bytes without leading or trailing spaces; internal spaces are valid. The ID stays exact in protocol lines and HTTP headers. A server with an older invalid ID refuses to start rather than serving an unusable snapshot. Assets use their existing stable `uid`. Collections now also have immutable UIDs: migration v7 derives existing IDs deterministically from catalogue ID and numeric collection ID, so independently migrated copies agree; new Collections receive random 128-bit IDs. Numeric Collection IDs remain local database keys and CLI handles; wire membership uses asset UIDs. Concurrently created Collections cannot collide merely because their numeric IDs match.

The generation advances transactionally on writes to catalogue data tables, including direct catalogue CRUD and server-side ingest/updates. It can advance several times in one command; it is an increasing change counter, not a command count. Internal replica-baseline bookkeeping does not advance it. Revision and generation overflow abort the triggering write. Media/metadata and preview settings on an established replica are server-managed; Import/Update are disabled in the desktop and engine. Ratings, labels, keywords and Collection editing remain available offline.

Import and Update assign a fresh asset UID when they insert a new row (D147). If the server removes an asset and later imports the same bytes, sync reports the missing asset and preserves the old UID’s draft in the recovery backup (D151). Existing replicas can keep their baselines. Upgrade every CLI and desktop installation that imports or rescans the canonical catalogue, since older writers can still assign a historical hash-based UID.

## Establishing a replica and tracking edits

`icatalog clone <new-local-file> --url http://nas:8080` (D45) creates a ready-to-edit replica directly from a live server. It discovers the catalogue identity, shares sync's verified download/baseline preparation and installs the completed file without overwriting any destination entry. The CLI prepares an in-memory destination session, so errors cannot create/migrate a file through normal session opening. Parent directories must exist; existing destinations, SQLite sidecars, sync recovery companions and their SQLite sidecars, folder-operation journals, desktop connection settings (`.sync.toml` or `.sync-url`), and the bare `:memory:` path are refused before transfer (D69). Downloads are staged beside the target, flushed, and published with an atomic no-overwrite hard link (the local filesystem must support hard links). No upload, schema change or new endpoint is involved; the CLI does not remember URLs. Failed downloads/verification remove their staging file and leave the destination absent; a competing destination is preserved. Publication/flush/reopen errors can leave a verified completed file, which is retained rather than deleted.

A clone records the baseline immediately, so an idle sync is a no-op and the first subsequent user edits can be uploaded. The following first-sync backup behavior remains for manually copied or older local files.

A copied catalogue has no trustworthy record of its last synced annotations. On its **first v2 sync**, iCatalog verifies/downloads the server catalogue, preserves the previous local file in a timestamped backup, then establishes a replica baseline inside the downloaded SQLite file. It uploads nothing on this first sync. The CLI explicitly reports this and the backup path. This also applies to copies previously synced with D18/D19: their old `.sync-state` fingerprint cannot establish a per-item baseline and is ignored.

Afterward `replica_base` stores the last server generation plus a bounded binary baseline of user-editable state. Comparing current values with that baseline identifies pending edits, even after restarting the app. Local revision changes never masquerade as server revisions. An idle sync sends no upload, downloads no catalogue and does not advance the server generation. No additional baseline sidecar is created.

Do original imports and rescans on the server or a standalone catalogue. To start a replica, use `clone` and then edit, or manually copy the server catalogue and run `sync` before editing. The first sync saves local-only work in the backup. It creates no conflict session for these edits. Review the backup and reapply wanted changes manually.

Run `sync` with the real catalogue filename, not a symlink. On Unix and Windows,
use a separate copy rather than a hard-linked catalogue. Sync and preview fetches
check the pathname before contacting the server; catalogue sync checks again
before replacement (D74/D81). Replacing one linked name would leave its other
name behind as a stale, separate copy.

## Conflict policy and retries

Annotation changes carry the stable asset UID, the baseline revision and the complete desired rating/label/keyword-name set. A revision covers that entire set, so two different fields on the same asset can conflict. A new keyword is named directly and created by the server when needed. Existing captions, headlines, creators and copyright fields remain intact when a replica edits a rating or label; those text fields and all media/thumbnail/metadata data are excluded from uploads.

Collection changes carry UID, baseline revision, name, optional typed Smart Collection rules and sorted manual member asset UIDs. New Collections have no baseline revision. Each Collection is one conflict unit: concurrent name/rule/membership edits or deletion of the same Collection can conflict. Edits to separate Collections or assets proceed independently. Smart membership remains computed; it is never uploaded as a member list. D125 adds a deletion record keyed by UID and baseline revision. A matching server revision permits deletion; an intervening edit conflicts and keeps the local draft. Server tombstones recognize an already accepted upload after a lost response and prevent UID reuse from turning a retry into deletion of a different Collection.

**Collection conversion (D231).** Both directions use the existing full
Collection record, stable UID and baseline revision. Converting to manual
sends the member UIDs frozen on the originating client. The server checks
that every member still exists. Later annotation changes on the server do
not recompute this list. Converting to Smart sends the new rules and no
manual members. An older server can reject a change of kind, so update the
server and clients before converting on a replica.

The server validates the whole batch, then checks revisions under a SQLite `BEGIN IMMEDIATE` transaction. Matching entities are applied; stale or missing entities and missing Collection members are reported as conflicts. If a storage operation fails, all writes from that batch roll back. A retry whose desired value is already present is accepted as a no-op, including retries after the server committed but its reply was lost. No silent last-writer-wins occurs.

After uploading, the client pulls the current catalogue. For conflicts with
a recoverable server state, the client backs up the local drafts, records
the conflict keys and installs the server values. Other accepted edits remain
applied. A failed transfer leaves the local baseline and pending work intact.
Retries recognise previously accepted changes.

**Interrupted uploads (D172).** A connection failure can occur after commit.
Before each POST of edits, the client durably records the attempted entity
keys in `sync_upload` in the catalogue's `.sync-state.sqlite` journal. The
bounded key list uses the v2 reply encoding with the baseline generation.
A digest binds the list to the exact baseline bytes. A missing table in an
older companion means there is no recorded attempt. A mismatched record
stops sync before upload or replacement.

Ordinary changes still use revision checks. A previously attempted key can
disappear from the diff when the user restores a value to its baseline or
deletes a newly created Collection. Both `sync-check` and `sync` count these
keys as pending. The client keeps them across repeated failures and compares
them with the verified download without uploading speculative edits. A match
needs no action. Differences follow the usual conflict and backup rules.
For a new Collection subsequently deleted, the local tombstone identifies
the UID. Deletion on the server requires an explicit conflict choice.

After installation, an immediate transaction checks the recorded stage name,
digest and phase before clearing the upload keys and updating the required-sync
marker and conflict state. A failed swap retains the keys for retry. Older
clients cannot use these records. Finish interrupted syncs with the updated
client and keep the companion with its replica.

**Absent Collections (D230).** A verified snapshot may lack a Collection
edited offline, including one deleted after upload but before download.
A new manual Collection rejected because a member disappeared is also
absent. The client backs up the local catalogue, saves the full draft and
an absence marker in the companion, then installs the server snapshot.
If both sides deleted the same UID, the verified states agree even when
the server rejected a deletion against a different revision. Another
Collection using the old numeric ID is independent.

## Desktop check and conflict recovery (D99)

The desktop stores per-catalogue sync preferences in `<catalogue>.sync.toml`:
the server URL, opt-in `check_on_open` and `remember_security_files` flags,
optional token/CA file paths, and the catalogue identity. This file is bound to
the catalogue ID; the durable sync-required marker is stored in the companion
journal. A user's Browse read-only choice is transient, not a preference.
A session can reuse security file paths. Only an explicit opt-in persists
them across sessions. Token contents are never stored. The strict,
versioned TOML file is written atomically. Legacy
`<catalogue>.sync-url` files migrate to it with check-on-open and security-file
remembering disabled. The CLI remains explicit and requires its normal `--url`
argument.

Settings and Sync re-read saved preferences under a per-catalogue lock.
Independent changes are combined and unchanged preferences skip the write.
If Apply picks up new file paths from another window, it displays them for
review before sending the choices. An enabled opening check requires any
selected connection file paths to be remembered.
If another window changed the address or made incompatible file selections,
reopen the catalogue to review the latest settings (D221).

Changing the server in **Apply choices and sync** clears the previous
opening check before attempting the sync. Enable it again in Settings
for the new address if desired (D222).

Opening first checks for an interrupted local recovery journal; it does not
retry or install a staged snapshot automatically. The read-only
`sync-resolve --action list` result reports `recovery_pending` and
`recovery_phase`, with saved conflicts and any backup path. If conflicts or a
staged replacement need recovery, the app opens read-only. For `snapshot_ready`,
the desktop offers **Resume interrupted sync**; for `retry` or `applied`, use
**Sync now**; for `applying`, choose **Apply saved choices and sync**. Otherwise, when
check-on-open is enabled for a tracked replica,
it checks the server before enabling edits. It uses remembered token/CA paths
only when security-file remembering is enabled. A clean check leaves the main
catalogue unchanged. If the check finds server changes or pending edits, the
user chooses whether to sync or browse read-only. Untracked catalogues skip the
server check. If the server is unreachable, an existing required-sync marker
keeps the replica read-only; without a marker, the user may work offline. The
marker lives in the companion journal and is cleared only by a successful,
conflict-free sync. Read-only mode gates editing commands and controls while
preserving browsing and sync/recovery actions. Latch read errors fail closed
and keep editing disabled; the browsing choice itself is not stored in the
preferences file.

`sync-check` directs users to recover a pending `snapshot_ready` replacement
first. Otherwise it reports catalogue ID, baseline/local/server generations,
tracked or untracked state, pending-edit count and whether sync is required. It does
not replace the main catalogue, though a detected requirement updates the
journal latch. A check can set this marker before a transfer. During ordinary
replacement the client stages and verifies the snapshot, then creates and
flushes the backup. It sets the marker before writing the `snapshot_ready`
record and replacing the catalogue.

`sync-resolve list` returns a durable session ID, total conflict count, page
number and bounded conflict records. Requests are zero-based while displayed
page numbers start at one. Pages default to 50 conflicts and allow 1–200
with `--page-size`. Each record includes a bounded,
human-readable asset filename or Collection name plus the stable key; the key
disambiguates duplicate names. Fields that differ show the local/server
values and saved choice. Equal fields appear as read-only shared context. The
same view is paginated in the desktop, where previous/next controls show the
current conflict position. Users can select local or server values per field;
keyword sets and manual Collection membership also support a combined choice.
Apply rejects members absent from the downloaded catalogue. If Local and
Combined both retain an absent asset, choose server membership and restore
surviving additions from the backup after resolution.
If the local and server kinds differ, the `type` field selects either the
complete Smart rules or the complete manual list. The resolver previews the
member count and up to five UIDs. Name stays independent. Combined is
unavailable for this choice. A missing member blocks applying the manual
definition. Review the backup and choose the server definition to continue.
The companion records the choice as `collection-definition-v1`. A review
with differing kinds uses a distinct session ID. Legacy `type` or `members`
choices require a fresh definition choice even if a newer choice was saved
earlier. Choosing again clears the legacy decisions in the same transaction.

For a replica deletion that conflicts with a server edit, the `existence` field
shows local `deleted` and server `present`. Choosing local retries deletion
against the downloaded server revision; choosing server keeps that Collection.
The structured record includes the server name and type, the complete bounded
Smart rule summary or a count and up to 50 manual members. CLI `list` and
`show` render at most five set entries of 48 characters each and shorten text
to 96 characters. The desktop renders up to five entries of 80 characters
each and shortens text to 512 characters. See the
[comparison instructions](sync-user-guide.md#if-sync-reports-conflict-keys-and-a-backup)
before choosing between apparently identical previews.
Choices and the underlying local/server drafts are kept in a bounded companion
`<catalogue>.sync-state.sqlite` journal, outside the catalogue schema and
protocol. Apply requires a choice for every differing field across all pages.
During `retry`, `conflicts` and `applying`, engine edits check the affected stable
keys against the companion inside the command transaction (D194). This
protects the reviewed values, including Collections pending deletion.
A batch containing a blocked asset rolls back in full. Apply commits the
choices in one transaction and retries sync. An interrupted catalogue
replacement records its staged file, expected digest, generations and backup
path. New recovery records store an absolute backup path. For older records with a relative path, recovery locates the backup by filename beside the catalogue. Opening the catalogue and listing recovery only report this pending
state; they never retry the transfer automatically. For a `snapshot_ready`
phase, run `sync-resolve --action recover` explicitly (or choose **Resume
interrupted sync** in the desktop). It rechecks the recovery record under
the writer reservation, verifies the staged file's digest, identity and
generation, and compares the active file byte for byte with its backup
before installing the stage. This protects different drafts with the same
catalogue ID and generation. If replacement already
happened, it verifies the installed catalogue instead. It does not upload or
start another sync. A `retry` phase means replacement did not happen, so run
ordinary `sync` explicitly. A failed recovery leaves the journal and read-only
latch available for another attempt.
If a server asset is removed, for example through Forget Source (D143), and a
replica has pending edits for its UID, sync backs up the replica and records a
conflict before installing the verified snapshot. Review the asset name,
UID and saved rating, label and keywords. The only choice is to accept the server
deletion. Choose `existence` with `--choice server` in the CLI, or select
**Accept server deletion** on the desktop. Apply verifies the saved draft in
the backup and the UID's absence in the replica. The choice sends no asset edits
to the server, and the backup remains available after sync. Reimported assets
have their own UIDs. The HTTP protocol and catalogue schema are unchanged.

For an [absent Collection](sync-user-guide.md#if-a-conflicting-collection-is-absent-from-the-server),
review the saved name, type and membership preview or Smart rules. The only
choice is **Accept server absence** (`existence`, `server`). Apply rechecks
the baseline and missing UID under the writer reservation and verifies the
backup's UID, local revision and full draft. The choice never uploads the
Collection. The companion uses a client-only marker that older clients
cannot read. Finish either kind of recovery with an updated client.

See the CLI actions and desktop controls in the [development guide](development.md)
and [sync user guide](sync-user-guide.md). `show`, `choose` and `apply` require
the current `--session-id`. Choose checks it in the transaction that saves the
choice. Apply checks the active catalogue values under the SQLite writer
reservation and stops if choices changed during preparation. `list` accepts the session
ID when requesting later pages. A CLI recovery sequence is:

```sh
icatalog sync-resolve local.icatalog --action list --page 0 --page-size 50
icatalog sync-resolve local.icatalog --action show --session-id SESSION --key 'asset:UID'
icatalog sync-resolve local.icatalog --action choose --session-id SESSION --key 'asset:UID' --field rating --choice local
icatalog sync-resolve local.icatalog --action apply --session-id UPDATED_SESSION --url https://nas:8443
```

Supply the required `--token-file` and optional `--ca-file` to `apply` when
the server uses authentication or a private CA. Start with the ID from
`list`. Use the ID printed by each `choose` for the next action, including
later pages. A changed choice anywhere in the journal changes the ID (D184).
If the ID is stale, reload and review the saved choices. Use an updated
client for Apply. Older clients cannot detect a stale review.

Before Apply changes local data, the catalogue writer checks that the
replica still has the reviewed server generation and baseline (D190).
New session IDs include the baseline digest. For older journals, compare
each conflicted server value and revision with the baseline, including
absent assets. Keep the replica and its companion together through retry.

For an interrupted staged replacement, inspect status and explicitly resume
the verified local recovery:

```sh
icatalog sync-resolve local.icatalog --action list
icatalog sync-resolve local.icatalog --action recover
```

This action is valid only for `snapshot_ready`. If recovery reports `retry`,
run `icatalog sync local.icatalog --url <server>` (and any required security
file options) to start a new sync. If the phase is `applying`, repeat
`sync-resolve --action apply --session-id <session> --url <server>` with the
session from `list`; the prepared choices are durable. For `applied`, use
ordinary `sync` to finish the explicit retry. Repeating Apply at this stage
also retries only the transfer and preserves subsequent local edits (D193).
Opening a catalogue or checking status leaves the transfer pending.

## HTTP endpoints

HTTP and HTTPS use `tiny_http` and `ureq` with Rustls (D98). Upgrade both peers for protocol v2; clients reject an old server before uploading, and the new server rejects old snapshot uploads. Authentication changes transport access, not the v2 record formats or SQLite schema.

| Request | Result |
|---|---|
| `GET /info` | UTF-8 lines `protocol=2`, `id=<catalogue-id>`, `generation=<nonnegative integer>`, and optional `incremental=blocks-v1` |
| `GET /catalogue` | Consistent SQLite snapshot; `X-Catalogue-Id` and `X-Generation` describe that exact snapshot |
| `GET /catalogue/manifest` | D162 snapshot manifest plus `X-Catalogue-Id` and `X-Generation` |
| `POST /catalogue/blocks` | D162 read-only retrieval of selected snapshot blocks, with the same identity headers. Returns 409 when the requested snapshot expires or is superseded |
| `POST /annotations` | Bounded binary v2 batch of annotation and Collection changes; 200 reply includes generation and conflict keys; malformed/wrong-ID batches return 400; oversized batches return 413; more than four concurrent body reads return retryable 503 |
| `POST /catalogue` | 405; snapshot uploads are retired |
| `GET /preview/<sha>` | Referenced JPEG bytes; hash must be exactly 64 lowercase hexadecimal characters; invalid hash 400, unavailable/unreferenced hash 404 |

Up to four workers read POST bodies and up to two separate workers send
successful incremental replies. Catalogue access and application of edit
batches stay on the catalogue thread. A request that exceeds either worker
limit receives retryable HTTP 503.

`GET /info` is capped at 8 KiB, snapshots at 4 GiB, edit messages/baselines at 64 MiB and previews at 16 MiB. User-state reads are bounded to 100,000 assets/Collections and 100,000 keywords or members per entity, subject also to the total byte bound. Oversized catalogues return an actionable error rather than allocating from untrusted counts. Redirects are disabled; connection and total request timeouts are bounded.

After applying changes and before commit, the server checks that the resulting
user state fits the row limits and the encoded baseline size (D183). A batch
that exceeds either limit rolls back in full.

### Incremental catalogue transfer (D162)

With both peers supporting `blocks-v1`, ordinary sync of a tracked replica
requests a manifest after any revision-checked upload. The server compacts a
consistent SQLite snapshot with `VACUUM INTO`, then hashes it. It serves up to
one cached snapshot through an open file descriptor for up to two minutes.
A manifest for a newer generation replaces the cache. A full download
releases the cache before creating its snapshot to bound temporary disk use.

- Manifest body begins with the six bytes `ICAM1\0`, followed by a
  little-endian u64 snapshot byte length, its 32-byte SHA-256 digest and one
  32-byte SHA-256 per 4 KiB block in file order. The last block uses its actual
  length. The 4 GiB snapshot cap also bounds the manifest to about 32 MiB.
- Block request body begins with the six bytes `ICAB1\0`, followed by the
  32-byte snapshot digest and strictly increasing little-endian u32 block
  indexes. Requests are capped at 128 KiB and 16,384 indexes. The response is
  the requested bytes concatenated in request order, at most 64 MiB.
- The client searches its reserved local file for reusable blocks and checks
  each selected block. It validates the full reconstructed digest before
  SQLite checks, baseline creation, backup and replacement. Local hashes
  stay on the client.
- Full and incremental pulls both require protocol v2 and compatible
  catalogue schemas. Sync downloads a full snapshot when a compatible
  peer lacks the capability, the
  manifest and missing blocks would save less than 10%, or a block request
  returns 409. A malformed or corrupt response fails the transfer. Clone
  and first sync of an untracked copy use a full download. The transfer
  report includes manifest and block bytes received.

### Authentication and TLS (D98)

`serve --auto-tls-host <DNS-name-or-IP> --security-dir <directory>` (D226)
requires both options and excludes the manual token, certificate and key
options. The directory must be dedicated, existing and initially empty.
Exclusive creation of `identity` reserves setup. The server flushes the
private key, leaf certificate and client files before writing a final `ready`
marker. It checks the key pair, CA, hostname and validity before listening on
each start. Partial sets and mismatches stop startup. The CA signing key is
never saved. The only token file is `identity/client/sync.token`, alongside
the public `ca.pem`. The [NAS guide](nas-docker.md#automatic-https-for-a-private-nas)
covers backup, rotation and redistribution. The same authenticated HTTPS
protocol and client flags apply to both setup methods.

`serve --tls-cert <chain.pem> --tls-key <key.pem>` enables HTTPS. Both files
are required together; certificate/key parsing fails normally on invalid input.
`--token-file <file>` enables shared bearer-token authentication on every route,
including info, catalogue and preview downloads. Missing, wrong or duplicate
Authorization headers receive HTTP 401 before any upload body or catalogue work.
A token grants the same catalogue read/edit access as another authorised client;
there are no user accounts, per-client permissions or remote token management.

Clone and sync accept `--token-file` and `--ca-file`. Default HTTPS trust uses
bundled public roots; an explicit PEM CA bundle adds private trust roots.
Certificate identity and validity are verified; there is no insecure bypass.
Redirects stay disabled. URLs cannot contain credentials, query strings or
fragments, and invalid URLs are reported without echoing their contents.
Authentication and certificate failures are errors; pending edits and the local
baseline survive. They are not reported as a successful deferred sync. Authenticated
non-200 responses suppress foreign diagnostics, and malformed discovery errors do
not echo raw input, so a proxy cannot reflect the token into an error message.

Credential-bearing HTTP is allowed only to literal loopback IP addresses.
An authenticated server without TLS must also bind to a literal loopback address,
for a TLS reverse proxy running on the same host. Public/LAN clients use HTTPS;
`localhost` is not treated as a trusted loopback literal. Existing unauthenticated
HTTP remains available for trusted-LAN compatibility.

Token files contain 32–4096 ASCII letters, digits or `-._~+/=`, optionally followed
by one LF or CRLF newline. Certificate/key/CA files are capped at 1 MiB each. Keep them readable only by the intended account and distribute them
privately. Token contents are never command-line parameters, URL preferences or
catalogue data. Files are read on each client operation and once at server start;
restart the server after replacing its token, certificate or key. Retrying with
updated credentials preserves the existing sync recovery guarantees.

The patched `tiny_http` dependency closes rejected requests before dropping their
unread bodies and bounds its drain buffer. This prevents an unauthorized stalled
or oversized upload from blocking the catalogue thread or allocating from its
advertised length. Its Rustls key parser returns errors for malformed input.
See `vendor/tiny_http/ICATALOG-PATCH.md` for the upstream version and patch scope.

### Binary edit encoding

`crates/icatalog-sync/src/delta.rs` is the canonical codec, with round-trip, truncation and mutation tests. It adds no dependency. Integers are little-endian: signed i64 revisions/ratings/labels, unsigned u32 lengths/counts. Text is length-prefixed UTF-8; lists begin with a count. Optional text has a 0/1 byte followed by text when present. `-1` represents an absent optional integer/base revision; other negative values are invalid.

The `label` values in annotation and Smart Collection records encode color
category IDs 0–10. The layout stays at protocol v2. Older servers reject uploads
with IDs 8–10 before applying the batch. Older clients refuse schema v11
snapshots. Update the server and clients together.

A batch starts with six bytes `ICAD2\0`, catalogue-ID text and a record count. Each record has kind byte (1 annotation, 2 legacy Collection, 3 Collection with maximum-rating rules, 4 grouped Collection rules, 5 Collection deletion), baseline revision, an informational current revision and UID. Annotation data is rating, label and a sorted unique keyword list. Collection data is name, 0/1 Smart-rule presence, rules when present, then a sorted unique member-UID list. Rule text order is format, captured-from, captured-to, camera, lens, keyword, text; it is followed by optional minimum rating and label for kind 2. Kind 3 inserts optional maximum rating between minimum rating and label, and requires Smart rules with a maximum present. Optional numeric values use -1 for absence. For legacy-representable rules, encoders emit kind 3 only when maximum rating is present; manual Collections and representable Smart rules without a maximum retain the exact kind 2 representation. Smart rules reuse normal catalogue validation. New decoders read existing kind 2 replica baselines as having no maximum. Older decoders reject unknown kind 3 before applying any edits; failed uploads retain local drafts and baseline. Schema v8 preserves baseline bytes during migration. Upgrade both server and clients before sharing v8 catalogues: older apps reject the newer schema, and older servers reject maximum-rule uploads instead of silently discarding the bound. A reply begins `ICAR2\0`, generation and a list of conflict keys (`asset:<uid>` or `collection:<uid>`). Trailing bytes, duplicate entity keys, invalid flags/ranges, unbounded counts and unsorted/duplicate lists are rejected.

D117 adds Collection kind 4 for expressions that cannot be represented by legacy fields. It carries the bounded typed All/Any tree; kind 2/3 decoding remains unchanged and produces equivalent All expressions. Representable rules retain their legacy encoding. Both the wire tree and stored rules enforce 128 nodes, eight group levels, 64 KiB encoded expression size, and the existing per-value limits. Unknown tags, invalid children/values, oversized and truncated expressions are rejected before applying a batch. Schema v9 preserves baseline bytes, and comparisons use canonical typed rules so migration alone creates no pending edits. Update server and clients before sharing v9 catalogues: older applications refuse the schema and older servers reject kind 4 safely.

Kind 4 keeps the Collection UID/name and requires Smart-rule presence 1. It then stores a u32 expression-byte length (at most 65536), the preorder expression, and the existing member-UID list (empty for Smart Collections). Expression tags 1/2 are All/Any followed by a u32 child count. Predicate tags 3–12 are Format, Captured From, Captured To, Camera, Lens, Minimum Rating, Maximum Rating, Label, Keyword, and Text, respectively. Text values use the existing length-prefixed UTF-8 encoding, capped at 1024 bytes; numeric values use signed i64 little-endian. Trailing expression bytes are invalid. JSON is used only by commands, not the wire codec.

D125 adds kind 5 for deletion of a Collection present in the replica baseline.
It carries a bounded Collection UID and required baseline revision without
Collection content. Schema v10 retains deleted UIDs and their last revisions in
`collection_tombstone`; a matching tombstone makes a repeated upload idempotent.
An absent UID without a matching tombstone is a conflict, never a reason to
delete another Collection. Older servers reject kind 5 before applying a batch.

Grouped-rule conflict resolution treats the complete Rules expression as one choice, with the Collection Name independently selectable. Descriptions show readable grouped expressions. Existing durable choices for individual flat fields remain supported when both rule sets are legacy-representable; they are not reinterpreted against grouped trees.

The same record encoding stores the embedded baseline. Baselines contain only user-editable values and revisions, not media, thumbnails or preview bytes. The server does not trust the uploaded informational revision; compare-and-swap uses the baseline revision against its own stored revision.

## Download, backup and replacement safety

The server creates snapshots through SQLite `VACUUM INTO`, so concurrent NAS-side commands cannot produce a torn file and freed embedded-preview pages do not inflate external-store downloads. Snapshot headers are read from that snapshot, not from an earlier `/info` response.

The client requires DELETE journal mode and holds a local SQLite write reservation while inspecting/uploading/downloading. Other SQLite writers cannot change the state being synchronized during these requests. Sync verifies that the pathname still names the opened catalogue before backing up and replacing it. The download goes into an exclusively reserved temporary file beside the local catalogue. It must pass:

- SQLite integrity and foreign-key checks;
- expected catalogue ID and matching header/database generation;
- generation at least as new as the acknowledged upload/discovery;
- an authoritative catalogue with no replica baseline;
- valid, bounded user state for the new baseline.

The client establishes the baseline in the verified temporary database and flushes it. Before replacement it creates and flushes a uniquely named `<stem>.rejected-<UTC timestamp>[-n].<original extension>` backup without overwriting an existing file (D89; `.icatalog` is used when the source has no extension). Failure to back up aborts replacement. On Unix, sync creates staging files, backups and new recovery journals with owner-only permissions. Replacing a replica preserves its existing Unix owner, group and file mode. If the process cannot preserve them, the replacement stops. It releases the staged snapshot reader after validation, closes its old connection, atomically renames the verified file into place and reopens it. Releasing the source reader before rename is required on Windows; the local writer reservation and durable recovery safeguards remain unchanged. Temporary files are removed on failure. No original media or preview file is deleted by sync. A server generation moving backward relative to a replica baseline is refused.

Explicit staged recovery reserves a fresh connection to the current pathname, validates its identity and state without migrating it, then transfers that reserved connection into the command context. Replacement closes that same connection immediately before rename, preserving the reservation through validation without retaining a second Windows handle. A stale context cannot authorize replacement of a changed or foreign catalogue.

## Preview storage and commands

If an external preview filename is reserved by a catalogued original,
including through an alias of its directory, the write stops (D189).
Keep the original in place and use embedded previews or move the catalogue
and its cache. Conversion reuses identical JPEGs and refuses to replace
different bytes at a new destination.

Grid thumbnails stay embedded. A `preview` row links an asset to a SHA-256 JPEG hash, oriented dimensions and source content hash. Previews use a 1920-pixel maximum long edge, JPEG quality 80, no upscaling and the existing EXIF orientation/media decoder; RAW prefers an embedded JPEG with a basic conversion fallback (D105). Generation is explicit and runs on the machine holding the original media:

```sh
task cli:previews -- photos.sqlite status
task cli:previews -- photos.sqlite generate
task cli:previews -- photos.sqlite generate --assets 1,2
task cli:previews -- nas.sqlite external
task cli:previews -- nas.sqlite generate
task cli:previews -- photos.sqlite embed
```

The per-catalogue default is **embedded**, giving a standalone portable SQLite file usable without the originals. **External** stores verified bytes in `previews/<sha>.jpg` beside the catalogue; choose this for a NAS so catalogue downloads contain references and grid thumbnails, while previews arrive lazily. External directories must be real directories, not symlinks. Writes use exclusive temporary files and rename; filenames derive only from validated hashes.

Import and Update skip SHA-named cache JPEGs in the preview store beside the catalogue, including files left after switching to embedded storage. Other media files in that directory remain eligible. Under an alternate store directory left by an earlier catalogue alias, scans skip a cache file when its filename and bytes both match a preview hash recorded in the catalogue. Conversion verifies every referenced blob before committing the new mode. Missing/corrupt bytes or write failures leave the previous database representation intact. Generate counts unreadable or non-regular originals as unavailable and continues processing the other assets. Catalogue or preview storage errors still stop the command. Generate can repair a failed checksum or invalid header when the original media still matches its recorded hash. [Cache checks](media-support.md#preview-cache-checks) do not decode every pixel. `sync --preview` can fetch a verified replacement for a local checksum failure (D86). External files are retained after embedding and harmless unreferenced files may remain after failed generation/conversion; automatic garbage collection is not implemented. Updating an asset's content hash invalidates its old preview reference. Missing/changed/unsupported source files are counted and reported by Generate; changed sources require Update first.

On the server or a standalone catalogue, `previews remove --assets 1,2`
or `previews remove --all true` removes stored references (D168).
The next pull carries these changes to replicas. Unreferenced embedded
blobs are pruned, and external files stay on disk. Replicas cannot upload
preview removals.

A replica fetches a referenced preview explicitly with:

```sh
task cli:run -- sync local.sqlite --url http://nas:8080 --preview <sha>
```

This performs GET only, verifies SHA-256 before caching and makes no request when valid bytes are already cached. It uses the catalogue's storage mode and never opens catalogued original-media paths. There is no preview upload endpoint. Desktop Connect/Clone and explicit Sync controls exist (D46); D101 provides a native viewer for verified embedded/cached previews through the read-only `preview` engine command. On eligible editable replicas, the viewer also offers explicit Fetch preview (D102), using the same GET-only `sync --preview` command and then reopening verified pixels. Offline and read-only viewing of cached previews remains available; automatic background sync remains unbuilt.

## Remaining work

Automatic background sync; external preview garbage collection and automatic GUI preview fetching; the wasm transport/storage implementation; container registry publication. D100 supplies a [systemd unit and explicit service setup](nas-service.md). D58 supplies static x86-64/ARM64 Linux musl CLI build/archive tasks and CI jobs; D60 adds a scratch image, Compose setup and disposable runtime checks (see the [NAS Docker guide](nas-docker.md)). Native x86-64/ARM64 hosted archive and HTTPS/authentication checks passed at `f59b12b` on 2026-11-13 ([NAS run 43439617184](https://github.com/calligrumpy/iCatalog-app/actions/runs/43439617184)); Docker/Compose lifecycle checks passed with the same build ([container run 43439617255](https://github.com/calligrumpy/iCatalog-app/actions/runs/43439617255)). Both NAS archives were published in [v0.2.0](https://github.com/calligrumpy/iCatalog-app/releases/tag/v0.2.0). The HTTP service and v2 protocol can be tested locally independently of that packaging.

Local descriptions (D163) are generated on the authoritative catalogue and
travel with regular catalogue pulls, including incremental pulls. Replicas
can search and inspect text offline even when external JPEGs are absent.
They cannot generate or upload descriptions. Model files stay outside the
catalogue. [People](roadmap.md#image-analysis-follow-ons) remains proposed.

The same ownership and transfer rules apply to image embeddings (D240).
Indexing changes catalogue generation while preserving edit baselines.
Full and incremental pulls include the vectors even for external previews.
Replicas use the local text encoder to search. Allow for the added database
size in snapshot limits and backup storage.

The CLI `serve` session opens an existing on-disk catalogue without SQLite's create
flag (D60). Missing paths fail without creating a replacement catalogue, including
when a container mount is wrong. Initialization remains an explicit `init` command;
schema migration and protocol behavior are unchanged. Server startup rejects a
read-only SQLite connection, including a read/write open that SQLite silently
downgraded after a Windows sharing conflict. Correct permissions or finish the
conflicting file operation, then reopen the server before clients retry.

## Desktop client

The Server menu (D169) opens the desktop dialogs for `clone` and `sync` (D46). D99 adds opt-in check-on-open and read-only/consent controls; D124 consolidates connection preferences in Settings with an explicit save that does not start a transfer; actual sync remains explicit. Operations run on a worker; the desktop closes its catalogue reader during sync and reopens/refreshes after completion. Worker and recovery reopening require an existing, initialised catalogue (D75); a missing or empty file remains an error rather than being created or presented as a successful refresh. Full command output, offline deferrals and conflict backup paths remain visible. Untracked first sync requires acknowledging the backup-first policy. The desktop remembers URL and behavior settings locally in versioned `<catalogue>.sync.toml`; optional remembered token/CA paths contain no credential data. Legacy `.sync-url` preferences migrate with checking and security-path remembering disabled. These settings never travel inside catalogue snapshots and do not alter CLI `--url` requirements. See the [user guide](sync-user-guide.md) for the click-by-click workflow.

After a sync replaces the file, desktop asset selection is restored by stable
UID among visible results; unavailable assets are deselected (D87). A reused
SQLite row ID never selects an unrelated asset.
When an untracked first sync installs server state, it also returns a
folder/device view to All because its navigation identity may differ from the
server's. An offline deferral keeps the current view.

Snapshot preparation failures return HTTP 500 with a text explanation instead of an empty response. The server checks that its configured catalogue path is still a file before taking a snapshot; a running SQLite handle can otherwise survive moving the file or its containing folder to the Trash. Restore the catalogue to a writable folder and restart the service at the correct path before retrying. Clients report HTTP status and, for unauthenticated requests, bounded server diagnostics (including guidance for older empty error responses). Authenticated error bodies are suppressed to avoid reflected credentials; inspect the server terminal for details. In either case, failed clone/download still preserves the current catalogue and leaves new destinations absent. No protocol version or endpoint change.


D117 defers catalogue migrations while a verified `snapshot_ready` replacement
is pending. Ordinary Context opens and replacement reopens preserve the exact
file bytes using a read-only SQLite handle, while explicit recovery remains
available. Engine edits are blocked. Recovery verifies the recorded generation
and digest before finishing the swap/journal; only afterward does the Context
resume normal opening and migration. This covers old-schema staged files and
snapshots whose rename completed before interruption. An unreadable companion
also preserves the main file for inspection instead of migrating it first.
