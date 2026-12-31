//! Shared bounded directory walk and per-file ingest, used by `import` and `update`.
use super::media_root::MediaRoot;
use crate::{Context, EngineError, Result};
use icatalog_catalog::{Annotation, Asset, AssetMeta, MetadataRaw, Thumbnail as CatalogThumbnail};
use icatalog_media::XmpData;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

mod sidecar;
pub(super) use sidecar::Extensions as SidecarExtensions;

pub(super) const MAX_DEPTH: usize = 64;
pub(super) const MAX_FILE: u64 = 512 * 1024 * 1024;
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SourceReadError {
    Io,
    Changed,
    TooLarge,
}

pub(super) fn read_source(
    reader: impl Read,
    observed_len: u64,
    max_len: u64,
) -> std::result::Result<Vec<u8>, SourceReadError> {
    if observed_len > max_len {
        return Err(SourceReadError::TooLarge);
    }
    let capacity = usize::try_from(observed_len).map_err(|_| SourceReadError::TooLarge)?;
    let read_limit = observed_len
        .checked_add(1)
        .ok_or(SourceReadError::TooLarge)?;
    let mut reader = reader.take(read_limit);
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(capacity)
        .map_err(|_| SourceReadError::Io)?;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = match reader.read(&mut buffer) {
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(SourceReadError::Io),
        };
        if n == 0 {
            break;
        }
        let next_len = bytes
            .len()
            .checked_add(n)
            .ok_or(SourceReadError::TooLarge)?;
        let next_len = u64::try_from(next_len).map_err(|_| SourceReadError::TooLarge)?;
        if next_len > max_len {
            return Err(SourceReadError::TooLarge);
        }
        if next_len > observed_len {
            return Err(SourceReadError::Changed);
        }
        let chunk = buffer.get(..n).ok_or(SourceReadError::Io)?;
        bytes.extend_from_slice(chunk);
    }
    if u64::try_from(bytes.len()).map_err(|_| SourceReadError::TooLarge)? != observed_len {
        return Err(SourceReadError::Changed);
    }
    Ok(bytes)
}
/// Parse the optional `recursive` param (default true).
pub(super) fn parse_recursive(v: Option<&str>) -> Result<bool> {
    match v {
        None | Some("true" | "1" | "yes") => Ok(true),
        Some("false" | "0" | "no") => Ok(false),
        Some(value) => Err(EngineError::BadParam(format!(
            "bad recursive value: {value}"
        ))),
    }
}

/// Regular files found by [`walk`] plus the number of directory/entry errors.
pub(super) struct Walked {
    pub files: Vec<PathBuf>,
    pub sidecars: SidecarExtensions,
    pub errors: u64,
}

/// External JPEGs can remain after a switch to embedded storage. Recognize
/// them beside both the open catalogue pathname and the real catalogue file.
pub(super) fn preview_cache_directories(ctx: &Context) -> Vec<PathBuf> {
    let actual_catalogue = std::fs::canonicalize(ctx.path()).ok();
    [Some(ctx.path()), actual_catalogue.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(|path| {
            let cache = crate::previews::cache_directory(path);
            let metadata = std::fs::symlink_metadata(&cache).ok()?;
            metadata
                .is_dir()
                .then(|| std::fs::canonicalize(cache).ok())
                .flatten()
        })
        .collect()
}

fn is_known_preview_copy(
    ctx: &Context,
    dir: &Path,
    media: &MediaRoot,
    relative: &Path,
    hash: &str,
) -> Result<bool> {
    if !dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("previews"))
        || !ctx.catalog().has_preview_blob(hash)?
    {
        return Ok(false);
    }
    // A catalogue can generate a cache beside a symlink in another directory.
    // Require a recorded hash and matching bytes outside its known stores.
    let Ok(file) = media.open_file(relative) else {
        return Ok(false);
    };
    let limit = icatalog_catalog::MAX_PREVIEW_BYTES as u64;
    Ok(icatalog_media::content_hash_reader(file.take(limit + 1))
        .is_ok_and(|(actual, len)| len <= limit && actual.strip_prefix("sha256:") == Some(hash)))
}

/// Bounded walk: depth <= `MAX_DEPTH`; skips symlink entries and preview JPEGs.
pub(super) fn walk(
    root: &Path,
    media: &MediaRoot,
    recursive: bool,
    ctx: &Context,
    preview_directories: &[PathBuf],
) -> Result<Walked> {
    let mut out = Walked {
        files: Vec::new(),
        sidecars: SidecarExtensions::default(),
        errors: 0,
    };
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        ctx.check_cancelled()?;
        let relative = dir
            .strip_prefix(root)
            .map_err(|_| EngineError::Unsupported("directory is outside the scan root".into()))?;
        let Ok(rd) = media
            .check_directory(relative)
            .and_then(|()| std::fs::read_dir(&dir))
        else {
            out.errors += 1;
            continue;
        };
        let mut is_preview_directory = None;
        for entry in rd {
            ctx.check_cancelled()?;
            let Ok(entry) = entry else {
                out.sidecars = SidecarExtensions::ALL;
                out.errors += 1;
                continue;
            };
            let name = entry.file_name();
            // Include links and non-files in discovery so the confined open
            // reports unsafe companions instead of treating them as removals.
            let sidecar = out.sidecars.observe(Path::new(&name));
            let Ok(ft) = entry.file_type() else {
                out.errors += 1;
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if recursive && depth < MAX_DEPTH {
                    stack.push((entry.path(), depth + 1));
                }
            } else if ft.is_file() && !sidecar {
                if let Some(hash) = name
                    .to_str()
                    .and_then(|name| name.strip_suffix(".jpg"))
                    .filter(|hash| icatalog_catalog::valid_preview_hash(hash))
                {
                    let known_store = *is_preview_directory.get_or_insert_with(|| {
                        !preview_directories.is_empty()
                            && std::fs::canonicalize(&dir)
                                .is_ok_and(|path| preview_directories.contains(&path))
                    });
                    if known_store
                        || is_known_preview_copy(ctx, &dir, media, &relative.join(&name), hash)?
                    {
                        continue;
                    }
                }
                out.files.push(entry.path());
            }
        }
    }
    Ok(out)
}

pub(super) fn has_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(icatalog_media::supported_extension)
        .unwrap_or(false)
}

/// Whether the extension marks a RAW container rather than a raster TIFF.
pub(super) fn has_raw_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(icatalog_media::is_raw_extension)
}

/// Why a candidate file was skipped rather than imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SkipReason {
    /// Extension is not supported by the shared media adapter.
    UnsupportedExt,
    /// Larger than `MAX_FILE`.
    TooLarge,
    /// Extension matched but the bytes are not a decodable image.
    NotImage,
    /// A RAW container with neither a usable preview nor a supported rendering path.
    RawNoPreview,
    /// A creative document has no usable rendition within the supported limits.
    DocumentNoPreview,
    /// The current catalogue path model cannot represent this filename.
    NonUtf8Path,
    /// A discovered path matches the display spelling of a legacy row only.
    AmbiguousPath,
}

impl SkipReason {
    pub(super) fn label(self) -> &'static str {
        match self {
            SkipReason::UnsupportedExt => "unsupported file type",
            SkipReason::TooLarge => "larger than 512 MiB",
            SkipReason::NotImage => "not a recognised image",
            SkipReason::RawNoPreview => "RAW file with no usable preview or supported conversion",
            SkipReason::DocumentNoPreview => {
                "document preview unavailable (unsupported, damaged or exceeds limits)"
            }
            SkipReason::NonUtf8Path => "path is not UTF-8",
            SkipReason::AmbiguousPath => "ambiguous catalogue path",
        }
    }
}

/// Track per-reason skip counts.
pub(super) fn note_skip(skips: &mut Vec<(SkipReason, u64)>, s: SkipReason) {
    match skips.iter_mut().find(|(k, _)| *k == s) {
        Some((_, c)) => *c += 1,
        None => skips.push((s, 1)),
    }
}

/// Table rows ("skipped: <label>", count) for every reason observed.
pub(super) fn skip_rows(skips: &[(SkipReason, u64)]) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for (s, c) in skips {
        if *c > 0 {
            rows.push(vec![format!("skipped: {}", s.label()), c.to_string()]);
        }
    }
    rows
}

/// What happened to one file.
pub(super) enum Ingested {
    Added { errors: u64 },
    Changed { errors: u64 },
    Unchanged { errors: u64 },
    Duplicate,
    Skipped(SkipReason),
    Failed,
}

/// Round down to the start of the containing Unix second, including
/// fractional times before 1970. Leave unavailable times out of the catalogue.
fn unix_seconds(time: std::time::SystemTime) -> Option<i64> {
    let seconds = match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(elapsed) => i128::from(elapsed.as_secs()),
        Err(error) => {
            let before = error.duration();
            -i128::from(before.as_secs()) - i128::from(before.subsec_nanos() != 0)
        }
    };
    i64::try_from(seconds).ok()
}

/// Write previously decoded EXIF metadata and grid thumbnail.
fn write_derived(
    ctx: &Context,
    asset_id: i64,
    file_size: i64,
    mtime: Option<i64>,
    prepared: icatalog_media::PreparedMedia,
) -> Result<u64> {
    capture_color(ctx, asset_id, &prepared.color)?;
    let icatalog_media::PreparedMedia {
        exif: d,
        thumbnail: t,
        source,
        metadata_errors: errors,
        ..
    } = prepared;
    // A changed file can lose its EXIF. Clear stale metadata so the display
    // fallback cannot rotate the new thumbnail using an old orientation.
    if d != Default::default() || ctx.catalog().asset_meta(asset_id)?.is_some() {
        ctx.catalog().upsert_asset_meta(&AssetMeta {
            asset_id,
            captured_local: d.captured_local,
            tz_offset_min: d.tz_offset_min,
            make: d.make,
            model: d.model,
            lens: d.lens,
            focal_length_mm: d.focal_length_mm,
            f_number: d.f_number,
            exposure_s: d.exposure_s,
            iso: d.iso,
            gps_lat: d.gps_lat,
            gps_lon: d.gps_lon,
            orientation: d.orientation,
            duration_ms: None,
        })?;
    }
    ctx.catalog().insert_thumbnail(&CatalogThumbnail {
        asset_id,
        size_class: i64::from(icatalog_media::GRID_LONG_EDGE),
        source: source.into(),
        format: t.format,
        width: t.width,
        height: t.height,
        orientation_applied: t.orientation_applied,
        bytes: t.bytes,
        derived_from: mtime.map(|time| format!("{file_size}:{time}")),
        generator_version: icatalog_media::generator_version(Some(&prepared.format)),
    })?;
    Ok(errors)
}

fn capture_color(ctx: &Context, asset_id: i64, color: &icatalog_media::ColorInfo) -> Result<()> {
    for (key, value) in [
        ("color_model", &color.model),
        ("icc_profile", &color.profile),
    ] {
        ctx.catalog().insert_metadata_raw(&MetadataRaw {
            asset_id,
            scheme: "image_info".into(),
            key: key.into(),
            seq: 0,
            value: value.as_deref().unwrap_or_default().as_bytes().to_vec(),
        })?;
    }
    Ok(())
}

/// Locate and store the XMP packet verbatim (idempotent); returns the parsed data.
fn capture_xmp(ctx: &Context, asset_id: i64, packet: Option<&str>) -> Result<Option<XmpData>> {
    ctx.catalog()
        .delete_metadata_raw_for_asset_scheme(asset_id, "xmp_packet")?;
    let Some(packet) = packet else {
        return Ok(None);
    };
    ctx.catalog().insert_metadata_raw(&MetadataRaw {
        asset_id,
        scheme: "xmp_packet".into(),
        key: "raw".into(),
        seq: 0,
        value: packet.as_bytes().to_vec(),
    })?;
    Ok(Some(icatalog_media::parse_xmp(packet)))
}

/// Map XMP color names and known aliases to category IDs.
fn map_xmp_label(s: &str) -> Option<i64> {
    let name = s.trim();
    let alias = match name.to_ascii_lowercase().as_str() {
        "magenta" => "Pink",
        "violet" | "indigo" => "Purple",
        "cyan" => "Blue",
        "lime" => "Yellow",
        "black" => "Red",
        "white" => "None",
        "grey" => "Gray",
        _ => name,
    };
    icatalog_catalog::CATEGORY_NAMES
        .iter()
        .position(|category| category.eq_ignore_ascii_case(alias))
        .and_then(|index| i64::try_from(index).ok())
}

/// Seed rating, category, caption and keywords from XMP on first ingest only.
fn seed_xmp(ctx: &Context, asset_id: i64, data: &XmpData) -> Result<()> {
    let mut ann = ctx.catalog().annotation(asset_id)?.unwrap_or(Annotation {
        asset_id,
        rating: 0,
        label: 0,
        caption: None,
        headline: None,
        creator: None,
        copyright: None,
        updated_utc: None,
    });
    let mut changed = false;
    if let Some(n) = data.rating {
        if (1..=5).contains(&n) && ann.rating == 0 {
            ann.rating = i64::from(n);
            changed = true;
        }
    }
    if let Some(lbl) = &data.label {
        if ann.label == 0 {
            if let Some(m) = map_xmp_label(lbl) {
                ann.label = m;
                changed = true;
            }
        }
    }
    if let Some(d) = &data.description {
        if ann.caption.as_deref().unwrap_or("").is_empty() && !d.is_empty() {
            ann.caption = Some(d.clone());
            changed = true;
        }
    }
    if changed {
        ann.updated_utc = Some(super::edit::utc_iso_now());
        ctx.catalog().set_annotation(&ann)?;
    }
    for name in &data.keywords {
        if name.is_empty() {
            continue;
        }
        let kid = ctx.catalog().ensure_keyword(name, None)?;
        ctx.catalog().add_asset_keyword(asset_id, kid)?;
    }
    Ok(())
}

/// A folded filename only narrows the candidates. Confirm both spellings
/// resolve to the same directory entry before selecting a catalogue row.
#[derive(Default)]
pub(super) struct CaseAliases(HashMap<PathBuf, Vec<String>>);

impl CaseAliases {
    fn key(path: &Path) -> Option<PathBuf> {
        use caseless::Caseless;
        use unicode_normalization::UnicodeNormalization;
        let name = path.file_name()?.to_str()?;
        let key: String = name.chars().nfd().default_case_fold().nfd().collect();
        Some(path.with_file_name(key))
    }

    pub(super) fn record(&mut self, path: &str) {
        if let Some(key) = Self::key(Path::new(path)) {
            self.0.entry(key).or_default().push(path.to_owned());
        }
    }

    pub(super) fn lookup(&self, path: &Path) -> Result<Option<&str>> {
        let Some(candidates) = Self::key(path).and_then(|key| self.0.get(&key)) else {
            return Ok(None);
        };
        if candidates.iter().any(|old| Path::new(old) == path) {
            return Ok(None);
        }
        let mut found = None;
        for old in candidates {
            // Distinct hard links can have the same inode. Compare actual
            // names instead and never follow an obsolete leaf symlink.
            if !std::fs::symlink_metadata(old).is_ok_and(|md| md.is_file())
                || std::fs::canonicalize(old)? != std::fs::canonicalize(path)?
            {
                continue;
            }
            if found.replace(old.as_str()).is_some() {
                return Err(EngineError::Unsupported(
                    "multiple catalogue rows match the renamed original".into(),
                ));
            }
        }
        Ok(found)
    }
}

/// Ingest one file. With `refresh`, a file already catalogued at this path is
/// compared and updated in place (uid stays stable, `missing` is cleared);
/// without it, content already known by uid is a duplicate.
pub(super) fn ingest(
    ctx: &Context,
    path: &Path,
    alias: Option<&str>,
    refresh: bool,
    folder_id: Option<i64>,
    (root, relative): (&MediaRoot, &Path),
    extensions: SidecarExtensions,
) -> Result<Ingested> {
    ctx.check_cancelled()?;
    if !has_image_ext(path) {
        return Ok(Ingested::Skipped(SkipReason::UnsupportedExt));
    }
    let Some(path_str) = path.to_str() else {
        return Ok(Ingested::Skipped(SkipReason::NonUtf8Path));
    };
    let mut existing = ctx.catalog().asset_by_path(path_str)?;
    if let Some(old) = alias {
        if existing.is_some() {
            return Ok(Ingested::Skipped(SkipReason::AmbiguousPath));
        }
        let Some(name) = Path::new(old).file_name() else {
            return Ok(Ingested::Skipped(SkipReason::AmbiguousPath));
        };
        if root.open_file(&relative.with_file_name(name)).is_err()
            || std::fs::canonicalize(old)? != std::fs::canonicalize(path)?
        {
            return Ok(Ingested::Failed);
        }
        let Some(row) = ctx.catalog().asset_by_path(old)? else {
            return Ok(Ingested::Failed);
        };
        if row.name_raw.is_some() || ctx.catalog().asset_path_conflicts(old, row.id)? {
            return Ok(Ingested::Skipped(SkipReason::AmbiguousPath));
        }
        existing = Some(row);
    }
    if existing
        .as_ref()
        .is_some_and(|asset| super::media_root::original_path(asset).is_err())
    {
        return Ok(Ingested::Skipped(SkipReason::AmbiguousPath));
    }
    let Ok(file) = root.open_file(relative) else {
        return Ok(Ingested::Failed);
    };
    let Ok(md) = file.metadata() else {
        return Ok(Ingested::Failed);
    };
    if md.len() > MAX_FILE {
        return Ok(Ingested::Skipped(SkipReason::TooLarge));
    }
    if !refresh {
        if let Some(asset) = existing.as_mut() {
            // Explicit reimport can reattach a previously detached original.
            // Keep the existing row and only attach when the bytes match.
            if let (None, Some(folder_id), Some(hash)) =
                (asset.folder_id, folder_id, asset.content_hash.as_deref())
            {
                if md.is_file()
                    && !ctx.catalog().asset_path_conflicts(path_str, asset.id)?
                    && icatalog_media::content_hash_reader(file.take(md.len().saturating_add(1)))
                        .is_ok_and(|(actual, len)| len == md.len() && actual == hash)
                {
                    ctx.check_cancelled()?;
                    asset.folder_id = Some(folder_id);
                    asset.missing = false;
                    if alias.is_some() {
                        adopt_spelling(asset, path_str)?;
                    }
                    ctx.catalog().update_asset(asset)?;
                }
            }
            return Ok(Ingested::Duplicate);
        }
    }
    let sidecar = sidecar::Source {
        root,
        relative,
        extensions,
    };
    let outcome = ingest_opened(
        ctx,
        file,
        path_str,
        folder_id,
        existing,
        Some(md.len()),
        sidecar,
    )?;
    // Save the new spelling only after a successful read, including the
    // fast path where the content and thumbnail already match.
    if let (Some(old), Ingested::Unchanged { .. } | Ingested::Changed { .. }) = (alias, &outcome) {
        let mut asset = ctx.catalog().asset_by_path(old)?.ok_or_else(|| {
            EngineError::Unsupported("renamed original changed during update".into())
        })?;
        adopt_spelling(&mut asset, path_str)?;
        ctx.catalog().update_asset(&asset)?;
        if let Ingested::Unchanged { errors } = outcome {
            return Ok(Ingested::Changed { errors });
        }
    }
    Ok(outcome)
}

fn adopt_spelling(asset: &mut Asset, path: &str) -> Result<()> {
    let name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| EngineError::Unsupported("renamed original lacks a filename".into()))?;
    asset.path = path.to_owned();
    asset.name = name.to_owned();
    Ok(())
}

/// Refresh the identified row, even when a legacy catalogue shares its path
/// with another row. The caller has already opened and checked the original.
pub(super) fn refresh_opened(
    ctx: &Context,
    file: File,
    asset: Asset,
    root: &MediaRoot,
    relative: &Path,
) -> Result<Ingested> {
    let path = asset.path.clone();
    let sidecar = sidecar::Source {
        root,
        relative,
        extensions: SidecarExtensions::ALL,
    };
    ingest_opened(ctx, file, &path, None, Some(asset), None, sidecar)
}

/// Both unchanged paths reuse the prior grid image. Check the stored pixels
/// within the same encoded-byte limit as the desktop thumbnail loader.
fn reusable_thumbnail(ctx: &Context, asset: &Asset) -> Result<bool> {
    let Some((size, time)) = asset.file_size.zip(asset.mtime) else {
        return Ok(false);
    };
    let edge = i64::from(icatalog_media::GRID_LONG_EDGE);
    let Some(t) = ctx
        .catalog()
        .thumbnail_bounded(asset.id, edge, 8 * 1024 * 1024)?
    else {
        return Ok(false);
    };
    let version = icatalog_media::generator_version(asset.format.as_deref());
    Ok(t.generator_version == version
        && t.source != "heif_placeholder"
        && t.derived_from.as_deref() == Some(format!("{size}:{time}").as_str())
        && t.format == "jpeg"
        && icatalog_media::valid_grid_jpeg(&t.bytes, t.width, t.height))
}

fn ingest_opened(
    ctx: &Context,
    mut file: File,
    path_str: &str,
    folder_id: Option<i64>,
    existing: Option<Asset>,
    observed_len: Option<u64>,
    sidecar: sidecar::Source<'_>,
) -> Result<Ingested> {
    let path = Path::new(path_str);
    if !has_image_ext(path) {
        return Ok(Ingested::Skipped(SkipReason::UnsupportedExt));
    }
    let Ok(md) = file.metadata() else {
        return Ok(Ingested::Failed);
    };
    if !md.is_file() || observed_len.is_some_and(|length| md.len() != length) {
        return Ok(Ingested::Failed);
    }
    if md.len() > MAX_FILE {
        return Ok(Ingested::Skipped(SkipReason::TooLarge));
    }
    let file_size = i64::try_from(md.len()).unwrap_or(i64::MAX);
    let mtime = md.modified().ok().and_then(unix_seconds);
    let mut reuse_thumbnail = false;
    if let Some(a) = &existing {
        reuse_thumbnail = mtime.is_some() && reusable_thumbnail(ctx, a)?;
        let has_color_info = ctx
            .catalog()
            .metadata_raw_for_asset_scheme(a.id, "image_info")?
            .iter()
            .any(|m| m.key == "color_model");
        if a.file_size == Some(file_size) && a.mtime == mtime && has_color_info && reuse_thumbnail {
            // Size and second-resolution mtime can remain unchanged after
            // replacement. Hash before taking the unchanged fast path.
            let Ok((current_hash, read_len)) =
                icatalog_media::content_hash_reader((&mut file).take(MAX_FILE.saturating_add(1)))
            else {
                return Ok(Ingested::Failed);
            };
            if read_len > MAX_FILE {
                return Ok(Ingested::Skipped(SkipReason::TooLarge));
            }
            if read_len != md.len() {
                return Ok(Ingested::Failed);
            }
            if a.content_hash.as_deref() == Some(current_hash.as_str()) {
                if a.missing {
                    ctx.catalog().set_asset_missing(a.id, false)?;
                }
                return Ok(sidecar.capture(ctx, a.id)?.outcome());
            }
            if file.seek(SeekFrom::Start(0)).is_err() {
                return Ok(Ingested::Failed);
            }
        }
    }
    let bytes = match read_source(file, md.len(), MAX_FILE) {
        Ok(bytes) => bytes,
        Err(SourceReadError::TooLarge) => return Ok(Ingested::Skipped(SkipReason::TooLarge)),
        Err(SourceReadError::Changed | SourceReadError::Io) => return Ok(Ingested::Failed),
    };
    let hint = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    // Decode/render before writing anything: a corrupt replacement keeps its
    // previous asset fields and thumbnail together.
    let prepared = match icatalog_media::prepare_media(&bytes, hint, icatalog_media::GRID_LONG_EDGE)
    {
        Ok(prepared) => prepared,
        Err(_) => {
            return Ok(Ingested::Skipped(if has_raw_ext(path) {
                SkipReason::RawNoPreview
            } else if matches!(
                hint.to_ascii_lowercase().as_str(),
                "jpg"
                    | "jpeg"
                    | "png"
                    | "gif"
                    | "webp"
                    | "bmp"
                    | "tif"
                    | "tiff"
                    | "heic"
                    | "heif"
                    | "avif"
            ) {
                SkipReason::NotImage
            } else {
                SkipReason::DocumentNoPreview
            }))
        }
    };
    ctx.check_cancelled()?;
    let format = prepared.format.clone();
    let (width, height) = (prepared.width, prepared.height);
    let hash = icatalog_media::content_hash(&bytes);
    if let Some(mut a) = existing {
        let same = a.content_hash.as_deref() == Some(hash.as_str());
        if same && reuse_thumbnail {
            let retag = a.file_size != Some(file_size) || a.mtime != mtime;
            a.file_size = Some(file_size);
            a.mtime = mtime;
            a.missing = false;
            capture_color(ctx, a.id, &prepared.color)?;
            ctx.catalog().update_asset(&a)?;
            if let Some(mtime) = mtime.filter(|_| retag) {
                ctx.catalog().retag_thumbnail(
                    a.id,
                    i64::from(icatalog_media::GRID_LONG_EDGE),
                    &format!("{file_size}:{mtime}"),
                )?;
            }
            return Ok(sidecar.capture(ctx, a.id)?.outcome());
        }
        a.file_size = Some(file_size);
        a.mtime = mtime;
        a.missing = false;
        a.content_hash = Some(hash);
        a.format = Some(format);
        a.width = width;
        a.height = height;
        ctx.catalog().update_asset(&a)?;
        capture_xmp(ctx, a.id, prepared.xmp_packet.as_deref())?;
        let errors = sidecar.capture(ctx, a.id)?.errors
            + write_derived(ctx, a.id, file_size, mtime, prepared)?;
        return Ok(Ingested::Changed { errors });
    }
    if ctx.catalog().has_content_hash(&hash)? {
        return Ok(Ingested::Duplicate);
    }
    let a = Asset {
        id: 0,
        uid: ctx.catalog().new_asset_uid()?,
        folder_id,
        path: path_str.to_owned(),
        path_raw: None,
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        name_raw: None,
        format: Some(format),
        file_size: Some(file_size),
        width,
        height,
        color_space: None,
        mtime,
        content_hash: Some(hash),
        missing: false,
    };
    let asset_id = ctx.catalog().insert_asset(&a)?;
    let embedded = capture_xmp(ctx, asset_id, prepared.xmp_packet.as_deref())?;
    let captured = sidecar.capture(ctx, asset_id)?;
    let sidecar_errors = captured.errors;
    if let Some(data) = captured.seed(embedded) {
        seed_xmp(ctx, asset_id, &data)?;
    }
    let errors = sidecar_errors + write_derived(ctx, asset_id, file_size, mtime, prepared)?;
    Ok(Ingested::Added { errors })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn signed_unix_seconds_round_towards_the_earlier_second() {
        use std::time::{Duration, UNIX_EPOCH};
        assert_eq!(unix_seconds(UNIX_EPOCH), Some(0));
        assert_eq!(
            unix_seconds(UNIX_EPOCH + Duration::from_millis(500)),
            Some(0)
        );
        assert_eq!(
            unix_seconds(UNIX_EPOCH - Duration::from_millis(500)),
            Some(-1)
        );
        assert_eq!(unix_seconds(UNIX_EPOCH - Duration::from_secs(1)), Some(-1));
    }

    #[test]
    fn source_read_stops_when_bytes_grow_past_observed_size_or_cap() {
        let mut grown = Cursor::new(vec![7u8; 1024]);
        assert!(matches!(
            read_source(&mut grown, 8, 64),
            Err(SourceReadError::Changed)
        ));
        assert_eq!(grown.position(), 9);

        let mut too_large = Cursor::new(vec![7u8; 1024]);
        assert!(matches!(
            read_source(&mut too_large, 64, 64),
            Err(SourceReadError::TooLarge)
        ));
        assert_eq!(too_large.position(), 65);

        let mut shrunk = Cursor::new(vec![7u8; 7]);
        assert!(matches!(
            read_source(&mut shrunk, 8, 64),
            Err(SourceReadError::Changed)
        ));
        assert_eq!(
            read_source(Cursor::new(vec![7u8; 8]), 8, 64).unwrap(),
            vec![7u8; 8]
        );
    }
}
