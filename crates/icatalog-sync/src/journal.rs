//! Durable conflict drafts and interrupted-sync markers, kept beside the
//! replaceable catalogue so snapshot swaps cannot discard recovery state.
use crate::{delta, Result, SyncError};
use icatalog_engine::Context;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const MAX_RECORD: usize = 64 * 1024 * 1024;
const MAX_RECOVERY_PATH_BYTES: usize = 32 * 1024;
const MAX_STAGED_NAME_BYTES: usize = 1024;
const MAX_RECOVERY_PHASE_BYTES: usize = 32;
const MAX_SESSION_ID_BYTES: usize = 128;
const MAX_CONFLICT_KEY_BYTES: usize = 4096;

fn path(ctx: &Context) -> Result<PathBuf> {
    ctx.sync_state_path().ok_or_else(|| {
        SyncError::Protocol("durable sync recovery requires an on-disk catalogue".into())
    })
}

fn companion_exists(ctx: &Context) -> Result<bool> {
    let path = path(ctx)?;
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
        Ok(metadata) if metadata.file_type().is_file() => Ok(true),
        Ok(_) => Err(SyncError::Integrity(
            "sync recovery companion is not a regular file".into(),
        )),
    }
}

pub(crate) fn open(ctx: &Context) -> Result<icatalog_catalog::sync_state::SyncStateDb> {
    let row = ctx
        .catalog()
        .catalogue()?
        .ok_or_else(|| SyncError::Protocol("local catalogue is not initialised".into()))?;
    let state = icatalog_catalog::sync_state::SyncStateDb::open(ctx.path(), &row.id, true)?;
    state.connection().execute_batch(
        "CREATE TABLE IF NOT EXISTS state(key TEXT PRIMARY KEY, value INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS sync_conflict(
           key TEXT PRIMARY KEY, local_record BLOB NOT NULL, server_record BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sync_choice(
           key TEXT NOT NULL REFERENCES sync_conflict(key) ON DELETE CASCADE,
           field TEXT NOT NULL, choice TEXT NOT NULL,
           PRIMARY KEY(key,field)
         );
         CREATE TABLE IF NOT EXISTS sync_recovery(
           singleton INTEGER PRIMARY KEY CHECK(singleton=1), phase TEXT NOT NULL,
           backup_path BLOB, staged_path TEXT, local_generation INTEGER, server_generation INTEGER,
           expected_digest TEXT
         );
         CREATE TABLE IF NOT EXISTS sync_resolution(
           key TEXT PRIMARY KEY REFERENCES sync_conflict(key), merged_record BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sync_session(
           singleton INTEGER PRIMARY KEY CHECK(singleton=1), session_id TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sync_upload(
           singleton INTEGER PRIMARY KEY CHECK(singleton=1), digest BLOB NOT NULL, keys BLOB NOT NULL
         );",
    )?;
    Ok(state)
}

// Reuse the bounded generation + entity-key encoding. Bind it to the exact
// server baseline, including its revisions, without duplicating the baseline.
fn upload_digest(baseline: &[u8], keys: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(Sha256::digest(baseline))
        .chain_update(keys)
        .finalize()
        .into()
}

pub(crate) fn remember_upload(
    ctx: &Context,
    baseline: &(i64, Vec<u8>),
    keys: &[String],
) -> Result<()> {
    let bytes = delta::encode_reply(baseline.0, keys)?;
    let digest = upload_digest(&baseline.1, &bytes);
    open(ctx)?.connection().execute(
        "INSERT INTO sync_upload(singleton,digest,keys) VALUES(1,?1,?2)
         ON CONFLICT(singleton) DO UPDATE SET digest=excluded.digest,keys=excluded.keys",
        params![digest, bytes],
    )?;
    Ok(())
}

pub(crate) fn upload_keys(ctx: &Context, baseline: Option<&(i64, Vec<u8>)>) -> Result<Vec<String>> {
    if !companion_exists(ctx)? {
        return Ok(Vec::new());
    }
    let conn = open_read(ctx)?;
    if !has_table(&conn, "sync_upload")? {
        return Ok(Vec::new());
    }
    let record = conn
        .query_row(
            "SELECT CASE WHEN typeof(digest)='blob' AND length(digest)=32 THEN digest END,
                CASE WHEN typeof(keys)='blob' AND length(keys)<=?1 THEN keys END
         FROM sync_upload WHERE singleton=1",
            [icatalog_catalog::MAX_SYNC_BYTES as i64],
            |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?)),
        )
        .optional()?;
    let Some((digest, bytes)) = record else {
        return Ok(Vec::new());
    };
    let (generation, keys) = delta::decode_reply(&bytes)?;
    if baseline
        .is_none_or(|(base, data)| *base != generation || digest != upload_digest(data, &bytes))
    {
        return Err(SyncError::Integrity(
            "pending upload does not match the replica baseline; check the catalogue and its sync recovery companion".into(),
        ));
    }
    Ok(keys)
}

fn open_read(ctx: &Context) -> Result<Connection> {
    let row = ctx
        .catalog()
        .catalogue()?
        .ok_or_else(|| SyncError::Protocol("local catalogue is not initialised".into()))?;
    Ok(icatalog_catalog::sync_state::SyncStateDb::open(
        ctx.path(),
        &row.id,
        false,
    )?)
    .map(|state| state.into_connection())
}

fn has_table(conn: &Connection, table: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [table],
        |r| r.get(0),
    )?)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredConflict {
    pub key: String,
    pub local: delta::Change,
    pub server: RecoveryValue,
    pub choices: Vec<(String, String)>,
}

impl StoredConflict {
    pub(crate) fn different_collection_types(&self) -> bool {
        matches!(
            (&self.local.value, &self.server),
            (delta::Value::Collection(local), RecoveryValue::Change(delta::Change {
                value: delta::Value::Collection(server), ..
            })) if local.rules.is_some() != server.rules.is_some()
        )
    }
}

// Older clients asked separately about the type label and the member list.
// Neither choice authorises replacing the complete definition.
pub(crate) const COLLECTION_DEFINITION: &str = "collection-definition-v1";

/// Absences exist only in the companion. The conflict key and local draft
/// identify the missing entity. A Collection draft already includes its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecoveryValue {
    Change(delta::Change),
    DeletedAsset { name: String },
    AbsentCollection,
}

impl RecoveryValue {
    const DELETED_ASSET_TAG: &[u8] = b"deleted-asset-v1\0";

    const ABSENT_COLLECTION_TAG: &[u8] = b"absent-collection-v1\0";

    pub(crate) fn is_absent(&self) -> bool {
        matches!(self, Self::DeletedAsset { .. } | Self::AbsentCollection)
    }

    pub(crate) fn deleted_asset(name: &str) -> Self {
        Self::DeletedAsset {
            name: name.chars().take(256).collect(),
        }
    }

    fn matches_key(&self, key: &str) -> bool {
        match self {
            Self::Change(change) => change.key() == key,
            Self::DeletedAsset { .. } => key.starts_with("asset:"),
            Self::AbsentCollection => key.starts_with("collection:"),
        }
    }

    fn pack(&self, id: &str) -> Result<Vec<u8>> {
        match self {
            Self::Change(change) => pack(id, change),
            Self::AbsentCollection => Ok(Self::ABSENT_COLLECTION_TAG.to_vec()),
            Self::DeletedAsset { name } => {
                let mut bytes = Self::DELETED_ASSET_TAG.to_vec();
                bytes.extend_from_slice(name.as_bytes());
                Ok(bytes)
            }
        }
    }

    fn unpack(bytes: &[u8]) -> Result<Self> {
        if bytes == Self::ABSENT_COLLECTION_TAG {
            return Ok(Self::AbsentCollection);
        }
        if let Some(name) = bytes.strip_prefix(Self::DELETED_ASSET_TAG) {
            let name = std::str::from_utf8(name)
                .ok()
                .filter(|name| name.len() <= 1024 && name.chars().count() <= 256)
                .ok_or_else(|| {
                    SyncError::Integrity("invalid deleted asset name in recovery".into())
                })?;
            return Ok(Self::DeletedAsset { name: name.into() });
        }
        Ok(Self::Change(unpack(bytes)?))
    }
}

fn pack(id: &str, value: &delta::Change) -> Result<Vec<u8>> {
    let bytes = delta::encode(id, std::slice::from_ref(value))?;
    if bytes.len() > MAX_RECORD {
        return Err(SyncError::Protocol(
            "conflict draft exceeds sync limit".into(),
        ));
    }
    Ok(bytes)
}

fn unpack(bytes: &[u8]) -> Result<delta::Change> {
    if bytes.len() > MAX_RECORD {
        return Err(SyncError::Integrity(
            "stored conflict draft exceeds sync limit".into(),
        ));
    }
    let (_, mut changes) = delta::decode(bytes)?;
    if changes.len() != 1 {
        return Err(SyncError::Integrity("invalid stored conflict draft".into()));
    }
    changes
        .pop()
        .ok_or_else(|| SyncError::Integrity("missing stored conflict draft".into()))
}

pub(crate) struct SnapshotRecovery<'a> {
    pub catalogue_id: &'a str,
    pub conflicts: &'a [StoredConflict],
    pub staged_name: Option<&'a str>,
    pub backup_path: Option<&'a Path>,
    pub local_generation: i64,
    pub server_generation: i64,
    pub baseline_digest: &'a str,
    pub expected_digest: &'a str,
}

pub(crate) fn replace_conflicts(ctx: &Context, snapshot: SnapshotRecovery<'_>) -> Result<()> {
    if snapshot.conflicts.len() > icatalog_catalog::MAX_SYNC_ROWS {
        return Err(SyncError::Protocol(
            "conflict recovery data exceeds the sync limit".into(),
        ));
    }
    if snapshot
        .staged_name
        .is_some_and(|name| name.len() > MAX_STAGED_NAME_BYTES)
        || snapshot.expected_digest.len() != 64
        || !snapshot
            .expected_digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(SyncError::Protocol(
            "invalid staged snapshot recovery metadata".into(),
        ));
    }
    let mut state = open(ctx)?;
    let tx = state.connection_mut().transaction()?;
    tx.execute("DELETE FROM sync_resolution", [])?;
    tx.execute("DELETE FROM sync_choice", [])?;
    tx.execute("DELETE FROM sync_conflict", [])?;
    let mut stored_bytes = 0usize;
    for StoredConflict {
        key, local, server, ..
    } in snapshot.conflicts
    {
        if key.len() > MAX_CONFLICT_KEY_BYTES || key != &local.key() || !server.matches_key(key) {
            return Err(SyncError::Protocol(
                "invalid or oversized conflict recovery key".into(),
            ));
        }
        let local = pack(snapshot.catalogue_id, local)?;
        let server = server.pack(snapshot.catalogue_id)?;
        stored_bytes = stored_bytes
            .checked_add(local.len())
            .and_then(|n| n.checked_add(server.len()))
            .ok_or_else(|| {
                SyncError::Protocol("conflict recovery data exceeds the sync limit".into())
            })?;
        if stored_bytes > icatalog_catalog::MAX_SYNC_BYTES {
            return Err(SyncError::Protocol(
                "conflict recovery data exceeds the sync limit".into(),
            ));
        }
        tx.execute(
            "INSERT INTO sync_conflict(key,local_record,server_record) VALUES(?1,?2,?3)",
            params![key, local, server],
        )?;
    }
    let backup_bytes = snapshot
        .backup_path
        .map(|backup| encode_path(&std::path::absolute(backup)?))
        .transpose()?;
    tx.execute("INSERT INTO sync_recovery(singleton,phase,backup_path,staged_path,local_generation,server_generation,expected_digest) VALUES(1,'snapshot_ready',?1,?2,?3,?4,?5) ON CONFLICT(singleton) DO UPDATE SET phase=excluded.phase,backup_path=excluded.backup_path,staged_path=excluded.staged_path,local_generation=excluded.local_generation,server_generation=excluded.server_generation,expected_digest=excluded.expected_digest", params![backup_bytes,snapshot.staged_name,snapshot.local_generation,snapshot.server_generation,snapshot.expected_digest])?;
    if snapshot.conflicts.is_empty() {
        tx.execute("DELETE FROM sync_session", [])?;
    } else {
        tx.execute(
            "INSERT INTO sync_session(singleton,session_id) VALUES(1,?1) ON CONFLICT(singleton) DO UPDATE SET session_id=excluded.session_id",
            [format!("{}.{}", new_session_id(), snapshot.baseline_digest)],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Check the server state the user reviewed, under the catalogue writer
/// reservation. Local generation can legitimately advance during recovery.
pub(crate) fn verify_resolution_base(ctx: &Context, conflicts: &[StoredConflict]) -> Result<()> {
    let mismatch = || {
        SyncError::Integrity(
            "replica baseline changed since the conflict was reviewed. \
             Reopen the original replica with its sync companion."
                .into(),
        )
    };
    let (generation, data) = ctx.catalog().replica_base()?.ok_or_else(mismatch)?;
    let conn = open_read(ctx)?;
    let tx = conn.unchecked_transaction()?;
    let expected: i64 = tx.query_row(
        "SELECT server_generation FROM sync_recovery WHERE singleton=1",
        [],
        |row| row.get(0),
    )?;
    if generation != expected {
        return Err(mismatch());
    }
    let id = catalogue_id(ctx)?;
    let session = stored_session_id(&tx, &id, conflicts)?.ok_or_else(mismatch)?;
    if let Some((_, digest)) = session.split_once('.') {
        if digest != format!("{:x}", Sha256::digest(&data)) {
            return Err(mismatch());
        }
        return Ok(());
    }
    // Older journals only recorded the generation and the individual
    // server states. Compare each value and its revision, including absences.
    let (base_id, records) = delta::decode(&data)?;
    let base: std::collections::BTreeMap<_, _> = records
        .into_iter()
        .map(|record| (record.key(), record))
        .collect();
    if base_id != id
        || !conflicts
            .iter()
            .all(|item| match (&item.server, base.get(&item.key)) {
                (server, None) => server.is_absent(),
                (RecoveryValue::Change(server), Some(record)) => {
                    server.revision() == record.revision() && server.same_value(record)
                }
                _ => false,
            })
    {
        return Err(mismatch());
    }
    Ok(())
}

pub(crate) fn prepare_resolution(
    ctx: &Context,
    session: &str,
    phase: Option<&str>,
    reviewed: &[StoredConflict],
    records: &[(String, RecoveryValue)],
) -> Result<()> {
    let id = catalogue_id(ctx)?;
    let mut state = open(ctx)?;
    let tx = state
        .connection_mut()
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = conflicts_from(&tx)?;
    validate_session_id(session, session_id_from(&tx, &id, &current)?.as_deref())?;
    if recovery_phase_from(&tx)?.as_deref() != phase || current != reviewed {
        return Err(SyncError::Protocol(
            "conflict choices or recovery phase changed; refresh the conflict list before applying"
                .into(),
        ));
    }
    tx.execute("DELETE FROM sync_resolution", [])?;
    let mut stored_bytes = 0usize;
    for (key, record) in records {
        if key.len() > MAX_CONFLICT_KEY_BYTES || !record.matches_key(key) {
            return Err(SyncError::Protocol(
                "invalid or oversized conflict resolution key".into(),
            ));
        }
        let record = record.pack(&id)?;
        stored_bytes = stored_bytes.checked_add(record.len()).ok_or_else(|| {
            SyncError::Protocol("conflict resolution exceeds the sync limit".into())
        })?;
        if stored_bytes > icatalog_catalog::MAX_SYNC_BYTES {
            return Err(SyncError::Protocol(
                "conflict resolution exceeds the sync limit".into(),
            ));
        }
        tx.execute(
            "INSERT INTO sync_resolution(key,merged_record) VALUES(?1,?2)",
            params![key, record],
        )?;
    }
    tx.execute(
        "UPDATE sync_recovery SET phase='applying' WHERE singleton=1",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn resolution_records(ctx: &Context) -> Result<Vec<(String, RecoveryValue)>> {
    let state = open_read(ctx)?;
    let mut stmt = state.prepare("SELECT CASE WHEN length(CAST(key AS BLOB))<=?1 THEN key END,CASE WHEN length(merged_record)<=?2 THEN merged_record END FROM sync_resolution ORDER BY key LIMIT ?3")?;
    let rows = stmt.query_map(
        params![
            MAX_CONFLICT_KEY_BYTES as i64,
            MAX_RECORD as i64,
            icatalog_catalog::MAX_SYNC_ROWS as i64 + 1
        ],
        |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<Vec<u8>>>(1)?,
            ))
        },
    )?;
    let mut out = Vec::new();
    let mut stored_bytes = 0usize;
    for row in rows {
        let (key, bytes) = row?;
        let key = key.ok_or_else(|| {
            SyncError::Integrity("stored conflict resolution key exceeds its size limit".into())
        })?;
        let bytes = bytes.ok_or_else(|| {
            SyncError::Integrity("stored conflict resolution exceeds its size limit".into())
        })?;
        stored_bytes = stored_bytes.checked_add(bytes.len()).ok_or_else(|| {
            SyncError::Integrity("stored conflict resolution exceeds its size limit".into())
        })?;
        if out.len() >= icatalog_catalog::MAX_SYNC_ROWS
            || stored_bytes > icatalog_catalog::MAX_SYNC_BYTES
        {
            return Err(SyncError::Integrity(
                "stored conflict resolution exceeds its size limit".into(),
            ));
        }
        let value = RecoveryValue::unpack(&bytes)?;
        if !value.matches_key(&key) {
            return Err(SyncError::Integrity(
                "stored conflict resolution key does not match its value".into(),
            ));
        }
        out.push((key, value));
    }
    Ok(out)
}

/// Another process can finish recovery after the catalogue writer closes.
/// Only the owner of this exact staged replacement can retire its upload.
pub(crate) fn finish_snapshot(
    ctx: &Context,
    staged_name: &str,
    digest: &str,
    installed: bool,
) -> Result<()> {
    let mut state = open(ctx)?;
    let tx = state
        .connection_mut()
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let changed = tx.execute(
        "UPDATE sync_recovery SET phase=?1
         WHERE singleton=1 AND phase='snapshot_ready' AND staged_path=?2 AND expected_digest=?3",
        params![
            if installed { "conflicts" } else { "retry" },
            staged_name,
            digest
        ],
    )?;
    if changed != 1 {
        return Err(SyncError::Integrity(
            "snapshot recovery changed; reopen the replica and check sync status".into(),
        ));
    }
    if installed {
        let conflicts: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM sync_conflict)", [], |row| {
                row.get(0)
            })?;
        if !conflicts {
            clear_records(&tx)?;
        }
        tx.execute("DELETE FROM sync_upload", [])?;
        tx.execute(
            "INSERT INTO state(key,value) VALUES('sync-required',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [conflicts],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn mark_applied(ctx: &Context, session: &str) -> Result<()> {
    let id = catalogue_id(ctx)?;
    let mut state = open(ctx)?;
    let tx = state
        .connection_mut()
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = conflicts_from(&tx)?;
    validate_session_id(session, session_id_from(&tx, &id, &current)?.as_deref())?;
    let updated = tx.execute(
        "UPDATE sync_recovery SET phase='applied' WHERE singleton=1 AND phase IN ('applying','applied')",
        [],
    )?;
    if updated != 1 {
        return Err(SyncError::Protocol(
            "conflict recovery phase changed; refresh the conflict list".into(),
        ));
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn conflicts(ctx: &Context) -> Result<Vec<StoredConflict>> {
    if !companion_exists(ctx)? {
        return Ok(Vec::new());
    }
    let state = open_read(ctx)?;
    conflicts_from(&state)
}

fn conflicts_from(conn: &Connection) -> Result<Vec<StoredConflict>> {
    if !has_table(conn, "sync_conflict")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT CASE WHEN length(CAST(key AS BLOB))<=?1 THEN key END,CASE WHEN length(local_record)<=?2 THEN local_record END,CASE WHEN length(server_record)<=?2 THEN server_record END FROM sync_conflict ORDER BY key LIMIT ?3")?;
    let rows = stmt.query_map(
        params![
            MAX_CONFLICT_KEY_BYTES as i64,
            MAX_RECORD as i64,
            icatalog_catalog::MAX_SYNC_ROWS as i64 + 1
        ],
        |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<Vec<u8>>>(1)?,
                r.get::<_, Option<Vec<u8>>>(2)?,
            ))
        },
    )?;
    let mut out = Vec::new();
    let mut stored_bytes = 0usize;
    let mut count = 0usize;
    for row in rows {
        let (key, local, server) = row?;
        let key = key.ok_or_else(|| {
            SyncError::Integrity("stored conflict key exceeds its size limit".into())
        })?;
        let local = local.ok_or_else(|| {
            SyncError::Integrity("stored conflict draft exceeds its size limit".into())
        })?;
        let server = server.ok_or_else(|| {
            SyncError::Integrity("stored conflict draft exceeds its size limit".into())
        })?;
        count = count.saturating_add(1);
        stored_bytes = stored_bytes
            .checked_add(local.len())
            .and_then(|n| n.checked_add(server.len()))
            .ok_or_else(|| {
                SyncError::Integrity("stored conflict recovery data exceeds limits".into())
            })?;
        if count > icatalog_catalog::MAX_SYNC_ROWS
            || stored_bytes > icatalog_catalog::MAX_SYNC_BYTES
        {
            return Err(SyncError::Integrity(
                "stored conflict recovery data exceeds limits".into(),
            ));
        }
        let mut choices_stmt = conn.prepare("SELECT CASE WHEN length(CAST(field AS BLOB))<=256 THEN field END,CASE WHEN length(CAST(choice AS BLOB))<=16 THEN choice END FROM sync_choice WHERE key=?1 ORDER BY field LIMIT 33")?;
        let choices = choices_stmt
            .query_map([&key], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            })?
            .map(|result| {
                result
                    .map(|(field, choice)| (field.unwrap_or_default(), choice.unwrap_or_default()))
            })
            .collect::<std::result::Result<Vec<(String, String)>, _>>()?;
        if choices.len() > 32
            || choices
                .iter()
                .any(|(field, choice)| field.is_empty() || choice.is_empty())
        {
            return Err(SyncError::Integrity(
                "stored conflict choices exceed their size limits".into(),
            ));
        }
        let local = unpack(&local)?;
        let server = RecoveryValue::unpack(&server)?;
        if local.key() != key
            || !server.matches_key(&key)
            || (server.is_absent()
                && matches!(local.value, delta::Value::CollectionDeletion { .. }))
        {
            return Err(SyncError::Integrity(
                "stored conflict key does not match its drafts".into(),
            ));
        }
        out.push(StoredConflict {
            key,
            local,
            server,
            choices,
        });
    }
    Ok(out)
}

pub(crate) fn choose(
    ctx: &Context,
    session: &str,
    key: &str,
    field: &str,
    choice: &str,
) -> Result<String> {
    if key.is_empty()
        || key.len() > MAX_CONFLICT_KEY_BYTES
        || field.is_empty()
        || field.len() > 256
        || choice.len() > 16
    {
        return Err(SyncError::Protocol(
            "conflict choice identifier exceeds its size limit".into(),
        ));
    }
    let id = catalogue_id(ctx)?;
    let mut state = open(ctx)?;
    let tx = state
        .connection_mut()
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = conflicts_from(&tx)?;
    validate_session_id(session, session_id_from(&tx, &id, &current)?.as_deref())?;
    match recovery_phase_from(&tx)?.as_deref() {
        None | Some("conflicts") => {}
        Some("applying" | "applied") => return Err(SyncError::Protocol(
            "a prepared conflict resolution is pending; retry apply before changing any choices"
                .into(),
        )),
        Some(_) => {
            return Err(SyncError::Protocol(
                "complete pending sync recovery before changing conflict choices".into(),
            ))
        }
    }
    let Some(conflict) = current.iter().find(|conflict| conflict.key == key) else {
        return Err(SyncError::Protocol(
            "conflict key is not in the recovery journal".into(),
        ));
    };
    if conflict.server.is_absent() && (field != "existence" || choice != "server") {
        return Err(SyncError::Protocol(
            "an absent server record requires the server choice for existence".into(),
        ));
    }
    let removed_legacy = field == COLLECTION_DEFINITION
        && tx.execute(
            "DELETE FROM sync_choice WHERE key=?1 AND field IN ('type','members')",
            [key],
        )? > 0;
    if conflict
        .choices
        .iter()
        .any(|(name, value)| name == field && value == choice)
    {
        if !removed_legacy {
            return Ok(session.to_owned());
        }
    } else {
        tx.execute("INSERT INTO sync_choice(key,field,choice) VALUES(?1,?2,?3) ON CONFLICT(key,field) DO UPDATE SET choice=excluded.choice", params![key,field,choice])?;
    }
    // Return only the review we just saved, even if another process commits
    // a different choice as soon as this writer releases its lock.
    drop(current);
    let saved = session_id_from(&tx, &id, &conflicts_from(&tx)?)?
        .ok_or_else(|| SyncError::Integrity("missing conflict session after choice".into()))?;
    tx.commit()?;
    Ok(saved)
}

pub(crate) fn clear_conflicts(ctx: &Context) -> Result<()> {
    let mut state = open(ctx)?;
    let tx = state.connection_mut().transaction()?;
    clear_records(&tx)?;
    tx.commit()?;
    Ok(())
}

fn clear_records(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM sync_resolution", [])?;
    conn.execute("DELETE FROM sync_choice", [])?;
    conn.execute("DELETE FROM sync_conflict", [])?;
    conn.execute("DELETE FROM sync_recovery", [])?;
    conn.execute("DELETE FROM sync_session", [])?;
    Ok(())
}

pub(crate) fn session_id(ctx: &Context) -> Result<Option<String>> {
    Ok(review(ctx)?.0)
}

/// The ID and all displayed decisions must come from one journal snapshot.
pub(crate) fn review(ctx: &Context) -> Result<(Option<String>, Vec<StoredConflict>)> {
    if !companion_exists(ctx)? {
        return Ok((None, Vec::new()));
    }
    let id = catalogue_id(ctx)?;
    let conn = open_read(ctx)?;
    let tx = conn.unchecked_transaction()?;
    let conflicts = conflicts_from(&tx)?;
    Ok((session_id_from(&tx, &id, &conflicts)?, conflicts))
}

fn catalogue_id(ctx: &Context) -> Result<String> {
    Ok(ctx
        .catalog()
        .catalogue()?
        .ok_or_else(|| SyncError::Integrity("active catalogue is not initialised".into()))?
        .id)
}

fn session_id_from(
    conn: &Connection,
    catalogue_id: &str,
    conflicts: &[StoredConflict],
) -> Result<Option<String>> {
    let session = stored_session_id(conn, catalogue_id, conflicts)?;
    let Some(id) = session.as_deref() else {
        return Ok(None);
    };
    // Require a fresh review even if an old client had no choices yet.
    let has_conversion = conflicts
        .iter()
        .any(StoredConflict::different_collection_types);
    if !has_conversion && conflicts.iter().all(|conflict| conflict.choices.is_empty()) {
        return Ok(session);
    }
    // Bind the durable session to the choices on every page, including
    // choices saved by older clients. conflicts_from orders by key and field.
    let mut digest = Sha256::new();
    digest.update(b"icatalog-conflict-review-v1");
    if has_conversion {
        digest.update(COLLECTION_DEFINITION.as_bytes());
    }
    let mut add = |text: &str| {
        digest.update((text.len() as u64).to_le_bytes());
        digest.update(text.as_bytes());
    };
    add(catalogue_id);
    add(id);
    for conflict in conflicts {
        for (field, choice) in &conflict.choices {
            add(&conflict.key);
            add(field);
            add(choice);
        }
    }
    Ok(Some(format!("review-{:x}", digest.finalize())))
}

fn stored_session_id(
    conn: &Connection,
    catalogue_id: &str,
    conflicts: &[StoredConflict],
) -> Result<Option<String>> {
    if conflicts.is_empty() {
        return Ok(None);
    }
    let existing = if has_table(conn, "sync_session")? {
        let row = conn.query_row(
            "SELECT length(CAST(session_id AS BLOB)),CASE WHEN length(CAST(session_id AS BLOB))<=?1 THEN session_id END FROM sync_session WHERE singleton=1",
            [MAX_SESSION_ID_BYTES as i64],
            |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?;
        match row {
            None => None,
            Some((Some(length), Some(session))) if length <= MAX_SESSION_ID_BYTES as i64 => {
                Some(session)
            }
            Some((Some(length), _)) if length > MAX_SESSION_ID_BYTES as i64 => {
                return Err(SyncError::Integrity(
                    "stored conflict session identifier exceeds its size limit".into(),
                ));
            }
            Some(_) => {
                return Err(SyncError::Integrity(
                    "stored conflict session identifier is missing or invalid".into(),
                ));
            }
        }
    } else {
        None
    };
    if let Some(session) = existing {
        if session.is_empty() || session.len() > MAX_SESSION_ID_BYTES {
            return Err(SyncError::Integrity(
                "stored conflict session identifier is invalid".into(),
            ));
        }
        return Ok(Some(session));
    }
    // Older companion journals predate explicit session IDs. Derive a stable,
    // read-only identity from their immutable local/server conflict payloads.
    let mut digest = Sha256::new();
    digest.update(b"icatalog-legacy-conflict-session-v1");
    digest.update(catalogue_id.as_bytes());
    for conflict in conflicts {
        digest.update(conflict.key.as_bytes());
        digest.update(pack(catalogue_id, &conflict.local)?);
        digest.update(conflict.server.pack(catalogue_id)?);
    }
    let digest = digest.finalize();
    let session = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(Some(format!("legacy-{session}")))
}

pub(crate) fn validate_session(ctx: &Context, supplied: &str) -> Result<()> {
    validate_session_id(supplied, session_id(ctx)?.as_deref())
}

pub(crate) fn validate_session_id(supplied: &str, session: Option<&str>) -> Result<()> {
    if supplied.len() > MAX_SESSION_ID_BYTES || supplied.is_empty() {
        return Err(SyncError::Protocol(
            "invalid conflict session identifier".into(),
        ));
    }
    let expected = session.ok_or_else(|| {
        SyncError::Protocol("there is no active conflict session; refresh the conflict list".into())
    })?;
    if supplied != expected {
        return Err(SyncError::Protocol(
            "conflict session changed; refresh the conflict list before continuing".into(),
        ));
    }
    Ok(())
}

fn new_session_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{:032x}-{:x}-{:x}", time, std::process::id(), seq)
}

pub(crate) fn has_unresolved(ctx: &Context) -> Result<bool> {
    Ok(!conflicts(ctx)?.is_empty())
}

pub(crate) fn verify_absent_drafts(
    catalogue: &icatalog_catalog::Catalog,
    conflicts: &[StoredConflict],
) -> Result<()> {
    let mut drafts: std::collections::BTreeMap<_, _> = conflicts
        .iter()
        .filter(|item| item.server.is_absent())
        .map(|item| (item.key.as_str(), &item.local))
        .collect();
    if drafts.is_empty() {
        return Ok(());
    }
    // Compare the complete draft, including members outside the display
    // preview. Equivalent Smart rules may use different on-disk encodings.
    for current in delta::current(catalogue)? {
        let key = current.key();
        if drafts.get(key.as_str()).is_some_and(|draft| {
            draft.revision() == current.revision() && draft.same_value(&current)
        }) {
            drafts.remove(key.as_str());
        }
    }
    if let Some((key, _)) = drafts.first_key_value() {
        return Err(SyncError::Integrity(format!(
            "catalogue does not contain the saved draft for {key}. Restore the recovery backup before continuing"
        )));
    }
    Ok(())
}

pub(crate) fn verify_absent_backup(
    ctx: &Context,
    conflicts: &[StoredConflict],
) -> Result<Option<PathBuf>> {
    if !conflicts.iter().any(|item| item.server.is_absent()) {
        return Ok(None);
    }
    let (backup, catalogue) = open_recovery_backup(ctx)?.ok_or_else(|| {
        SyncError::Integrity(
            "recovering an absent server record requires the original catalogue backup".into(),
        )
    })?;
    verify_absent_drafts(&catalogue, conflicts)?;
    Ok(Some(backup))
}

pub(crate) fn recovery_phase(ctx: &Context) -> Result<Option<String>> {
    if !companion_exists(ctx)? {
        return Ok(None);
    }
    let conn = open_read(ctx)?;
    recovery_phase_from(&conn)
}

fn recovery_phase_from(conn: &Connection) -> Result<Option<String>> {
    if !has_table(conn, "sync_recovery")? {
        return Ok(None);
    }
    let row = conn
        .query_row(
            "SELECT length(CAST(phase AS BLOB)),CASE WHEN length(CAST(phase AS BLOB))<=?1 THEN phase END FROM sync_recovery WHERE singleton=1",
            [MAX_RECOVERY_PHASE_BYTES as i64],
            |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()?;
    match row {
        None => Ok(None),
        Some((Some(length), _)) if length > MAX_RECOVERY_PHASE_BYTES as i64 => Err(
            SyncError::Integrity("sync recovery phase exceeds its size limit".into()),
        ),
        Some((_, Some(phase))) => Ok(Some(phase)),
        Some(_) => Err(SyncError::Integrity(
            "sync recovery phase is missing or invalid".into(),
        )),
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct RecoveryRecord {
    pub staged_name: String,
    pub backup_path: Option<PathBuf>,
    pub local_generation: i64,
    pub server_generation: i64,
    pub expected_digest: String,
}

pub(crate) fn staged_snapshot(ctx: &Context) -> Result<Option<RecoveryRecord>> {
    if !companion_exists(ctx)? {
        return Ok(None);
    }
    let conn = open_read(ctx)?;
    if !has_table(&conn, "sync_recovery")? {
        return Ok(None);
    }
    let phase = conn
        .query_row(
            "SELECT length(CAST(phase AS BLOB)),CASE WHEN length(CAST(phase AS BLOB))<=?1 THEN phase END FROM sync_recovery WHERE singleton=1",
            [MAX_RECOVERY_PHASE_BYTES as i64],
            |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()?;
    let Some((phase_len, phase)) = phase else {
        return Ok(None);
    };
    if phase_len.is_some_and(|length| length > MAX_RECOVERY_PHASE_BYTES as i64) {
        return Err(SyncError::Integrity(
            "sync recovery phase exceeds its size limit".into(),
        ));
    }
    let phase = phase
        .ok_or_else(|| SyncError::Integrity("sync recovery phase is missing or invalid".into()))?;
    if phase != "snapshot_ready" {
        return Ok(None);
    }
    let row = conn
        .query_row(
            "SELECT length(CAST(staged_path AS BLOB)),CASE WHEN length(CAST(staged_path AS BLOB))<=?1 THEN staged_path END,length(backup_path),CASE WHEN length(backup_path)<=?2 THEN backup_path END,local_generation,server_generation,length(CAST(expected_digest AS BLOB)),CASE WHEN length(CAST(expected_digest AS BLOB))<=?3 THEN expected_digest END FROM sync_recovery WHERE singleton=1 AND phase='snapshot_ready'",
            params![
                MAX_STAGED_NAME_BYTES as i64,
                MAX_RECOVERY_PATH_BYTES as i64,
                128_i64
            ],
            |r| {
                Ok((
                    r.get::<_, Option<i64>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((name_len, name, backup_len, backup, local, server, digest_len, digest)) = row else {
        return Ok(None);
    };
    if name_len.is_some_and(|length| length > MAX_STAGED_NAME_BYTES as i64) {
        return Err(SyncError::Integrity(
            "staged snapshot name in recovery state exceeds its size limit".into(),
        ));
    }
    if backup_len.is_some_and(|length| length > MAX_RECOVERY_PATH_BYTES as i64) {
        return Err(SyncError::Integrity(
            "backup path in recovery state exceeds its size limit".into(),
        ));
    }
    if digest_len.is_some_and(|length| length > 128) {
        return Err(SyncError::Integrity(
            "snapshot digest in recovery state exceeds its size limit".into(),
        ));
    }
    let staged_name =
        name.ok_or_else(|| SyncError::Integrity("missing staged snapshot name".into()))?;
    let expected_digest =
        digest.ok_or_else(|| SyncError::Integrity("missing expected snapshot digest".into()))?;
    if expected_digest.len() != 64 || !expected_digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(SyncError::Integrity(
            "snapshot digest in recovery state is invalid".into(),
        ));
    }
    Ok(Some(RecoveryRecord {
        staged_name,
        backup_path: backup
            .map(|bytes| decode_backup_path(ctx, &bytes))
            .transpose()?,
        local_generation: local.ok_or_else(|| {
            SyncError::Integrity("missing local generation in recovery state".into())
        })?,
        server_generation: server.ok_or_else(|| {
            SyncError::Integrity("missing server generation in recovery state".into())
        })?,
        expected_digest,
    }))
}

pub(crate) fn recovery_backup(ctx: &Context) -> Result<Option<PathBuf>> {
    Ok(open_recovery_backup(ctx)?.map(|(path, _)| path))
}

fn open_recovery_backup(ctx: &Context) -> Result<Option<(PathBuf, icatalog_catalog::Catalog)>> {
    if !companion_exists(ctx)? {
        return Ok(None);
    }
    let conn = open_read(ctx)?;
    if !has_table(&conn, "sync_recovery")? {
        return Ok(None);
    }
    let row = conn
        .query_row(
            "SELECT length(backup_path),CASE WHEN length(backup_path)<=?1 THEN backup_path END FROM sync_recovery WHERE singleton=1",
            [MAX_RECOVERY_PATH_BYTES as i64],
            |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)),
        )
        .optional()?;
    let Some((length, bytes)) = row else {
        return Ok(None);
    };
    if length.is_some_and(|size| size > MAX_RECOVERY_PATH_BYTES as i64) {
        return Err(SyncError::Integrity(
            "backup path in recovery state exceeds its size limit".into(),
        ));
    }
    let Some(backup) = bytes.map(|b| decode_backup_path(ctx, &b)).transpose()? else {
        return Ok(None);
    };
    let metadata = std::fs::symlink_metadata(&backup).map_err(|error| {
        SyncError::Integrity(format!(
            "sync recovery backup is unavailable at {}: {error}; restore the backup or retry sync",
            backup.display()
        ))
    })?;
    if !metadata.file_type().is_file() {
        return Err(SyncError::Integrity(
            "sync recovery backup is not a regular file; restore the backup or retry sync".into(),
        ));
    }
    let backup_catalogue = icatalog_catalog::Catalog::open_read_only(&backup).map_err(|error| {
        SyncError::Integrity(format!(
            "sync recovery backup is unreadable at {}: {error}; restore the backup or retry sync",
            backup.display()
        ))
    })?;
    let integrity: String = backup_catalogue
        .connection()
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(|error| {
            SyncError::Integrity(format!(
                "sync recovery backup failed its integrity check at {}: {error}; preserve it and restore a valid backup",
                backup.display()
            ))
        })?;
    if integrity != "ok" {
        return Err(SyncError::Integrity(format!(
            "sync recovery backup is corrupt at {}: {integrity}; preserve it and restore a valid backup",
            backup.display()
        )));
    }
    let expected_id = ctx
        .catalog()
        .catalogue()?
        .ok_or_else(|| SyncError::Integrity("active catalogue is not initialised".into()))?
        .id;
    let actual_id = backup_catalogue
        .catalogue()?
        .ok_or_else(|| SyncError::Integrity("sync recovery backup is not initialised".into()))?
        .id;
    if actual_id != expected_id {
        return Err(SyncError::Integrity(
            "sync recovery backup belongs to a different catalogue; preserve it and restore the correct backup".into(),
        ));
    }
    Ok(Some((backup, backup_catalogue)))
}

fn decode_backup_path(ctx: &Context, bytes: &[u8]) -> Result<PathBuf> {
    let backup = decode_path(bytes)?;
    if backup.is_absolute() {
        return Ok(backup);
    }
    // Backups are always created beside the catalogue, including in older
    // journals that stored the path relative to the original process.
    let name = backup.file_name().ok_or_else(|| {
        SyncError::Integrity("relative sync recovery backup path has no filename".into())
    })?;
    Ok(crate::util::parent_dir(ctx.path()).join(name))
}

fn encode_path(path: &Path) -> Result<Vec<u8>> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if path.as_os_str().as_bytes().len() >= MAX_RECOVERY_PATH_BYTES {
            return Err(SyncError::Protocol(
                "sync recovery path exceeds its size limit".into(),
            ));
        }
        let mut bytes = vec![b'u'];
        bytes.extend_from_slice(path.as_os_str().as_bytes());
        Ok(bytes)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        if path.as_os_str().encode_wide().count() > (MAX_RECOVERY_PATH_BYTES - 1) / 2 {
            return Err(SyncError::Protocol(
                "sync recovery path exceeds its size limit".into(),
            ));
        }
        let mut bytes = vec![b'w'];
        for word in path.as_os_str().encode_wide() {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        Ok(bytes)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(SyncError::Protocol(
            "unsupported platform path encoding".into(),
        ))
    }
}

fn decode_path(bytes: &[u8]) -> Result<PathBuf> {
    if bytes.len() > MAX_RECOVERY_PATH_BYTES {
        return Err(SyncError::Integrity(
            "sync recovery path exceeds its size limit".into(),
        ));
    }
    let Some((kind, body)) = bytes.split_first() else {
        return Err(SyncError::Integrity(
            "invalid recovery path encoding".into(),
        ));
    };
    match *kind {
        #[cfg(unix)]
        b'u' => {
            use std::os::unix::ffi::OsStringExt;
            Ok(PathBuf::from(std::ffi::OsString::from_vec(body.to_vec())))
        }
        #[cfg(windows)]
        b'w' => {
            use std::os::windows::ffi::OsStringExt;
            let (pairs, remainder) = body.as_chunks::<2>();
            if !remainder.is_empty() {
                return Err(SyncError::Integrity(
                    "invalid recovery path encoding".into(),
                ));
            }
            let words = pairs
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect::<Vec<_>>();
            Ok(PathBuf::from(std::ffi::OsString::from_wide(&words)))
        }
        _ => Err(SyncError::Integrity(
            "recovery path belongs to another platform".into(),
        )),
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn resolution_context(root: &Path) -> Context {
        let ctx = Context::open(root.join("replica.icatalog")).unwrap();
        ctx.catalog().insert_catalogue("resolution", "t").unwrap();
        ctx
    }

    #[test]
    fn stale_snapshot_completion_cannot_clear_a_new_upload_or_its_latch() {
        let root = tempfile::tempdir().unwrap();
        let ctx = resolution_context(root.path());
        let digest = "0".repeat(64);
        let stage = |name| {
            replace_conflicts(
                &ctx,
                SnapshotRecovery {
                    catalogue_id: "resolution",
                    conflicts: &[],
                    staged_name: Some(name),
                    backup_path: None,
                    local_generation: 2,
                    server_generation: 3,
                    baseline_digest: &digest,
                    expected_digest: &digest,
                },
            )
            .unwrap();
        };
        stage("old");
        finish_snapshot(&ctx, "old", &digest, true).unwrap();
        let baseline = (3, vec![1, 2, 3]);
        let keys = vec!["asset:one".to_owned()];
        remember_upload(&ctx, &baseline, &keys).unwrap();
        ctx.set_sync_required(true).unwrap();
        assert!(finish_snapshot(&ctx, "old", &digest, true).is_err());
        assert!(upload_keys(&ctx, Some(&(3, vec![3, 2, 1]))).is_err());
        stage("new");
        assert!(finish_snapshot(&ctx, "old", &digest, true).is_err());
        assert!(finish_snapshot(&ctx, "new", &"1".repeat(64), false).is_err());
        finish_snapshot(&ctx, "new", &digest, false).unwrap();
        assert!(ctx.sync_required().unwrap());
        assert_eq!(upload_keys(&ctx, Some(&baseline)).unwrap(), keys);
        stage("retry");
        finish_snapshot(&ctx, "retry", &digest, true).unwrap();
        assert!(upload_keys(&ctx, Some(&baseline)).unwrap().is_empty());
        assert!(!ctx.sync_required().unwrap());
    }

    fn draft(rating: i64) -> delta::Change {
        delta::Change {
            base_revision: Some(1),
            value: delta::Value::Annotation(icatalog_catalog::AnnotationState {
                uid: "one".into(),
                revision: 2,
                rating,
                label: 0,
                keywords: Vec::new(),
            }),
        }
    }

    fn publish_conflict(ctx: &Context, local_rating: i64) -> String {
        replace_conflicts(
            ctx,
            SnapshotRecovery {
                catalogue_id: "resolution",
                conflicts: &[StoredConflict {
                    key: "asset:one".into(),
                    local: draft(local_rating),
                    server: RecoveryValue::Change(draft(5)),
                    choices: Vec::new(),
                }],
                staged_name: Some("test-stage"),
                backup_path: None,
                local_generation: 2,
                server_generation: 3,
                baseline_digest: &"0".repeat(64),
                expected_digest: &"0".repeat(64),
            },
        )
        .unwrap();
        finish_snapshot(ctx, "test-stage", &"0".repeat(64), true).unwrap();
        session_id(ctx).unwrap().unwrap()
    }

    #[test]
    fn choice_write_rechecks_session_after_replacement_of_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = resolution_context(dir.path());
        let reviewed_session = publish_conflict(&ctx, 2);
        validate_session(&ctx, &reviewed_session).unwrap();
        let other = Context::open_existing(ctx.path()).unwrap();
        let replacement = publish_conflict(&other, 1);
        assert_ne!(reviewed_session, replacement);

        let error = choose(&ctx, &reviewed_session, "asset:one", "rating", "local").unwrap_err();
        assert!(error.to_string().contains("session changed"));
        let stored = conflicts(&ctx).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].local, draft(1));
        assert!(stored[0].choices.is_empty());

        choose(&ctx, &replacement, "asset:one", "rating", "server").unwrap();
        assert_eq!(
            conflicts(&ctx).unwrap()[0].choices,
            [("rating".into(), "server".into())]
        );
    }

    #[test]
    fn preparation_rechecks_choices_and_prepared_phase_blocks_writes() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = resolution_context(dir.path());
        let session = publish_conflict(&ctx, 2);
        let reviewed_session = choose(&ctx, &session, "asset:one", "rating", "local").unwrap();
        assert_ne!(reviewed_session, session);
        assert_eq!(
            choose(&ctx, &reviewed_session, "asset:one", "rating", "local").unwrap(),
            reviewed_session
        );
        let reviewed = conflicts(&ctx).unwrap();
        let other = Context::open_existing(ctx.path()).unwrap();
        let session = choose(&other, &reviewed_session, "asset:one", "rating", "server").unwrap();
        assert_ne!(session, reviewed_session);
        let error = prepare_resolution(
            &ctx,
            &session,
            Some("conflicts"),
            &reviewed,
            &[("asset:one".into(), RecoveryValue::Change(draft(2)))],
        )
        .unwrap_err();
        assert!(error
            .to_string()
            .contains("choices or recovery phase changed"));
        assert_eq!(recovery_phase(&ctx).unwrap().as_deref(), Some("conflicts"));
        assert!(resolution_records(&ctx).unwrap().is_empty());

        let current = conflicts(&ctx).unwrap();
        let prepared = [("asset:one".into(), RecoveryValue::Change(draft(5)))];
        prepare_resolution(&ctx, &session, Some("conflicts"), &current, &prepared).unwrap();
        let error = choose(&other, &session, "asset:one", "rating", "local").unwrap_err();
        assert!(error.to_string().contains("retry apply before changing"));
        assert_eq!(conflicts(&ctx).unwrap(), current);
        assert_eq!(resolution_records(&ctx).unwrap(), prepared);
    }

    #[test]
    fn recovery_path_rejects_empty_foreign_and_oversized_encodings() {
        assert!(decode_path(&[]).is_err());
        assert!(decode_path(b"x/path").is_err());
        assert!(decode_path(&vec![b'u'; MAX_RECOVERY_PATH_BYTES + 1]).is_err());
        #[cfg(windows)]
        assert!(decode_path(b"u/path").is_err());
        #[cfg(unix)]
        assert!(decode_path(b"w\0\0").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn recovery_path_preserves_windows_wide_units_and_rejects_truncated_units() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};

        // Preserve unpaired surrogates as well as ordinary Unicode paths.
        let units = [0x0043, 0x003a, 0x005c, 0x00e9, 0xd800, 0xdc00, 0xdfff];
        let path = PathBuf::from(std::ffi::OsString::from_wide(&units));
        let encoded = encode_path(&path).unwrap();
        assert_eq!(
            encoded,
            [b'w', 0x43, 0, 0x3a, 0, 0x5c, 0, 0xe9, 0, 0, 0xd8, 0, 0xdc, 0xff, 0xdf]
        );
        let decoded = decode_path(&encoded).unwrap();
        assert_eq!(decoded.as_os_str().encode_wide().collect::<Vec<_>>(), units);
        assert!(decode_path(b"w\x43").is_err());
        assert!(decode_path(b"w\x43\0\x3a").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn recovery_path_preserves_non_utf8_unix_bytes() {
        use std::os::unix::ffi::OsStringExt;

        let path = PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/\xff.icatalog".to_vec()));
        let encoded = encode_path(&path).unwrap();
        assert_eq!(encoded, b"u/tmp/\xff.icatalog");
        assert_eq!(decode_path(&encoded).unwrap(), path);
    }
}
