//! Shared bounded directory walk and per-file ingest, used by `import` and `update`.
use super::media_root::MediaRoot;
use crate::{Context, EngineError, Result};
use icatalog_catalog::{Annotation, Asset, AssetMeta, MetadataRaw, Thumbnail as CatalogThumbnail};
use icatalog_media::XmpData;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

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

fn is_known_preview_copy(ctx: &Context, dir: &Path, name: &Path, hash: &str) -> Result<bool> {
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
    let Ok(file) = std::fs::canonicalize(dir)
        .and_then(super::media_root::MediaRoot::open)
        .and_then(|root| root.open_file(name))
    else {
        return Ok(false);
    };
    let limit = icatalog_catalog::MAX_PREVIEW_BYTES as u64;
    Ok(icatalog_media::content_hash_reader(file.take(limit + 1))
        .is_ok_and(|(actual, len)| len <= limit && actual.strip_prefix("sha256:") == Some(hash)))
}

/// Bounded walk: depth <= `MAX_DEPTH`; skips symlink entries and preview JPEGs.
pub(super) fn walk(
    root: &Path,
    recursive: bool,
    ctx: &Context,
    preview_directories: &[PathBuf],
) -> Result<Walked> {
    let mut out = Walked {
        files: Vec::new(),
        errors: 0,
    };
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        ctx.check_cancelled()?;
        let Ok(rd) = std::fs::read_dir(&dir) else {
            out.errors += 1;
            continue;
        };
        let mut is_preview_directory = None;
        for entry in rd {
            ctx.check_cancelled()?;
            let Ok(entry) = entry else {
                out.errors += 1;
                continue;
            };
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
            } else if ft.is_file() {
                let name = entry.file_name();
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
                    if known_store || is_known_preview_copy(ctx, &dir, Path::new(&name), hash)? {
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
    Unchanged,
    Duplicate,
    Skipped(SkipReason),
    Failed,
}

fn mtime_secs(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Write previously decoded EXIF metadata and grid thumbnail.
fn write_derived(
    ctx: &Context,
    asset_id: i64,
    file_size: i64,
    mtime: i64,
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
        derived_from: Some(format!("{file_size}:{mtime}")),
        generator_version: icatalog_media::GENERATOR_VERSION,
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

/// Map an `xmp:Label` colour/name string to the numeric label 0-7.
/// Return None if there is no plausible mapping.
fn map_xmp_label(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let t = t.to_ascii_lowercase();
    match t.as_str() {
        "red" => Some(1),
        "orange" => Some(2),
        "yellow" => Some(3),
        "green" => Some(4),
        "blue" => Some(5),
        "purple" => Some(6),
        "pink" => Some(7),
        "magenta" => Some(7),
        "violet" => Some(6),
        "indigo" => Some(6),
        "cyan" => Some(5),
        "teal" => Some(4),
        "lime" => Some(3),
        "brown" => Some(2),
        "black" => Some(1),
        "white" => Some(0),
        "gray" | "grey" => Some(0),
        _ => None,
    }
}

/// Seed rating/caption/keywords from XMP on first ingest only.
/// `xmp:Label` (colour name) is mapped to 0-7 when possible and only sets the
/// annotation label if the asset has no user value (label == 0).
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
                if (0..=7).contains(&m) {
                    ann.label = m;
                    changed = true;
                }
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

/// Ingest one file. With `refresh`, a file already catalogued at this path is
/// compared and updated in place (uid stays stable, `missing` is cleared);
/// without it, content already known by uid is a duplicate.
pub(super) fn ingest(
    ctx: &Context,
    path: &Path,
    refresh: bool,
    folder_id: Option<i64>,
    confined: Option<(&MediaRoot, &Path)>,
) -> Result<Ingested> {
    ctx.check_cancelled()?;
    if !has_image_ext(path) {
        return Ok(Ingested::Skipped(SkipReason::UnsupportedExt));
    }
    let Some(path_str) = path.to_str() else {
        return Ok(Ingested::Skipped(SkipReason::NonUtf8Path));
    };
    if let Some((root, relative)) = confined {
        let Ok(file) = root.open_file(relative) else {
            return Ok(Ingested::Failed);
        };
        let existing = ctx.catalog().asset_by_path(path_str)?;
        return ingest_opened(ctx, file, path_str, folder_id, existing, None);
    }
    let Ok(md) = std::fs::metadata(path) else {
        return Ok(Ingested::Failed);
    };
    if md.len() > MAX_FILE {
        return Ok(Ingested::Skipped(SkipReason::TooLarge));
    }
    let known_path = ctx.catalog().asset_by_path(path_str)?;
    let mut existing = known_path;
    if !refresh {
        if let Some(asset) = existing.as_mut() {
            // Explicit reimport can reattach a previously detached original.
            // Keep the existing row and only attach when the bytes match.
            if let (None, Some(folder_id), Some(hash)) =
                (asset.folder_id, folder_id, asset.content_hash.as_deref())
            {
                if md.is_file()
                    && !ctx.catalog().asset_path_conflicts(path_str, asset.id)?
                    && std::fs::File::open(path)
                        .and_then(|file| {
                            icatalog_media::content_hash_reader(
                                file.take(md.len().saturating_add(1)),
                            )
                        })
                        .is_ok_and(|(actual, len)| len == md.len() && actual == hash)
                {
                    ctx.check_cancelled()?;
                    asset.folder_id = Some(folder_id);
                    asset.missing = false;
                    ctx.catalog().update_asset(asset)?;
                }
            }
            return Ok(Ingested::Duplicate);
        }
    }
    let Ok(file) = File::open(path) else {
        return Ok(Ingested::Failed);
    };
    ingest_opened(ctx, file, path_str, folder_id, existing, Some(md.len()))
}

/// Refresh the identified row, even when a legacy catalogue shares its path
/// with another row. The caller has already opened and checked the original.
pub(super) fn refresh_opened(ctx: &Context, file: File, asset: Asset) -> Result<Ingested> {
    let path = asset.path.clone();
    ingest_opened(ctx, file, &path, None, Some(asset), None)
}

fn ingest_opened(
    ctx: &Context,
    mut file: File,
    path_str: &str,
    folder_id: Option<i64>,
    existing: Option<Asset>,
    observed_len: Option<u64>,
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
    let mtime = mtime_secs(&md);
    let mut needs_thumbnail_repair = false;
    if let Some(a) = &existing {
        needs_thumbnail_repair = ctx
            .catalog()
            .thumbnail_generator_version(a.id, i64::from(icatalog_media::GRID_LONG_EDGE))?
            != Some(icatalog_media::GENERATOR_VERSION);
        let has_color_info = ctx
            .catalog()
            .metadata_raw_for_asset_scheme(a.id, "image_info")?
            .iter()
            .any(|m| m.key == "color_model");
        if a.file_size == Some(file_size) && a.mtime == Some(mtime) && has_color_info {
            let derived_from = format!("{file_size}:{mtime}");
            needs_thumbnail_repair |= ctx
                .catalog()
                .thumbnail_derivation(a.id, i64::from(icatalog_media::GRID_LONG_EDGE))?
                .as_deref()
                != Some(derived_from.as_str());
            if !needs_thumbnail_repair {
                // Size and second-resolution mtime can remain unchanged after
                // replacement. Hash before taking the unchanged fast path.
                let Ok((current_hash, read_len)) = icatalog_media::content_hash_reader(
                    (&mut file).take(MAX_FILE.saturating_add(1)),
                ) else {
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
                    return Ok(Ingested::Unchanged);
                }
                if file.seek(SeekFrom::Start(0)).is_err() {
                    return Ok(Ingested::Failed);
                }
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
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff"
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
        let prior_derivation = a
            .file_size
            .zip(a.mtime)
            .map(|(size, time)| format!("{size}:{time}"));
        let stored_derivation = ctx
            .catalog()
            .thumbnail_derivation(a.id, i64::from(icatalog_media::GRID_LONG_EDGE))?;
        if same
            && !needs_thumbnail_repair
            && stored_derivation.is_some()
            && stored_derivation.as_deref() == prior_derivation.as_deref()
        {
            a.file_size = Some(file_size);
            a.mtime = Some(mtime);
            a.missing = false;
            capture_color(ctx, a.id, &prepared.color)?;
            ctx.catalog().update_asset(&a)?;
            let current_derivation = format!("{file_size}:{mtime}");
            if stored_derivation.as_deref() != Some(current_derivation.as_str()) {
                ctx.catalog().retag_thumbnail(
                    a.id,
                    i64::from(icatalog_media::GRID_LONG_EDGE),
                    &current_derivation,
                )?;
            }
            return Ok(Ingested::Unchanged);
        }
        a.file_size = Some(file_size);
        a.mtime = Some(mtime);
        a.missing = false;
        a.content_hash = Some(hash);
        a.format = Some(format);
        a.width = width;
        a.height = height;
        ctx.catalog().update_asset(&a)?;
        capture_xmp(ctx, a.id, prepared.xmp_packet.as_deref())?;
        let errors = write_derived(ctx, a.id, file_size, mtime, prepared)?;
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
        mtime: Some(mtime),
        content_hash: Some(hash),
        missing: false,
    };
    let asset_id = ctx.catalog().insert_asset(&a)?;
    if let Some(data) = capture_xmp(ctx, asset_id, prepared.xmp_packet.as_deref())? {
        seed_xmp(ctx, asset_id, &data)?;
    }
    let errors = write_derived(ctx, asset_id, file_size, mtime, prepared)?;
    Ok(Ingested::Added { errors })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::Cursor;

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
