//! Search saved embeddings. Only explicit indexing looks for older .vec files.
use super::{missing_index, require_catalogue, SemanticMatches};
use crate::commands::{preview, previews};
use crate::registry::run_atomic_with_lock;
use crate::{Context, EngineError, Outcome, Result, ScanPhase, ScanProgress};
use icatalog_catalog::{valid_preview_hash, AssetQuery, Preview, EMBEDDING_DIMENSIONS as DIM};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const BYTES: usize = DIM * 4;
const MAX_SCORES: usize = 1_000_000;

pub(super) struct LegacyCache {
    directory: PathBuf,
    model: String,
}

fn valid_vector(vector: &[f32]) -> bool {
    vector.len() == DIM && (vector.iter().map(|v| v * v).sum::<f32>() - 1.).abs() <= 0.001
}

impl LegacyCache {
    pub(super) fn new(directory: &Path, model: &str, id: &str) -> Self {
        let key = Sha256::new()
            .chain_update(model)
            .chain_update([0])
            .chain_update(id)
            .finalize();
        Self {
            directory: directory.join(format!("index-{key:x}")),
            model: model.to_owned(),
        }
    }

    fn checksum(&self, hash: &str, bytes: &[u8]) -> [u8; 32] {
        Sha256::new()
            .chain_update(
                self.directory
                    .file_name()
                    .unwrap_or_default()
                    .as_encoded_bytes(),
            )
            .chain_update(hash)
            .chain_update(bytes)
            .finalize()
            .into()
    }

    // A missing or damaged entry falls back to inference from verified preview bytes.
    fn read(&self, hash: &str) -> Option<Vec<f32>> {
        if !valid_preview_hash(hash) || !self.directory.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        let file = self.directory.join(format!("{hash}.vec"));
        let meta = file.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() != (BYTES + 32) as u64 {
            return None;
        }
        let mut bytes = [0u8; BYTES];
        let mut digest = [0u8; 32];
        // The entry can be exchanged for a pipe after the metadata check.
        #[cfg(unix)]
        let mut stream = {
            use rustix::fs::{open, Mode, OFlags};
            let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW;
            fs::File::from(open(file, flags, Mode::empty()).ok()?)
        };
        #[cfg(not(unix))]
        let mut stream = fs::File::open(file).ok()?;
        let opened = stream.metadata().ok()?;
        if !opened.is_file() || opened.len() != meta.len() {
            return None;
        }
        stream.read_exact(&mut bytes).ok()?;
        stream.read_exact(&mut digest).ok()?;
        if self.checksum(hash, &bytes) != digest {
            return None;
        }
        let vector = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|x| f32::from_le_bytes(*x))
            .collect::<Vec<_>>();
        valid_vector(&vector).then_some(vector)
    }
}

pub(super) fn search(
    ctx: &Context,
    catalogue: String,
    model: &str,
    query: &[f32],
) -> Result<SemanticMatches> {
    if !valid_vector(query) {
        return Err(EngineError::Unsupported(
            "Invalid SigLIP 2 query vector.".into(),
        ));
    }
    let mut scores = HashMap::new();
    ctx.catalog().visit_embeddings(model, |id, key, vector| {
        if ctx.check_cancelled().is_err() {
            return false;
        }
        let score = vector.iter().zip(query).map(|(a, b)| a * b).sum::<f32>();
        scores.insert((id, *key), score.to_bits());
        scores.len() <= MAX_SCORES
    })?;
    ctx.check_cancelled()?;
    if scores.len() > MAX_SCORES {
        return Err(EngineError::Unsupported(
            "SigLIP 2 search supports up to one million indexed images.".into(),
        ));
    }
    if scores.is_empty() {
        return Err(missing_index());
    }
    Ok(SemanticMatches {
        catalogue,
        model: model.to_owned(),
        scores,
        summary: String::new(),
    })
}

type Target = (i64, String, Option<String>);

fn current(ctx: &Context, (id, uid, hash): &Target) -> Result<Option<Preview>> {
    let Some(asset) = ctx
        .catalog()
        .asset(*id)?
        .filter(|a| a.uid == *uid && a.content_hash == *hash)
    else {
        return Ok(None);
    };
    let Some(reference) = ctx.catalog().preview(*id)? else {
        return Ok(None);
    };
    if hash.as_ref() != Some(&reference.source_hash)
        || !valid_preview_hash(&reference.hash)
        || !previews::current_generator(
            ctx,
            &reference,
            icatalog_media::generator_version(asset.format.as_deref()),
        )?
    {
        return Ok(None);
    }
    Ok(Some(reference))
}

pub(super) fn generate(
    ctx: &mut Context,
    catalogue: &str,
    legacy: &LegacyCache,
    mut encode: impl FnMut(&[u8]) -> Result<Vec<f32>>,
) -> Result<Outcome> {
    if ctx.is_read_only() || ctx.catalog().is_replica()? {
        return Err(EngineError::Unsupported(
            "Index images on a writable standalone or server catalogue.".into(),
        ));
    }
    let targets = run_atomic_with_lock(ctx, "semantic", false, |ctx| {
        ctx.verify_in_place_catalogue()?;
        if require_catalogue(ctx)?.id != catalogue {
            return Err(EngineError::BadParam(
                "Catalogue changed. Reopen it first.".into(),
            ));
        }
        Ok(ctx.catalog().description_targets(&AssetQuery::default())?)
    })?;
    let total = targets.len() as u64;
    let mut indexed = 0u64;
    let mut imported = 0u64;
    let mut cached = 0u64;
    let mut unavailable = 0u64;
    let report = |ctx: &Context, completed| {
        ctx.report_scan_progress(ScanProgress {
            phase: ScanPhase::Processing,
            completed,
            total: Some(total),
        })
    };
    report(ctx, 0);
    let mut cancelled = false;
    for (i, target) in targets.iter().enumerate() {
        if ctx.check_cancelled().is_err() {
            cancelled = true;
            break;
        }
        match index_one(ctx, catalogue, target, legacy, &mut encode) {
            Ok(Entry::Saved { from_file }) => {
                indexed += 1;
                imported += u64::from(from_file);
            }
            Ok(Entry::Cached) => cached += 1,
            Ok(Entry::Unavailable) => unavailable += 1,
            Err(error) => return Err(EngineError::Unsupported(format!(
                "SigLIP 2 indexing stopped at asset {}. Saved {indexed} entries. Run indexing again to resume. {error}",target.0
            ))),
        }
        report(ctx, (i as u64).saturating_add(1));
    }
    let state = if cancelled {
        "cancelled, completed entries kept"
    } else {
        "complete"
    };
    let hint = if unavailable > 0 {
        " Generate current previews and index again."
    } else {
        ""
    };
    Ok(Outcome::text(format!("SigLIP 2 index {state}. Indexed {indexed}, cached {cached}, unavailable or changed {unavailable}. Imported {imported} from the old index.{hint}")))
}

enum Entry {
    Saved { from_file: bool },
    Cached,
    Unavailable,
}

fn index_one(
    ctx: &mut Context,
    catalogue: &str,
    target: &Target,
    legacy: &LegacyCache,
    encode: &mut impl FnMut(&[u8]) -> Result<Vec<f32>>,
) -> Result<Entry> {
    let Some(reference) = current(ctx, target)? else {
        return Ok(Entry::Unavailable);
    };
    let (id, uid, _) = target;
    let model = &legacy.model;
    if ctx.catalog().embedding_current(*id, model)? {
        return Ok(Entry::Cached);
    }
    let (vector, from_file) = if let Some(v) = legacy.read(&reference.hash) {
        (v, true)
    } else {
        let data = crate::previews::read_recoverable(ctx.catalog(), ctx.path(), &reference.hash)?;
        let Some(jpeg) = data.filter(|bytes| preview::matches_header(&reference, bytes)) else {
            return Ok(Entry::Unavailable);
        };
        (encode(&jpeg)?, false)
    };
    run_atomic_with_lock(ctx, "semantic", true, |ctx| {
        ctx.verify_in_place_catalogue()?;
        if require_catalogue(ctx)?.id != catalogue
            || current(ctx, target)?.as_ref() != Some(&reference)
        {
            return Ok(Entry::Unavailable);
        }
        if ctx.catalog().embedding_current(*id, model)? {
            return Ok(Entry::Cached);
        }
        ctx.catalog().store_embedding(
            *id,
            uid,
            &reference.source_hash,
            &reference.hash,
            model,
            &vector,
        )?;
        Ok(Entry::Saved { from_file })
    })
}

#[cfg(test)]
mod tests;
