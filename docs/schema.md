# iCatalog SQLite schema

Purpose: catalogue schema and migrations. Status vocabulary: **Decided** (owner decision or golden rule), **Proposed** (designed here), **Open** (unresolved). Migrations v1 through v13 are **implemented** in `crates/icatalog-catalog` (EXISTS, tested); the Rust model and CRUD cover every table below.

## 1. Basis

**Decided:** the own format is SQLite (D7), via `rusqlite` with the `bundled` feature. Legacy `.ivc` is import-only. The initial schema derives from what `ivc` yields (EXISTS): per item `path`, `name`, `format` (4cc), `file_size`, `width`, `height`, `color_space`, `pict`, `jpeg`, `tail_blocks`, `iptc`; plus the `FSM!` folder tree chunk. Spec: `ivc-file-research/docs/ivc-format.md`.

New files conventionally use `.icatalog`; existing `.sqlite` filenames still
work. Opening an existing file checks the base schema, the single initialized
catalogue row and migration history before migrations can write (D89). A
filename or SQLite header alone is not a catalogue identity check.

## 2. Migrations philosophy

**Proposed:**

- Versioned, **forward-only**, each migration in a single transaction.
- A `schema_migrations` table records applied versions; it is created in code (not in a migration file) before migrations run.
- Migrations: `v1.sql` (catalogue, folder, asset, thumbnail, metadata_raw, asset_meta, collection, collection_asset) `v2.sql` (keyword, asset_keyword, annotation, `find` indexes), `v3.sql` (`asset.missing` + index, D14), `v4.sql` (`source`, `folder.source_id`/`folder.path`, D21), `v5.sql` (`source.device_id`/`device_label`, D21), `v6.sql` (`smart_collection` typed rules and membership guards, D35), `v7.sql` (stable Collection UIDs, transactional revisions/generations, replica baseline and previews, D20/D44), `v8.sql` (inclusive maximum rating and ordered rating bounds, D57), `v9.sql` (grouped All/Any rules, D117), `v10.sql` (Collection deletion tombstones and replica deletion, D125), `v11.sql` (ten color categories, D152), `v12.sql` (oversized legacy Collection UIDs, D198) and `v13.sql` (image embeddings, D240). `foreign_keys` is ON for every connection.
- A catalogue with a newer schema version than the app knows is refused with an actionable error before migrations write.
- Every migration has a round-trip test on synthetic data; a never-panic test feeds corrupt or truncated files.
- Back up before migrating a user catalogue (**Open**: exact mechanism).

Most engine commands run in one SQLite transaction (D23). Dispatch uses
`BEGIN IMMEDIATE` on writable connections for import, update, refresh, source
rename, confirmed relink and forget, and folder operations that change or
recover files (including cancel). Resumable `describe generate` and
`semantic index` take a deferred selection snapshot and use a separate
immediate transaction for each result (D163, D240). Search scores images
before the final read snapshot. Other commands use `BEGIN DEFERRED`.
A command error, panic or failed commit rolls back uncommitted SQL writes.
An original may already have moved, and journal cleanup can fail after commit.
[Check pending operations](development.md#organise-originals-on-disk-d146)
before retrying. Direct catalogue CRUD callers manage their own transactions.

Sync recovery uses a separate bounded `<catalogue>.sync-state.sqlite`
companion journal for its required-sync latch, conflict drafts and field choices,
and interrupted-replacement stage/digest/backup details (D99). Before upload,
the client records the affected entity keys against the current replica
baseline so a retry can detect local undos after a lost reply (D172). This
journal stays local to the client, outside the catalogue schema and downloaded
snapshots. Its recovery records are bound to the catalogue identity.

Smart rule and Collection name updates write only when values change (D90).
An identical save therefore does not advance catalogue generation or a
Collection's sync revision. Null-to-value and value-to-null rule changes still
write and use the existing triggers.

## 3. DDL (implemented; migration versions are marked inline)

```sql
-- catalogue-level metadata (single row)
CREATE TABLE catalogue (
  id          TEXT PRIMARY KEY,        -- 1–1024 printable ASCII bytes, no edge spaces (see sync.md)
  generation  INTEGER NOT NULL,        -- advanced transactionally on catalogue-data writes
  created_utc TEXT NOT NULL,
  schema_version INTEGER NOT NULL
);

-- created in code by the migrator
CREATE TABLE schema_migrations (
  version     INTEGER PRIMARY KEY,
  applied_utc TEXT NOT NULL
);

-- v4 (D21): where assets were imported from
CREATE TABLE source (
  id              INTEGER PRIMARY KEY,
  kind            TEXT NOT NULL DEFAULT 'local',   -- local | optical | removable | network
  label           TEXT NOT NULL,                   -- editable, initially the root name or path
  identity        TEXT NOT NULL UNIQUE,            -- absolute import-root path (see D21)
  last_mount_path TEXT,                            -- where it was last seen
  last_seen_utc   TEXT,                            -- ISO-8601
  device_id       TEXT,                            -- v5: volume/share root, e.g. "/" or "/Volumes/NAS"
  device_label    TEXT                             -- v5: "This Mac", "NAS", ...
);

-- PROPOSED: folder tree (source-rooted for raster imports, D21; FSM! for legacy imports)
CREATE TABLE folder (
  id        INTEGER PRIMARY KEY,
  parent_id INTEGER REFERENCES folder(id),
  source_id INTEGER REFERENCES source(id) ON DELETE CASCADE,  -- v4
  path      TEXT,                                -- v4: POSIX path relative to the source root, "" = root
  name      TEXT NOT NULL
);

-- v4: one folder per (source, path)
CREATE UNIQUE INDEX idx_folder_source_path ON folder(source_id, path) WHERE source_id IS NOT NULL;

-- PROPOSED: one row per catalogued asset
CREATE TABLE asset (
  id          INTEGER PRIMARY KEY,
  uid         TEXT NOT NULL UNIQUE,    -- stable asset identity, assigned once on import (D147)
  folder_id   INTEGER REFERENCES folder(id),
  path        TEXT NOT NULL,           -- absolute native UTF-8 path for imports, not unique (D10)
  path_raw    BLOB,                    -- original legacy bytes
  name        TEXT NOT NULL,
  name_raw    BLOB,
  format      TEXT,                    -- detected media format for native imports
  file_size   INTEGER,
  width       INTEGER,
  height      INTEGER,
  color_space INTEGER,
  mtime       INTEGER,                 -- signed Unix seconds, NULL when unavailable (D224)
  content_hash TEXT,
  missing     INTEGER NOT NULL DEFAULT 0  -- v3 (D14/D77): 1 when a rescan confirmed the file absent
);

-- PROPOSED: canonical grid thumbnails (D8); the wasm client and sync cannot regenerate them
CREATE TABLE thumbnail (
  asset_id    INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
  size_class  INTEGER NOT NULL,
  source      TEXT NOT NULL,   -- provenance, see "Thumbnail sources" below
  format      TEXT NOT NULL,   -- e.g. jpeg
  width       INTEGER NOT NULL,
  height      INTEGER NOT NULL,
  orientation_applied INTEGER NOT NULL,
  bytes       BLOB NOT NULL,
  derived_from TEXT,           -- "<file_size>:<mtime>" or NULL if time unavailable (D13, D224)
  generator_version INTEGER NOT NULL,
  PRIMARY KEY (asset_id, size_class)
);

-- PROPOSED: raw-first metadata (D8)
CREATE TABLE metadata_raw (
  asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
  scheme   TEXT NOT NULL,      -- iptc_iim | exif_tiff | xmp_packet | ivc_tail
  key      TEXT NOT NULL,      -- e.g. IPTC "record:dataset"; ex?? block tag
  seq      INTEGER NOT NULL,
  value    BLOB NOT NULL,
  PRIMARY KEY (asset_id, scheme, key, seq)
);

-- PROPOSED: normalised 1:1 side table derived from metadata_raw
CREATE TABLE asset_meta (
  asset_id       INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
  captured_local TEXT,         -- ISO Gregorian camera-local wall-clock date/time
  tz_offset_min  INTEGER,
  make TEXT, model TEXT, lens TEXT,
  focal_length_mm REAL, f_number REAL, exposure_s REAL, iso INTEGER,
  gps_lat REAL, gps_lon REAL,
  orientation    INTEGER,
  duration_ms    INTEGER       -- video
);

-- Manual and Smart Collections (D25/D35); smart rules are stored separately in v6
CREATE TABLE collection (
  id   INTEGER PRIMARY KEY,
  name TEXT NOT NULL
);
CREATE TABLE collection_asset (
  collection_id INTEGER NOT NULL REFERENCES collection(id) ON DELETE CASCADE,
  asset_id      INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
  PRIMARY KEY (collection_id, asset_id)
);

-- v9 (D117): presence marks a Smart Collection; nodes store its rule tree.
CREATE TABLE smart_collection (
  collection_id INTEGER PRIMARY KEY REFERENCES collection(id) ON DELETE CASCADE
);
CREATE TABLE smart_rule_node (
  collection_id INTEGER NOT NULL REFERENCES smart_collection(collection_id) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL, -- 0..127; stable preorder within each tree
  parent INTEGER,           -- NULL at root; otherwise a smaller ordinal
  kind INTEGER NOT NULL,    -- 0 = All, 1 = Any, 2 = predicate
  field TEXT,               -- existing hyphenated CLI field name, for predicates
  text_value TEXT,          -- string predicate value, at most 1024 bytes
  int_value INTEGER,        -- rating 0..5 or category ID 0..10
  PRIMARY KEY(collection_id, ordinal)
  -- v11.sql enforces root/kind/typed-value/parent constraints with CHECKs.
);
-- Triggers reject manual membership insert/update for smart collections and
-- adding rules to collections that already hold manual members.

-- v2: user annotations (D11)
CREATE TABLE keyword (
  id       INTEGER PRIMARY KEY,
  name     TEXT NOT NULL UNIQUE,
  name_raw BLOB
);
CREATE TABLE asset_keyword (
  asset_id   INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
  keyword_id INTEGER NOT NULL REFERENCES keyword(id) ON DELETE CASCADE,
  PRIMARY KEY (asset_id, keyword_id)
);
CREATE TABLE annotation (
  asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
  rating   INTEGER NOT NULL DEFAULT 0 CHECK (rating >= 0 AND rating <= 5),
  label    INTEGER NOT NULL DEFAULT 0 CHECK (label >= 0 AND label <= 10),
  caption TEXT, headline TEXT, creator TEXT, copyright TEXT,
  updated_utc TEXT
);

-- v2: indexes for browse/find
CREATE INDEX idx_asset_folder ON asset(folder_id);
CREATE INDEX idx_asset_name ON asset(name);
CREATE INDEX idx_asset_path ON asset(path);
CREATE INDEX idx_asset_content_hash ON asset(content_hash);
CREATE INDEX idx_folder_parent ON folder(parent_id);
CREATE INDEX idx_asset_keyword_keyword ON asset_keyword(keyword_id);
CREATE INDEX idx_annotation_rating ON annotation(rating);
CREATE INDEX idx_annotation_label ON annotation(label);
```

`AssetQuery` and `find` treat an absent annotation row as rating 0 and label 0. A minimum rating of 0 includes every asset; an exact label of 0 includes both explicitly unlabelled assets and assets without annotations. Smart Collection rules use the same zero defaults.

### v13 image embeddings (D240)

The migration creates an empty `image_embedding` table. The primary key
`asset_id` references `asset.id` with cascading deletion. Each row stores
`asset_uid` and `source_hash` (1–1024 bytes each), `preview_hash` (64 lowercase
hex digits), `model` (1–256 bytes identifying the model and processing
version), `embedding` (3072 bytes, 768 little-endian f32 values) and
`checksum` (32 bytes). SHA-256 covers the little-endian i64 asset ID,
the four text fields in that order, each prefixed with its little-endian
u64 byte length, then the vector bytes.

Search checks the asset UID, content hash, current preview reference, model,
checksum and unit length. A stale or damaged vector is skipped. Removing a
preview hides its result, and restoring the exact reference allows reuse.
[Indexing](development.md#semantic-search) replaces obsolete or damaged
entries. Inserts, changed updates and deletions advance generation without
changing annotation revisions. Identical writes leave generation unchanged.
Read-only access to older schemas reports no index.

### v12 legacy Collection UIDs (D198)

A catalogue ID may occupy all 1,024 bytes allowed for a sync identifier.
When the exact v7-generated `legacy:<catalogue-id>:<numeric-id>` exceeds
that limit, v12 assigns `legacy-long:` followed by the lowercase hexadecimal
SHA-256 digest of the complete original UID, including the catalogue ID.
Independent upgrades of the same catalogue agree. All in-limit UIDs and
existing tombstones, memberships, rules and revisions survive unchanged.
The unique index and tombstone check remain active. A collision rolls
back the migration, including the temporary removal of the immutability
trigger. Generation advances once per repaired row and once for the
schema version. Read-only opens leave the original file untouched.

### v11 color categories (D152)

An asset has one category ID from 1 through 10 or 0 for None. The existing
`annotation.label` and Smart rule `label` predicate store those IDs. The migration
copies annotation and rule rows before installing the replacement tables'
revision, generation and replica text triggers. It preserves indexes, foreign
keys, IDs, category assignments, server-owned text, revisions and replica
baseline bytes. The schema update advances generation once.

### v8 additions (D57)

In v8, `smart_collection.max_rating` is optional and inclusive; v9 retains this predicate as a typed node. The at-least-one-rule constraint includes it, allowing maximum-only rules; a cross-field constraint rejects inverted bounds. Because SQLite cannot replace those table constraints in place, v8 rebuilds the rules table inside the migration transaction, copies every existing rule with NULL maximum, and recreates its membership/revision/generation triggers. Collection UIDs, revisions, manual membership and replica baseline bytes remain unchanged. The schema update advances catalogue generation once. Failed migration rolls back the entire rebuild and can be retried; reopening an upgraded catalogue is idempotent.

### v7 additions (D20/D44, implemented)

`collection.uid TEXT` has a unique index. The migration fills existing rows as `legacy:<catalogue-id>:<numeric-id>`; new rows receive random `collection:<128-bit hex>` UIDs through a trigger. A non-null UID cannot change. Numeric IDs, names, rules and memberships survive migration.

```sql
CREATE TABLE sync_revision (
  kind TEXT NOT NULL CHECK(kind IN ('asset','collection')),
  entity_id INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 0
    CHECK(typeof(revision)='integer' AND revision>=0),
  PRIMARY KEY(kind,entity_id)
);
CREATE TABLE replica_base (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1),
  generation INTEGER NOT NULL CHECK(generation>=0),
  data BLOB NOT NULL CHECK(length(data)<=67108864)
);
CREATE TABLE preview_setting (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1),
  mode TEXT NOT NULL CHECK(mode IN ('embedded','external'))
);
CREATE TABLE preview_blob (
  hash TEXT PRIMARY KEY CHECK(length(hash)=64 AND hash NOT GLOB '*[^0-9a-f]*'),
  bytes BLOB CHECK(bytes IS NULL OR length(bytes)<=16777216)
);
CREATE TABLE preview (
  asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
  hash TEXT NOT NULL REFERENCES preview_blob(hash),
  width INTEGER NOT NULL CHECK(width>0 AND width<=1920),
  height INTEGER NOT NULL CHECK(height>0 AND height<=1920),
  source_hash TEXT NOT NULL
);
```

Every asset and Collection has a revision row. Triggers track rating/label and keyword-membership/name changes per asset; name, Smart rules and manual membership per Collection. Deletion removes the revision row; v10 retains a Collection tombstone with its previous revision for safe retry. Missing assets still conflict during sync. Revisions cover whole editable entities rather than individual fields. Catalogue-data writes advance generation transactionally, including direct CRUD; internal revision/baseline bookkeeping is excluded. Type/range guards abort generation or revision overflow and roll back the triggering write. Schema-version changes also advance generation.

The `edit` command avoids an annotation update when requested rating/label
values are already present, so its no-op result preserves the timestamp and
generation (D82). Catalogue text queries use a connection-local Rust
Unicode case-folded substring function for name/path/description and Smart Collection
text/camera/lens matching (D83/D84). This also matches context-sensitive forms
such as Greek sigma and expansions such as ß/ss. These changes need no migration.

`replica_base` contains the last accepted server generation and a bounded binary baseline of user-editable values/revisions (codec in `icatalog-sync::delta`). It is established in a verified download before replacement, or before initial publication by `clone` (D45). Cloned replicas can immediately upload their first user edits; only manually seeded/untracked copies need the backup-first initial sync. Its presence identifies a replica; no manual mode flag or baseline sidecar is needed. Triggers reject media/metadata/source/folder/preview-setting writes on replicas. Rating/label edits update an existing annotation row while preserving any server-owned caption, headline, creator and copyright; inserting or changing that text on a replica remains forbidden. Collection edits, including deletion (D125), remain available. This baseline replaces D19 fingerprint markers, which are ignored on upgrade. First v2 sync backs up the previous local state and establishes the server baseline without uploading unknown local edits.

Previews default to embedded bytes. External mode records the same hash and reference but stores bytes in `previews/<sha>.jpg` beside the catalogue. JPEG generation is explicit through the engine, using a 1920-pixel maximum long edge and existing media decoding/orientation. Source content-hash changes remove stale references. D168 removal deletes the targeted `preview` rows and their `preview_generator` metadata. Generation, removal and conversion prune unreferenced preview blobs transactionally, retaining blobs shared by another asset (D67). Conversion verifies all referenced bytes before committing; external files are retained. Grid thumbnails keep their existing embedded representation. Generation/cache reads and writes are bounded; SHA-256 verification and filesystem storage live in the engine/media layers. Full protocol, safety and CLI behavior: `docs/sync.md`.

Notes (**Proposed**, per D8):

- **Thumbnail sources.** For current values see [generator metadata](#generator-invalidation-d105-d233). Proposed sources include `legacy_ivc_jfif`, `legacy_ivc_pict`, `exif_ifd1` and `mpf_preview`. The proposed legacy importer would retain embedded JPEGs unchanged.
- **`metadata_raw` rows:** EXIF as one blob, XMP as one packet, IPTC one row per field, `ex??` one row per block. Legacy `tail_blocks` go to scheme `ivc_tail`. Changed-media Update replaces the `xmp_packet` scheme from the new source bytes and removes it when the replacement has no XMP (D80); user annotations remain separate.
- **Source colour display data (D32, EXISTS):** `metadata_raw` scheme `image_info`, keys `color_model` and `icc_profile`, `seq=0`, contain UTF-8 model/profile descriptions from supported source image headers/ICC data. Empty values mean unavailable; both rows are replaced together during import/changed-file Update, so lost profiles clear. Update fills absent rows in older entries, retaining unchanged thumbnail bytes and asset identity. RAW entries store empty values rather than the embedded preview's colour. The existing integer `asset.color_space` is unchanged. No migration or whole ICC blob is needed; `metadata_raw_for_asset_scheme` reads one scheme without loading unrelated binary packets.
- **Legacy `pict` (planned).** Retain raw PICT bytes for items without an embedded JPEG so a future pixmap decoder can generate a thumbnail.
- **User annotations** (keywords, rating, label, caption) are authoritative and stored separately from extracted metadata. Merge/display order: EXIF, then IPTC fills gaps, then XMP overrides, then the user's edit wins.
- **Sources and folders (v4, D21):** `import` makes the import root a `source` (`identity` = its absolute path) and mirrors the directory tree below it into `folder` rows keyed by `(source_id, path)`. Each asset's `folder_id` points at the folder for its own directory. `--kind` declares `optical`/`removable`/`network`; detection by volume identity is **Open**. `update` treats a source whose `last_mount_path` is absent as **offline**: it neither scans it nor marks its assets missing.
- **On-disk folder changes (D146):** the engine updates existing folder paths
  and asset locations in one SQLite transaction. It keeps the existing asset
  IDs and UIDs. The pending operation and its filesystem identities are
  stored beside the catalogue in `<catalogue>.media-operation.json`. Version 2
  journals include the operation ID required for recovery (D148). Inspection
  derives an ID for an existing version 1 journal from the file and its contents.
- **Device provenance (v5, D21):** `source.device_id`/`source.device_label` record the volume or share root and a human label, derived from `last_mount_path` by `device_of` (`/` → `This Mac`, `/Volumes/NAS` → `NAS`, `/mnt/*` and `/media/*` likewise). Both are refreshed on import and update; pre-v5 rows are derived on read by `Source::device()`. This is a display/provenance key, not yet stable hardware identity.

User-annotation tables (D11) and `find` indexes are done (migration v2). Still **Open**: where unknown chunks go.

Manual Collections (D25) use the existing v1 tables without a migration. Collection ids identify albums; display names may repeat. Membership is many-to-many, adding/removing a member is idempotent, and removing membership preserves the asset and its source/folder. `AssetQuery::collection_id` composes with other filters and paging. `collection_ids` (D28) matches membership in any listed collection using EXISTS, so overlapping albums produce no duplicate assets before paging. An empty list matches nothing; an absent list adds no restriction. Both fields, when set, are ANDed, as with all other filters. To bound query allocations and SQLite parameters, the list accepts at most 32,000 ids; larger lists return an InvalidQuery error. This is a query API change without a migration. `all_collections` orders by name then id; `asset_collection_ids` returns membership for a selected asset. Smart Collection rules originated in v6 (D35) and use grouped nodes in v9 (D117); the same queries evaluate them live, including counts and mixed collection unions.

`SmartRules` supports bounded typed All/Any expressions (D117), with existing flat fields retained as an alternative compatibility representation. `SmartExpr` groups contain child expressions; `SmartPredicate` covers the existing fields. Repeated fields are allowed. A collection with no `smart_collection` row is manual. Rules retain ASCII-case-insensitive format alternatives (D109: comma/semicolon/space separators, optional leading dots, JPG/JPE → JPEG and TIF → TIFF), inclusive local capture dates, case-insensitive camera/lens and filename/path substrings, inclusive rating bounds, exact label and exact keyword. Missing metadata cannot satisfy its predicate. Missing annotations have rating and category ID zero.

Expressions require a nonempty group root and are bounded to 128 total nodes, eight group levels, 64 KiB encoded input, and 1024 UTF-8 bytes per string without control characters. Rust validates dates, numeric types/ranges, and structure. Legacy field input still checks ordered ranges; grouped bounds are independent predicates, allowing alternatives such as rating ≥ 4 OR rating ≤ 2. Grouped expressions that exactly fit valid legacy fields canonicalize into that representation. No raw SQL or membership is stored.

Trusted SQL evaluates node predicates against an asset; the catalogue-owned `icatalog_smart_match` aggregate validates and evaluates their All/Any structure. Empty, disconnected, cyclic or otherwise malformed stored trees return an error. Saved membership, collection counts, mixed unions and filtered queries share this matcher. The fixed SQL shape preserves bounded parameter use for up to 32,000 selected collection IDs. `Catalog::count_smart_matches` validates the draft and binds its nodes as a VALUES CTE using the same matcher, writing no catalogue rows or asset result set.

Collection conversion (D231) uses the existing tables and triggers.
`convert_to_smart` validates the new rules before removing explicit members.
`convert_to_manual` reads the bounded tree, removes the Smart row and inserts
matches with a single SQL query using the preview matcher. A savepoint
protects both changes, including the revision and generation increments.
The Collection row stays in place and no deletion tombstone is created.
Conflicting hidden rows block conversion to preserve them for repair.

Schema v9 migrates each old rule row into an All root with a leaf for every populated field. Format lists remain one predicate. Migration copies without firing edit-tracking triggers, preserves Collection IDs/UIDs/revisions, manual memberships and baseline bytes, and advances generation through the schema-version update. Failure rolls back the migration; reopen is idempotent. Node changes track revision/generation, while identical complete-rule saves write nothing. Rule replacement and optional rename remain one engine transaction.

Read-only v6–v8 catalogues (including recovery backups) use a connection-local TEMP view projecting the old flat columns into equivalent node rows. Their on-disk bytes, schema and revisions remain unchanged. The adapter is enabled only for recorded legacy versions; missing rule tables in v9 are corruption, not a reason to fall back.

Pending `snapshot_ready` recovery defers Context migration until the recorded
file generation/digest have been verified and the journal finalized. During
writable open, brief probes allow SQLite to roll back interrupted writes in
the catalogue and its companion before checking the recovery phase (D187).
The retained connection stays read-only while recovery is pending or the
companion cannot be validated. Migration resumes after successful recovery.

Schema v10 (D125) removes the replica Collection-delete guard and adds
`collection_tombstone(uid TEXT PRIMARY KEY, revision INTEGER NOT NULL)`. A
Collection delete stores its stable UID and last revision before removing its
revision row. Reusing a deleted UID is rejected, so a repeated deletion upload
cannot refer to a different Collection. Membership and Smart rules still cascade;
assets remain. Tombstones are retained without automatic pruning and travel in catalogue snapshots, while the replica
baseline format and HTTP protocol version remain unchanged. Older applications
refuse v10 catalogues; update server and clients together.


`AssetQuery::folder_recursive` (D43) optionally includes all descendants of `folder_id` using `folder.parent_id`. The recursive SQL CTE deduplicates folder ids with `UNION`, so cyclic links terminate and assets appear once. Filtering happens before paging and composes with other predicates; names, path prefixes and UI expansion state do not determine membership. The default remains exact-folder matching. Unassigned (`folder_id_null = Some(true)`) takes precedence; recursion without a folder id has no effect. The desktop enables recursion for folder browsing. No migration or catalogue write.

`rename_collection` (D36) updates only the name of an existing collection, regardless of kind; ids, members and smart rules are unchanged. The engine `collection rename` action applies the creation-name validation and atomic transaction. Duplicate names remain allowed. No schema migration is required.

`collection set-rules` may also rename the Smart Collection (D38): optional `--name` uses the existing validation and updates `collection.name` in the same engine transaction as `smart_collection` replacement. Any error rolls both back. Omitted names preserve the existing value, and ids/asset identity remain stable. No migration.

### Generated descriptions (D163)

One `metadata_raw` row per described asset uses scheme `description`, key
`v1`, sequence 0. The UTF-8 JSON blob records `text`, `model` (including the
revision and pipeline version), `asset_uid`, `source_hash` and `preview_hash`.
Reads ignore malformed, oversized or stale records. Source hashes must match
both asset and preview, and the preview hash and asset UID must match their
current rows. A successful model switch (D164) replaces this derived row
for the asset, leaving `annotation.caption` unchanged. There is no per-model
history. Existing triggers advance generation, block replica
writes and cascade asset deletion. Descriptions require no additional migration.

General text searches include the description via the metadata primary key
and a Unicode substring predicate. Search diagnostics reuse this predicate
to report current description matches (D244). The description-only filter matches the
text alone. Smart Collection text rules continue to match filename/path.

## 4. Open items

- **Image analysis.** Evaluate search indexing at library scale. The People
  proposal needs confirmed person assignments and local embedding storage.

- **Encoding:** resolved by D10 (decoded text plus raw bytes). Mac Roman detection remains an `ivc` RE item.
- **Path normalisation:** Import and Update recognise confirmed case-only filename aliases within a directory (D216). Broader questions include path separators (legacy Mac paths versus POSIX/Windows), case, Unicode normalisation, and the rule that a catalogued path is never trusted to stay inside a directory (**Decided** in golden rules; representation **Open**).
- Stable asset UIDs are used by D20 sync and preserved when a whole source is relinked (D143). Detecting individual files moved within a source remains open.
- **Source identity:** the absolute import-root path. D143 relinks a moved root by updating its identity and mount path in place while preserving the source ID. Automatic volume UUID/label detection remains **Open**.
- `size_class` (long edge in pixels, grid = 256), `source` (`"rendered"` for ordinary raster images), `derived_from` (`"<file_size>:<mtime>"`) and `content_hash` (`"sha256:<hex>"`) are **RESOLVED per D13**. New imports use a random 128-bit `asset.uid` prefixed with `asset:` (D147). Import and Update deduplicate by `content_hash`. Existing rows retain their original UIDs, including historical hash-based IDs (D66). Since D31, generator version 2 sets `orientation_applied` true when a valid EXIF orientation (1–8, including identity) has been applied to the thumbnail pixels. Thumbnail width/height describe the oriented pixels; asset dimensions and `asset_meta.orientation` retain source values. Missing/invalid orientation leaves pixels unchanged and the flag false. Older false-flag thumbnails use stored asset orientation at display time without a migration or rewrite. Raw-versus-decoded metadata storage is answered by D8.

## 5. Test requirements

**Decided:** synthetic and round-trip tests for the catalogue; public-domain images only. **Proposed:** import tests built from the `ivc` sample oracles; migration tests from every prior version; hostile-input tests (truncated or mutated bytes into import must return `Err`).

D46 desktop sync uses the same v7 replica baseline and L3 commands without a migration. D99 stores URL and behavior settings outside SQLite in optional local `<catalogue>.sync.toml` preferences; token/CA file paths are stored only by opt-in, and token contents are never stored. These preferences are not catalogue data or uploaded state. Legacy `<catalogue>.sync-url` files migrate to the new settings format. The companion recovery journal is documented above and likewise does not change catalogue schema.

### Generator invalidation (D105, D233)

`thumbnail.generator_version` is 4 for assets with format `heic` or `avif`
and 3 otherwise. Update checks this value before reusing a thumbnail.
Stored preview generation uses the same version and records `metadata_raw` scheme
`preview_generator`, key `jpeg`, seq 0, UTF-8 value
`<generator-version>:<preview-hash>`. It complements the unchanged source hash
and verified stored blob; absent/older/mismatched markers cause regeneration.

`thumbnail.source` records how the media adapter obtained the thumbnail.

| Value | Origin |
|---|---|
| `heif_thumbnail` | Decoded thumbnail linked to the primary HEIC or AVIF image (D232). A decoded primary uses `rendered`. |
| `raw_preview` | Embedded RAW preview |
| `psd_resource` | Photoshop thumbnail resource |
| `clip_canvas_preview` | CLIP saved canvas |
| `reb_canvas_preview` | Rebelle saved canvas |
| `ptg_canvas_preview` | ArtRage saved canvas |
| `moko_preview` | Moko saved root PNG |
| `procreate_quicklook` | Procreate or ProCraft QuickLook image |
| `rendered` | Other paths, including ordinary raster decoding and RAW conversion |

True source pixel dimensions remain nullable; PDF points/preview dimensions do not
replace unknown canvas dimensions. This media preparation adds no schema or protocol change.
