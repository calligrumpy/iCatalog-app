//! Shared verified download and replica-baseline preparation for sync/clone.
use crate::{
    blocks::{self, Manifest},
    delta,
    protocol::{HEADER_GENERATION, HEADER_ID, MAX_SNAPSHOT_BYTES},
    transport::{HttpResponse, Transport},
    util, Result, SyncError,
};
use icatalog_engine::{Context, SyncPhase, SyncProgress};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub(crate) struct PreparedDownload {
    pub temp: util::TempPath,
    pub generation: i64,
    pub bytes: u64,
    pub snapshot_bytes: u64,
    pub incremental: bool,
}

fn header_generation(resp: &HttpResponse) -> Result<i64> {
    resp.header(HEADER_GENERATION)
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|g| *g >= 0)
        .ok_or_else(|| SyncError::Protocol("missing or invalid X-Generation".into()))
}

pub(crate) fn prepare(
    transport: &dyn Transport,
    url: &str,
    destination: &Path,
    expect_id: &str,
    minimum_generation: i64,
) -> Result<PreparedDownload> {
    prepare_with_progress(
        transport,
        url,
        destination,
        expect_id,
        minimum_generation,
        &mut |_, _| {},
    )
}

pub(crate) fn prepare_with_progress(
    transport: &dyn Transport,
    url: &str,
    destination: &Path,
    expect_id: &str,
    minimum_generation: i64,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<PreparedDownload> {
    let resp = transport.get_with_progress(url, progress)?;
    if resp.status != 200 {
        return Err(resp.status_error("GET /catalogue"));
    }
    if resp.body.len() as u64 > MAX_SNAPSHOT_BYTES {
        return Err(SyncError::Protocol(
            "catalogue download exceeds the snapshot limit".into(),
        ));
    }
    let generation = verify_headers(&resp, expect_id, minimum_generation)?;
    let temp = util::TempPath::reserve(destination, "download")?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(temp.path())?;
    file.write_all(&resp.body)?;
    file.sync_all()?;
    drop(file);
    let bytes = resp.body.len() as u64;
    finish(
        PreparedDownload {
            temp,
            generation,
            bytes,
            snapshot_bytes: bytes,
            incremental: false,
        },
        expect_id,
    )
}

fn verify_headers(resp: &HttpResponse, expect_id: &str, minimum_generation: i64) -> Result<i64> {
    if resp.header(HEADER_ID) != Some(expect_id) {
        return Err(SyncError::Protocol("download catalogue id mismatch".into()));
    }
    let generation = header_generation(resp)?;
    if generation < minimum_generation {
        return Err(SyncError::Protocol(
            "download is older than the acknowledged server state".into(),
        ));
    }
    Ok(generation)
}

fn finish(download: PreparedDownload, expect_id: &str) -> Result<PreparedDownload> {
    let temp = &download.temp;
    util::verify_catalogue(temp.path(), expect_id)?;
    {
        let c = icatalog_catalog::Catalog::open_existing(temp.path())?;
        let mode: String = c
            .connection()
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .map_err(icatalog_catalog::CatalogError::from)?;
        if mode != "delete" {
            return Err(SyncError::Integrity(
                "downloaded catalogue must use SQLite DELETE journal mode".into(),
            ));
        }
        if c.generation()? != Some(download.generation) {
            return Err(SyncError::Integrity(
                "snapshot header and catalogue generation differ".into(),
            ));
        }
        if c.is_replica()? {
            return Err(SyncError::Integrity(
                "server sent a replica instead of an authoritative catalogue".into(),
            ));
        }
        let state = delta::encode(expect_id, &delta::current(&c)?)?;
        c.set_replica_base(download.generation, &state)?;
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(temp.path())?
        .sync_all()?;
    Ok(download)
}

pub(crate) enum IncrementalPull {
    Ready(PreparedDownload),
    Fallback { bytes: u64 },
}

pub(crate) fn report_transfer(ctx: &Context, completed: u64, total: Option<u64>) {
    ctx.report_progress(SyncProgress {
        phase: SyncPhase::Downloading,
        completed: Some(completed),
        total,
    });
}

pub(crate) fn try_incremental(
    ctx: &Context,
    transport: &dyn Transport,
    base: &str,
    expect_id: &str,
    minimum_generation: i64,
    source: &mut File,
) -> Result<IncrementalPull> {
    let resp = transport.get_with_progress(
        &format!("{}{}", base.trim_end_matches('/'), blocks::MANIFEST_PATH),
        &mut |done, _| report_transfer(ctx, done, None),
    )?;
    if resp.status != 200 {
        return Err(resp.status_error("GET /catalogue/manifest"));
    }
    let generation = verify_headers(&resp, expect_id, minimum_generation)?;
    let manifest = Manifest::decode(&resp.body)?;
    let mut downloaded = resp.body.len() as u64;
    let local_size = source.metadata()?.len();
    if local_size == 0 || local_size > MAX_SNAPSHOT_BYTES {
        return Ok(IncrementalPull::Fallback { bytes: downloaded });
    }
    ctx.report_progress(SyncProgress {
        phase: SyncPhase::Comparing,
        completed: None,
        total: None,
    });
    let offsets = manifest.offsets(source, local_size)?;
    let mut missing = Vec::new();
    let mut total = downloaded;
    for (index, offset) in offsets.iter().enumerate() {
        if offset.is_none() {
            let index = index as u32; // At most 4 GiB / 4 KiB blocks.
            total += manifest.range(index)?.1 as u64;
            missing.push(index);
        }
    }
    if total * 10 > manifest.size * 9 {
        return Ok(IncrementalPull::Fallback { bytes: downloaded });
    }
    let temp = util::TempPath::reserve(ctx.path(), "download")?;
    let mut target = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(temp.path())?;
    let mut buffer = [0; blocks::BLOCK_SIZE];
    for (index, offset) in offsets.into_iter().enumerate() {
        if let Some(offset) = offset {
            let index = index as u32;
            let bytes = buffer.get_mut(..manifest.range(index)?.1).ok_or_else(|| {
                SyncError::Protocol("invalid reusable catalogue block length".into())
            })?;
            source.seek(SeekFrom::Start(offset))?;
            source.read_exact(bytes)?;
            manifest.write_block(&mut target, index, bytes)?;
        }
    }
    report_transfer(ctx, downloaded, Some(total));
    let url = format!("{}{}", base.trim_end_matches('/'), blocks::BLOCKS_PATH);
    for batch in missing.chunks(blocks::BATCH_SIZE) {
        let resp = transport.post(&url, &blocks::encode_request(&manifest.digest, batch))?;
        downloaded += resp.body.len() as u64;
        if resp.status == 409 {
            return Ok(IncrementalPull::Fallback { bytes: downloaded });
        }
        if resp.status != 200 {
            return Err(resp.status_error("POST /catalogue/blocks"));
        }
        if verify_headers(&resp, expect_id, generation)? != generation {
            return Err(SyncError::Protocol(
                "catalogue block generation differs from manifest".into(),
            ));
        }
        let mut body = resp.body.as_slice();
        for &index in batch {
            let len = manifest.range(index)?.1;
            let (block, rest) = body
                .split_at_checked(len)
                .ok_or_else(|| SyncError::Protocol("truncated catalogue block response".into()))?;
            manifest.write_block(&mut target, index, block)?;
            body = rest;
        }
        if !body.is_empty() {
            return Err(SyncError::Protocol(
                "trailing bytes in catalogue block response".into(),
            ));
        }
        report_transfer(ctx, downloaded, Some(total));
    }
    manifest.verify(&mut target)?;
    target.sync_all()?;
    drop(target);
    finish(
        PreparedDownload {
            temp,
            generation,
            bytes: downloaded,
            snapshot_bytes: manifest.size,
            incremental: true,
        },
        expect_id,
    )
    .map(IncrementalPull::Ready)
}
