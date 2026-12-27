//! Push revision-checked user edits, then verify/back up/replace the replica.
use crate::{
    blocks, delta,
    download::{self, IncrementalPull},
    journal::{self, RecoveryValue, StoredConflict},
    protocol::{CatalogueInfo, PATH_CATALOGUE, PATH_INFO},
    transport::Transport,
    util, Result, SyncError,
};
use icatalog_catalog::CatalogError;
use icatalog_engine::Context;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::io::Seek;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    UpToDate,
    Pushed,
    Pulled { backup: Option<PathBuf> },
    Resynced { backup: Option<PathBuf> },
}
#[derive(Debug, Clone)]
pub struct SyncReport {
    pub action: SyncAction,
    pub local_generation: i64,
    pub server_generation: i64,
    pub bytes: u64,
    pub snapshot_bytes: u64,
    pub incremental: bool,
    pub sent_bytes: u64,
    pub conflicts: Vec<String>,
    pub backup: Option<PathBuf>,
    pub initial: bool,
}
fn join(base: &str, path: &str) -> String {
    format!("{}{}", base.trim_end_matches('/'), path)
}
pub fn info(t: &dyn Transport, base: &str) -> Result<CatalogueInfo> {
    discover(t, base).map(|(info, _)| info)
}
fn discover(t: &dyn Transport, base: &str) -> Result<(CatalogueInfo, bool)> {
    let resp = t.get(&join(base, PATH_INFO))?;
    if resp.status != 200 {
        return Err(resp.status_error("GET /info"));
    }
    if resp.body.len() > 8192 {
        return Err(SyncError::Protocol("invalid GET /info response".into()));
    }
    let body = std::str::from_utf8(&resp.body)
        .map_err(|_| SyncError::Protocol("info is not UTF-8".into()))?;
    Ok((
        CatalogueInfo::parse(body)?,
        body.lines().any(|line| line == blocks::CAPABILITY),
    ))
}
/// The SQLite write reservation prevents another local writer from changing
/// the state being uploaded/backed up while network requests are in flight.
pub fn sync_once(ctx: &mut Context, t: &dyn Transport, base: &str) -> Result<SyncReport> {
    sync_once_with_requirement(ctx, t, base, false)
}

pub fn sync_once_with_requirement(
    ctx: &mut Context,
    t: &dyn Transport,
    base: &str,
    require_replica: bool,
) -> Result<SyncReport> {
    recover_staged_snapshot(ctx)?;
    ctx.report_progress(icatalog_engine::SyncProgress {
        phase: icatalog_engine::SyncPhase::Preparing,
        completed: None,
        total: None,
    });
    ctx.verify_open_catalogue_path()?;
    let mode: String = ctx
        .catalog()
        .connection()
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .map_err(CatalogError::from)?;
    if mode != "delete" {
        return Err(SyncError::Protocol(
            "sync requires SQLite DELETE journal mode".into(),
        ));
    }
    ctx.catalog()
        .connection()
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(CatalogError::from)?;
    if require_replica {
        match ctx.catalog().is_replica() {
            Ok(true) => {}
            Ok(false) => {
                ctx.catalog()
                    .connection()
                    .execute_batch("ROLLBACK")
                    .map_err(CatalogError::from)?;
                return Err(SyncError::Protocol(
                    "this sync prompt requires an established replica; the catalogue is untracked"
                        .into(),
                ));
            }
            Err(error) => {
                let _ = ctx.catalog().connection().execute_batch("ROLLBACK");
                return Err(error.into());
            }
        }
    }
    // On Unix, closing any descriptor for this file can release the
    // process's SQLite locks. Retain the backup handle through rollback or swap.
    let mut backup_source = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        sync_locked(ctx, t, base, &mut backup_source)
    }))
    .unwrap_or_else(|_| {
        Err(SyncError::Protocol(
            "sync operation was interrupted; reopen the catalogue and inspect sync recovery state"
                .into(),
        ))
    });
    if !ctx.catalog().connection().is_autocommit() {
        ctx.catalog()
            .connection()
            .execute_batch("ROLLBACK")
            .map_err(CatalogError::from)?;
    }
    result
}

/// Finish or safely stop an interrupted snapshot swap before any command can
/// treat the local generation as the server baseline.
pub(crate) fn recover_staged_snapshot(ctx: &mut Context) -> Result<bool> {
    let Some(record) = crate::journal::staged_snapshot(ctx)? else {
        if ctx.migrations_deferred() {
            ctx.resume_after_sync_recovery()?;
        }
        return Ok(false);
    };
    let expected_id = ctx
        .catalog()
        .catalogue()?
        .ok_or_else(|| SyncError::Protocol("local catalogue is not initialised".into()))?
        .id;
    // Keep the verified descriptor until after rollback or swap. Closing it
    // early on Unix could release the writer's process-wide SQLite locks.
    let mut source = None;
    let result = (|| -> Result<()> {
        // Reserve the current path, which may differ from an older Context handle
        // after an interrupted replacement. Keep this reservation through every
        // validation and transfer it to Context immediately before replacement.
        let identity = ctx.catalogue_file_identity()?;
        let recovery_guard = reserve_recovery_writer(ctx.path())?;
        if ctx.catalogue_file_identity()? != identity {
            return Err(SyncError::Integrity(
                "catalogue at the recovery path changed while acquiring its writer reservation"
                    .into(),
            ));
        }
        if journal::staged_snapshot(ctx)?.as_ref() != Some(&record) {
            return Err(SyncError::Integrity(
                "snapshot recovery changed while reserving the catalogue".into(),
            ));
        }
        ctx.require_no_pending_media_operation()?;
        let journal_mode: String = recovery_guard
            .connection()
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .map_err(CatalogError::from)?;
        if journal_mode != "delete" {
            return Err(SyncError::Protocol(
                "sync recovery requires SQLite DELETE journal mode; catalogue was left untouched"
                    .into(),
            ));
        }
        let name = &record.staged_name;
        if !name.starts_with(".download.icatalog-sync-")
            || name.contains('/')
            || name.contains('\\')
        {
            return Err(SyncError::Integrity(
                "invalid staged snapshot name in sync recovery state".into(),
            ));
        }
        let parent = util::parent_dir(ctx.path());
        let staged = parent.join(name);
        let (current_id, current_generation): (String, i64) = recovery_guard
            .connection()
            .query_row("SELECT id,generation FROM catalogue LIMIT 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(CatalogError::from)?;
        if current_id != expected_id {
            return Err(SyncError::Integrity(
                "catalogue at the recovery path belongs to a different catalogue; no snapshot was installed".into(),
            ));
        }
        if staged.exists() {
            if current_generation != record.local_generation {
                return Err(SyncError::Integrity("catalogue changed while a sync replacement was interrupted; local work is preserved and the staged snapshot was not installed".into()));
            }
            let metadata = std::fs::symlink_metadata(&staged)?;
            if !metadata.file_type().is_file() {
                return Err(SyncError::Integrity(
                    "staged snapshot is not a regular file".into(),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if metadata.nlink() > 1 {
                    return Err(SyncError::Integrity(
                        "staged snapshot has multiple hard links".into(),
                    ));
                }
            }
            if util::sha256_file(&staged)? != record.expected_digest {
                return Err(SyncError::Integrity(
                    "staged snapshot digest does not match the durable recovery record".into(),
                ));
            }
            let backup = record.backup_path.as_ref().ok_or_else(|| {
                SyncError::Integrity("sync recovery backup path is missing".into())
            })?;
            if !std::fs::symlink_metadata(backup)?.file_type().is_file() {
                return Err(SyncError::Integrity(
                    "sync recovery backup is not a regular file".into(),
                ));
            }
            util::verify_catalogue(backup, &current_id)?;
            util::verify_catalogue(&staged, &current_id)?;
            journal::verify_absent_backup(ctx, &journal::conflicts(ctx)?)?;
            // Drop the old Context handle without releasing the fresh reservation.
            // The normal replacement path closes this reserved handle immediately
            // before rename, as it does for sync. Keeping a separate SQLite handle
            // across rename prevents replacement on Windows.
            ctx.adopt_catalogue_reservation(recovery_guard, identity)?;
            // Sibling replicas can share both ID and generation but contain
            // different local drafts. Only replace the file we backed up.
            if !util::matches_backup(source.insert(ctx.open_catalogue_backup_source()?), backup)? {
                return Err(SyncError::Integrity("catalogue differs from the recovery backup; local work is preserved and the staged snapshot was not installed".into()));
            }
            #[cfg(windows)]
            drop(source.take());
            ctx.replace_catalogue_file(&staged)?;
            util::sync_parent(ctx.path())?;
        } else {
            // A successful rename consumes the staged path. Distinguish that point
            // from a cleanup after failed rename by checking the target generation.
            let installed_generation = recovery_guard
                .replica_base()?
                .map(|(generation, _)| generation);
            ctx.adopt_catalogue_reservation(recovery_guard, identity)?;
            if installed_generation != Some(record.server_generation)
                || util::sha256_reader(source.insert(ctx.open_catalogue_backup_source()?))?
                    != record.expected_digest
            {
                journal::finish_snapshot(ctx, name, &record.expected_digest, false)?;
                return Err(SyncError::Integrity("sync stopped before replacing the catalogue; your local file and backup are intact; run sync again".into()));
            }
            let backup = record.backup_path.as_ref().ok_or_else(|| {
                SyncError::Integrity("sync recovery backup path is missing".into())
            })?;
            if !std::fs::symlink_metadata(backup)?.file_type().is_file() {
                return Err(SyncError::Integrity(
                    "sync recovery backup is not a regular file".into(),
                ));
            }
            journal::verify_absent_backup(ctx, &journal::conflicts(ctx)?)?;
        }
        Ok(())
    })();
    // Replacement can fail before closing the transferred reservation (for
    // example, its final path check). Always release the actual active handle.
    if !ctx.catalog().connection().is_autocommit() {
        ctx.catalog()
            .connection()
            .execute_batch("ROLLBACK")
            .map_err(CatalogError::from)?;
    }
    drop(source);
    result?;
    journal::finish_snapshot(ctx, &record.staged_name, &record.expected_digest, true)?;
    // The durable digest no longer guards an interrupted replacement. Only now
    // may opening the installed catalogue migrate its schema and advance its
    // generation; a crash before this point must retain the recorded bytes.
    ctx.resume_after_sync_recovery()?;
    Ok(true)
}

fn reserve_recovery_writer(path: &std::path::Path) -> Result<icatalog_catalog::Catalog> {
    let connection = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(CatalogError::from)?;
    connection
        .busy_timeout(std::time::Duration::from_secs(5))
        .map_err(CatalogError::from)?;
    // SQLite ignores foreign_keys changes inside a transaction; configure it
    // before reserving the writer because this connection may become Context's.
    connection
        .execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(CatalogError::from)?;
    connection
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(CatalogError::from)?;
    Ok(icatalog_catalog::Catalog::from_existing_connection(
        connection,
    )?)
}

pub(crate) struct Pending {
    pub generation: i64,
    changes: Vec<delta::Change>,
    // Previously uploaded keys now absent from the ordinary diff. Compare
    // against the download, never post a guessed revision for an undo.
    reverted: Vec<delta::Change>,
}

impl Pending {
    pub fn iter(&self) -> impl Iterator<Item = &delta::Change> {
        self.changes.iter().chain(&self.reverted)
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.reverted.is_empty()
    }
}

pub(crate) fn pending(
    ctx: &Context,
    id: &str,
    baseline: Option<&(i64, Vec<u8>)>,
) -> Result<Pending> {
    let (generation, changes) = delta::pending(id, baseline, ctx.catalog())?;
    let mut keys: BTreeSet<_> = journal::upload_keys(ctx, baseline)?.into_iter().collect();
    let mut reverted = Vec::new();
    for change in &changes {
        keys.remove(&change.key());
    }
    if !keys.is_empty() {
        for value in delta::current(ctx.catalog())? {
            if keys.remove(&value.key()) {
                reverted.push(value);
            }
        }
        // Created after the baseline and deleted after the POST. The local
        // tombstone proves deletion, but cannot authorize a server delete.
        for key in keys {
            let Some(uid) = key.strip_prefix("collection:") else {
                return Err(SyncError::Integrity(
                    "pending upload has no local asset".into(),
                ));
            };
            let revision = ctx
                .catalog()
                .collection_tombstone_revision(uid)?
                .ok_or_else(|| {
                    SyncError::Integrity(
                        "pending upload has no local Collection or tombstone".into(),
                    )
                })?;
            reverted.push(delta::Change {
                base_revision: Some(revision),
                value: delta::Value::CollectionDeletion {
                    uid: uid.to_owned(),
                    revision,
                },
            });
        }
    }
    Ok(Pending {
        generation,
        changes,
        reverted,
    })
}

fn sync_locked(
    ctx: &mut Context,
    t: &dyn Transport,
    base: &str,
    backup_source: &mut Option<std::fs::File>,
) -> Result<SyncReport> {
    ctx.verify_open_catalogue_path()?;
    ctx.require_no_pending_media_operation()?;
    // Recheck after reserving the writer, including for direct sync_once callers.
    let phase = journal::recovery_phase(ctx)?;
    if phase.as_deref() == Some("snapshot_ready") {
        return Err(SyncError::Protocol(
            "a snapshot is pending; resume sync recovery first".into(),
        ));
    }
    let recovery = journal::conflicts(ctx)?;
    if !recovery.is_empty() {
        match phase.as_deref() {
            Some("applied") => {
                journal::verify_resolution_base(ctx, &recovery)?;
                journal::verify_absent_backup(ctx, &recovery)?;
            }
            Some("retry") => journal::verify_absent_drafts(ctx.catalog(), &recovery)?,
            _ => return Err(SyncError::Protocol(
                "unresolved sync conflicts are stored; review them with sync-resolve and apply your choices".into(),
            )),
        }
    }
    let row = ctx
        .catalog()
        .catalogue()?
        .ok_or_else(|| SyncError::Protocol("local catalogue is not initialised".into()))?;
    ctx.report_progress(icatalog_engine::SyncProgress {
        phase: icatalog_engine::SyncPhase::Checking,
        completed: None,
        total: None,
    });
    let (remote, incremental_supported) = discover(t, base)?;
    ctx.verify_open_catalogue_path()?;
    if remote.id != row.id {
        return Err(SyncError::Protocol(
            "server catalogue id does not match the local catalogue".into(),
        ));
    }
    let baseline = ctx.catalog().replica_base()?;
    let pending = pending(ctx, &row.id, baseline.as_ref())?;
    let base_generation = pending.generation;
    if baseline.is_some() && remote.generation < base_generation {
        return Err(SyncError::Protocol(
            "server generation moved backwards; refusing to replace the local catalogue".into(),
        ));
    }
    if baseline.is_some() && remote.generation == base_generation && pending.is_empty() {
        crate::journal::clear_conflicts(ctx)?;
        ctx.set_sync_required(false)?;
        return Ok(SyncReport {
            action: SyncAction::UpToDate,
            local_generation: base_generation,
            server_generation: remote.generation,
            bytes: 0,
            snapshot_bytes: 0,
            incremental: false,
            sent_bytes: 0,
            conflicts: Vec::new(),
            backup: None,
            initial: false,
        });
    }
    let mut sent_bytes = 0;
    let mut conflicts = Vec::new();
    let mut minimum_generation = remote.generation;
    if !pending.changes.is_empty() {
        ctx.report_progress(icatalog_engine::SyncProgress {
            phase: icatalog_engine::SyncPhase::Uploading,
            completed: None,
            total: None,
        });
        ctx.verify_open_catalogue_path()?;
        let body = delta::encode(&row.id, &pending.changes)?;
        let base_state = baseline.as_ref().ok_or_else(|| {
            SyncError::Integrity("cannot upload without a replica baseline".into())
        })?;
        // Record the union before POST, even on a second failed attempt.
        // A lost response or a failed pull can follow a successful commit.
        let keys: Vec<_> = pending.iter().map(delta::Change::key).collect();
        journal::remember_upload(ctx, base_state, &keys)?;
        let resp = t.post(&join(base, "/annotations"), &body)?;
        if resp.status != 200 {
            return Err(resp.status_error("POST /annotations"));
        }
        let (generation, returned) = delta::decode_reply(&resp.body)?;
        if generation < remote.generation {
            return Err(SyncError::Protocol(
                "edit response generation moved backwards".into(),
            ));
        }
        let sent: BTreeSet<_> = pending.changes.iter().map(|c| c.key()).collect();
        let mut seen = BTreeSet::new();
        if returned
            .iter()
            .any(|k| !sent.contains(k) || !seen.insert(k.clone()))
        {
            return Err(SyncError::Protocol(
                "invalid conflict list in edit response".into(),
            ));
        }
        sent_bytes = body.len() as u64;
        conflicts = returned;
        minimum_generation = generation;
    }
    ctx.report_progress(icatalog_engine::SyncProgress {
        phase: icatalog_engine::SyncPhase::Downloading,
        completed: None,
        total: None,
    });
    let pull = if incremental_supported && baseline.is_some() {
        let source = backup_source.insert(ctx.open_catalogue_backup_source()?);
        download::try_incremental(ctx, t, base, &row.id, minimum_generation, source)?
    } else {
        IncrementalPull::Fallback { bytes: 0 }
    };
    let download = match pull {
        IncrementalPull::Ready(download) => download,
        IncrementalPull::Fallback { bytes } => {
            let mut download = download::prepare_with_progress(
                t,
                &join(base, PATH_CATALOGUE),
                ctx.path(),
                &row.id,
                minimum_generation,
                &mut |done, total| {
                    download::report_transfer(ctx, bytes + done, total.map(|total| bytes + total))
                },
            )?;
            download.bytes += bytes;
            download
        }
    };
    ctx.report_progress(icatalog_engine::SyncProgress {
        phase: icatalog_engine::SyncPhase::Validating,
        completed: Some(download.bytes),
        total: Some(download.bytes),
    });
    let expected_digest = util::sha256_file(download.temp.path())?;
    let server_current: BTreeMap<_, _> = {
        let downloaded = icatalog_catalog::Catalog::open_read_only(download.temp.path())?;
        delta::current(&downloaded)?
            .into_iter()
            .map(|v| (v.key(), v))
            .collect()
    };
    // Windows cannot rename the staged source while its SQLite handle is open.
    // Only owned values escape the scope above; keep the local writer reservation
    // unchanged until Context closes it immediately before atomic replacement.
    let mut local_changes: BTreeMap<_, _> =
        pending.changes.into_iter().map(|v| (v.key(), v)).collect();
    for local in pending.reverted {
        let key = local.key();
        let agreed = match server_current.get(&key) {
            Some(server) => local.same_value(server),
            None => matches!(local.value, delta::Value::CollectionDeletion { .. }),
        };
        if !agreed {
            conflicts.push(key.clone());
            local_changes.insert(key, local);
        }
    }
    // An upload may succeed just before the server deletes the asset or
    // Collection. Review the missing UID even without a reported conflict.
    let reported: BTreeSet<_> = conflicts.iter().cloned().collect();
    conflicts.extend(
        local_changes
            .iter()
            .filter(|(key, local)| {
                !matches!(local.value, delta::Value::CollectionDeletion { .. })
                    && !server_current.contains_key(*key)
                    && !reported.contains(*key)
            })
            .map(|(key, _)| key.clone()),
    );
    let mut durable_conflicts = Vec::new();
    for key in conflicts {
        let local = local_changes.remove(&key).ok_or_else(|| {
            SyncError::Integrity("sync conflict is missing its local draft".into())
        })?;
        let server = match (server_current.get(&key), &local.value) {
            (Some(server), _) => RecoveryValue::Change(server.clone()),
            // A verified snapshot has one annotation state per asset, even
            // without annotations. Missing revision rows fail snapshot reading.
            (None, delta::Value::Annotation(annotation)) => {
                let asset = ctx
                    .catalog()
                    .asset_by_uid(&annotation.uid)?
                    .ok_or_else(|| {
                        SyncError::Integrity(
                            "local asset for the annotation draft is missing".into(),
                        )
                    })?;
                RecoveryValue::deleted_asset(&asset.name)
            }
            (None, delta::Value::Collection(_)) => RecoveryValue::AbsentCollection,
            // A deletion rejected against a different revision can still
            // agree with the verified snapshot. Both sides lack this UID.
            (None, delta::Value::CollectionDeletion { .. }) => continue,
        };
        durable_conflicts.push(StoredConflict {
            key,
            local,
            server,
            choices: Vec::new(),
        });
    }
    let baseline_digest = if durable_conflicts.is_empty() {
        String::new()
    } else {
        use sha2::{Digest, Sha256};
        let staged = icatalog_catalog::Catalog::open_read_only(download.temp.path())?;
        let (_, data) = staged
            .replica_base()?
            .ok_or_else(|| SyncError::Integrity("staged replica is missing its baseline".into()))?;
        format!("{:x}", Sha256::digest(data))
    };
    // No writes were made to the locked local catalogue. Its committed main
    // file is a consistent backup in DELETE journal mode.
    ctx.report_progress(icatalog_engine::SyncProgress {
        phase: icatalog_engine::SyncPhase::BackingUp,
        completed: None,
        total: None,
    });
    ctx.verify_open_catalogue_path()?;
    if backup_source.is_none() {
        *backup_source = Some(ctx.open_catalogue_backup_source()?);
    }
    let source = backup_source
        .as_mut()
        .ok_or_else(|| SyncError::Integrity("catalogue backup handle is unavailable".into()))?;
    source.rewind()?;
    let backup = Some(util::backup_local_from(ctx.path(), source)?);
    #[cfg(windows)]
    drop(backup_source.take());
    let staged_name = download
        .temp
        .path()
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| SyncError::Protocol("cannot safely journal staged download path".into()))?;
    ctx.report_progress(icatalog_engine::SyncProgress {
        phase: icatalog_engine::SyncPhase::Replacing,
        completed: None,
        total: None,
    });
    ctx.verify_open_catalogue_path()?;
    // Latch the replica before making the recovery record visible. A crash in
    // either write leaves the desktop read-only until an explicit safe retry.
    ctx.set_sync_required(true)?;
    crate::journal::replace_conflicts(
        ctx,
        crate::journal::SnapshotRecovery {
            catalogue_id: &row.id,
            conflicts: &durable_conflicts,
            staged_name: Some(staged_name),
            backup_path: backup.as_deref(),
            local_generation: row.generation,
            server_generation: download.generation,
            baseline_digest: &baseline_digest,
            expected_digest: &expected_digest,
        },
    )?;
    journal::verify_absent_backup(ctx, &durable_conflicts)?;
    ctx.replace_catalogue_file(download.temp.path())?;
    util::sync_parent(ctx.path())?;
    let action = if !durable_conflicts.is_empty() {
        SyncAction::Resynced {
            backup: backup.clone(),
        }
    } else if sent_bytes > 0 && reported.is_empty() {
        SyncAction::Pushed
    } else {
        SyncAction::Pulled {
            backup: backup.clone(),
        }
    };
    journal::finish_snapshot(ctx, staged_name, &expected_digest, true)?;
    ctx.resume_after_sync_recovery()?;
    ctx.report_progress(icatalog_engine::SyncProgress {
        phase: icatalog_engine::SyncPhase::Complete,
        completed: Some(download.bytes),
        total: Some(download.bytes),
    });
    Ok(SyncReport {
        action,
        local_generation: base_generation,
        server_generation: download.generation,
        bytes: download.bytes,
        snapshot_bytes: download.snapshot_bytes,
        incremental: download.incremental,
        sent_bytes,
        conflicts: durable_conflicts.into_iter().map(|item| item.key).collect(),
        backup,
        initial: baseline.is_none(),
    })
}

/// On-demand, pull-only preview cache. Already verified local bytes need no HTTP request.
pub fn fetch_preview(ctx: &Context, t: &dyn Transport, base: &str, hash: &str) -> Result<bool> {
    ctx.ensure_replaceable_path()?;
    if !icatalog_catalog::valid_preview_hash(hash) {
        return Err(SyncError::Protocol("invalid preview hash".into()));
    }
    if icatalog_engine::previews::read_recoverable(ctx.catalog(), ctx.path(), hash)?.is_some() {
        return Ok(false);
    }
    if !ctx.catalog().is_replica()? || !ctx.catalog().preview_is_referenced(hash)? {
        return Err(SyncError::Protocol(
            "sync the catalogue before fetching a referenced preview".into(),
        ));
    }
    let response = t.get(&join(base, &format!("/preview/{hash}")))?;
    if response.status != 200 {
        return Err(SyncError::Http(format!(
            "preview GET returned {}",
            response.status
        )));
    }
    icatalog_engine::previews::cache(ctx.catalog(), ctx.path(), hash, &response.body)?;
    Ok(true)
}

#[cfg(test)]
mod replacement_tests {
    use super::reserve_recovery_writer;
    use std::time::Duration;

    #[cfg(unix)]
    #[test]
    fn ordinary_sync_preserves_a_catalogue_that_replaces_its_path() {
        use super::{sync_once, Result, Transport};
        use crate::transport::HttpResponse;
        use icatalog_catalog::Catalog;
        use icatalog_engine::{Context, SyncPhase};
        use std::path::Path;
        use std::sync::Arc;

        struct Snapshot(Vec<u8>);
        impl Transport for Snapshot {
            fn get(&self, url: &str) -> Result<HttpResponse> {
                let body = if url.ends_with("/info") {
                    b"protocol=2\nid=original\ngeneration=2\n".to_vec()
                } else {
                    assert!(url.ends_with("/catalogue"));
                    self.0.clone()
                };
                Ok(HttpResponse {
                    status: 200,
                    headers: [
                        ("x-catalogue-id".into(), "original".into()),
                        ("x-generation".into(), "2".into()),
                    ]
                    .into(),
                    body,
                })
            }

            fn post(&self, _: &str, _: &[u8]) -> Result<HttpResponse> {
                panic!("first sync with no baseline must not upload");
            }
        }

        fn catalogue(path: &Path, id: &str, name: &str, generation: i64) {
            let catalogue = Catalog::open(path).unwrap();
            catalogue.insert_catalogue(id, "created").unwrap();
            catalogue.insert_collection(name).unwrap();
            catalogue.set_generation(generation).unwrap();
        }

        for phase in [
            SyncPhase::Preparing,
            SyncPhase::Downloading,
            SyncPhase::Replacing,
        ] {
            for replacement_id in ["original", "different"] {
                let directory = tempfile::tempdir().unwrap();
                let path = directory.path().join("local.icatalog");
                let saved = directory.path().join("local-original.icatalog");
                let replacement = directory.path().join("replacement.icatalog");
                let server = directory.path().join("server.icatalog");
                catalogue(&path, "original", "my local draft", 1);
                catalogue(&replacement, replacement_id, "unrelated edits", 1);
                catalogue(&server, "original", "server collection", 2);
                let original_bytes = std::fs::read(&path).unwrap();
                let replacement_bytes = std::fs::read(&replacement).unwrap();
                let transport = Snapshot(std::fs::read(&server).unwrap());
                let mut ctx = Context::open_existing(&path).unwrap();
                ctx.set_progress_sink(Some(Arc::new({
                    let path = path.clone();
                    let saved = saved.clone();
                    move |progress| {
                        if progress.phase == phase
                            && (phase != SyncPhase::Downloading || progress.completed.is_some())
                        {
                            std::fs::rename(&path, &saved).unwrap();
                            std::fs::rename(&replacement, &path).unwrap();
                        }
                    }
                })));

                let error = sync_once(&mut ctx, &transport, "http://example").unwrap_err();
                assert!(
                    error.to_string().contains("local catalogue file changed"),
                    "{error}"
                );
                assert!(ctx.catalog().connection().is_autocommit());
                assert_eq!(std::fs::read(&path).unwrap(), replacement_bytes);
                assert_eq!(std::fs::read(&saved).unwrap(), original_bytes);
                assert!(!ctx.sync_state_path().unwrap().exists());
                let backup_files: Vec<_> = std::fs::read_dir(directory.path())
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .filter(|name| {
                        name.file_name()
                            .unwrap()
                            .to_string_lossy()
                            .contains(".rejected-")
                    })
                    .collect();
                if phase == SyncPhase::Replacing {
                    let [backup] = backup_files.as_slice() else {
                        panic!("one backup was saved before replacement")
                    };
                    assert_eq!(std::fs::read(backup).unwrap(), original_bytes);
                } else {
                    assert!(backup_files.is_empty());
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn recovery_rejects_changed_current_path_despite_an_old_context_handle() {
        for (replacement_id, generation, message) in [
            ("original", 2, "catalogue changed"),
            ("original", 0, "differs from the recovery backup"),
            ("different", 0, "different catalogue"),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("local.icatalog");
            let mut ctx = icatalog_engine::Context::open(&path).unwrap();
            ctx.catalog()
                .insert_catalogue("original", "2026-01-01T00:00:00Z")
                .unwrap();
            let stage_name = ".download.icatalog-sync-stale-context";
            let staged = directory.path().join(stage_name);
            std::fs::copy(&path, &staged).unwrap();
            let backup = super::util::backup_local(&path).unwrap().unwrap();
            crate::journal::replace_conflicts(
                &ctx,
                crate::journal::SnapshotRecovery {
                    catalogue_id: "original",
                    conflicts: &[],
                    staged_name: Some(stage_name),
                    backup_path: Some(&backup),
                    local_generation: 0,
                    server_generation: 1,
                    baseline_digest: "",
                    expected_digest: &super::util::sha256_file(&staged).unwrap(),
                },
            )
            .unwrap();
            let replacement = directory.path().join("replacement.icatalog");
            let catalog = icatalog_catalog::Catalog::open(&replacement).unwrap();
            catalog
                .insert_catalogue(replacement_id, "2026-01-01T00:00:00Z")
                .unwrap();
            catalog
                .connection()
                .execute("INSERT INTO collection(name) VALUES('Sibling draft')", [])
                .unwrap();
            catalog.set_generation(generation).unwrap();
            drop(catalog);
            std::fs::rename(&replacement, &path).unwrap();
            let before = std::fs::read(&path).unwrap();

            let error = super::recover_staged_snapshot(&mut ctx).unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert!(staged.exists());
            assert!(backup.exists());
            let connection = rusqlite::Connection::open(&path).unwrap();
            connection.busy_timeout(Duration::ZERO).unwrap();
            connection
                .execute_batch("BEGIN IMMEDIATE; ROLLBACK;")
                .unwrap();
        }
    }

    #[test]
    fn recovery_writer_reservation_survives_transfer_and_allows_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("reservation.sqlite");
        let catalog = icatalog_catalog::Catalog::open(&path).unwrap();
        catalog
            .insert_catalogue("reservation", "2026-01-01T00:00:00Z")
            .unwrap();
        drop(catalog);
        let mut ctx = icatalog_engine::Context::open_existing(&path).unwrap();

        let identity = ctx.catalogue_file_identity().unwrap();
        let reservation = reserve_recovery_writer(&path).unwrap();
        ctx.adopt_catalogue_reservation(reservation, identity)
            .unwrap();
        assert!(ctx
            .catalog()
            .connection()
            .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, bool>(0))
            .unwrap());
        let competing_path = path.clone();
        let competing = std::thread::spawn(move || {
            let connection = rusqlite::Connection::open(competing_path).unwrap();
            connection.busy_timeout(Duration::from_millis(25)).unwrap();
            connection.execute_batch("BEGIN IMMEDIATE")
        });
        let error = competing.join().unwrap().unwrap_err();
        assert!(matches!(error, rusqlite::Error::SqliteFailure(ref code, _)
            if code.code == rusqlite::ErrorCode::DatabaseBusy
                || code.code == rusqlite::ErrorCode::DatabaseLocked));
        let staged = directory.path().join("staged.sqlite");
        let catalog = icatalog_catalog::Catalog::open(&staged).unwrap();
        catalog
            .insert_catalogue("reservation", "2026-01-01T00:00:00Z")
            .unwrap();
        drop(catalog);
        ctx.replace_catalogue_file(&staged).unwrap();
        assert!(!staged.exists());

        let connection = rusqlite::Connection::open(path).unwrap();
        connection.execute_batch("BEGIN IMMEDIATE").unwrap();
        connection.execute_batch("ROLLBACK").unwrap();
    }
}
