use super::super::media_root::original_path;
use super::{bad, relative, text_path, Root, MAX_CHANGES};
use crate::{Context, Result};
use icatalog_catalog::{Asset, Folder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Request {
    Create {
        parent: i64,
        name: String,
    },
    Rename {
        folder: i64,
        name: String,
    },
    Move {
        parent: i64,
        assets: Vec<(i64, Option<String>)>,
    },
}

impl Request {
    pub(super) fn folder_id(&self) -> i64 {
        match self {
            Self::Create { parent, .. } | Self::Move { parent, .. } => *parent,
            Self::Rename { folder, .. } => *folder,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Changes {
    pub(super) folders: Vec<FolderChange>,
    pub(super) assets: Vec<AssetChange>,
    pub(super) entries: Vec<Paths>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Paths {
    pub(super) from: Option<PathBuf>,
    pub(super) to: PathBuf,
    pub(super) directory: bool,
    pub(super) expected_hash: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FolderChange {
    id: Option<i64>,
    parent: i64,
    old: Option<String>,
    new: String,
    name: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AssetChange {
    id: i64,
    uid: String,
    from_folder: i64,
    to_folder: i64,
    old: String,
    new: String,
}

pub(super) fn selected_folder(ctx: &Context, id: i64, source: i64) -> Result<Folder> {
    ctx.catalog()
        .folder(id)?
        .filter(|folder| folder.source_id == Some(source) && folder.path.is_some())
        .ok_or_else(|| {
            bad(format!(
                "folder {id} does not belong to this imported source"
            ))
        })
}

fn folder_path(folder: &Folder) -> Result<&str> {
    let value = folder
        .path
        .as_deref()
        .ok_or_else(|| bad("folder has no source path"))?;
    relative(value)?;
    Ok(value)
}

fn child_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

fn ensure_new_folder(
    ctx: &Context,
    root: &Root,
    source: i64,
    parent: i64,
    name: &str,
    path: &str,
) -> Result<()> {
    if ctx
        .catalog()
        .child_folder_name_conflicts(parent, source, name)?
        || !ctx.catalog().source_subtree(source, path, 1)?.is_empty()
    {
        return Err(bad(format!("the catalogue already has a folder at {path}")));
    }
    let destination = root.recorded.join(path);
    let destination = text_path(&destination)?;
    let occupied: bool = ctx
        .catalog()
        .connection()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM asset WHERE icatalog_name_eq(path, ?1))",
            [destination],
            |row| row.get(0),
        )
        .map_err(icatalog_catalog::CatalogError::from)?;
    if occupied {
        return Err(bad(format!("the catalogue already has an asset at {path}")));
    }
    let target_parent = std::fs::canonicalize(
        root.real
            .join(path)
            .parent()
            .ok_or_else(|| bad("folder has no parent"))?,
    )?;
    let mut after = None;
    loop {
        let candidates = ctx.catalog().asset_paths_named_after(name, after)?;
        if candidates.is_empty() {
            break;
        }
        for (id, candidate) in candidates {
            ctx.check_cancelled()?;
            after = Some(id);
            if Path::new(&candidate)
                .parent()
                .and_then(|parent| std::fs::canonicalize(parent).ok())
                .is_some_and(|parent| parent == target_parent)
            {
                return Err(bad(format!("the catalogue already has an asset at {path}")));
            }
        }
    }
    Ok(())
}

fn asset_change(
    ctx: &Context,
    root: &Root,
    asset: Asset,
    folder: &Folder,
    new_folder: i64,
    new: &Path,
) -> Result<AssetChange> {
    super::validate_name(&asset.name)?;
    let directory = root.recorded.join(folder_path(folder)?);
    let expected = directory.join(&asset.name);
    let dest: PathBuf = root
        .recorded
        .join(new)
        .join(&asset.name)
        .components()
        .collect();
    if Path::new(&asset.path) != expected || asset.folder_id != Some(folder.id) {
        return Err(bad(format!(
            "asset {} has an inconsistent folder path",
            asset.id
        )));
    }
    let new = text_path(&dest)?.to_owned();
    if asset.path == new
        || ctx.catalog().asset_path_conflicts(&asset.path, asset.id)?
        || ctx.catalog().asset_path_conflicts(&new, asset.id)?
        || ctx
            .catalog()
            .child_folder_name_conflicts(new_folder, root.source, &asset.name)?
        || (new_folder != folder.id
            && ctx
                .catalog()
                .asset_name_conflicts(new_folder, &asset.name, asset.id)?)
    {
        return Err(bad(format!(
            "asset location is unchanged or already catalogued: {new}"
        )));
    }
    Ok(AssetChange {
        id: asset.id,
        uid: asset.uid,
        from_folder: folder.id,
        to_folder: new_folder,
        old: asset.path,
        new,
    })
}

fn move_changes(
    ctx: &Context,
    root: &Root,
    parent: &Folder,
    ids: &[(i64, Option<String>)],
) -> Result<Changes> {
    let dest = Path::new(folder_path(parent)?);
    if ids.is_empty() || ids.len() > MAX_CHANGES as usize {
        return Err(bad("asset selection exceeds the file operation limit"));
    }
    let mut changes = Changes {
        folders: vec![],
        assets: vec![],
        entries: vec![],
    };
    let mut destinations = HashMap::new();
    for (id, uid) in ids {
        let asset = ctx
            .catalog()
            .asset(*id)?
            .filter(|asset| uid.as_ref().is_none_or(|uid| uid == &asset.uid))
            .ok_or_else(|| {
                bad(format!(
                    "asset {id} is no longer selected in this catalogue"
                ))
            })?;
        let folder = selected_folder(
            ctx,
            asset
                .folder_id
                .ok_or_else(|| bad("asset has no source folder"))?,
            root.source,
        )?;
        original_path(&asset)?;
        let source_path = Path::new(folder_path(&folder)?).join(&asset.name);
        let target = dest.join(&asset.name);
        // A batch must also fit filesystems that fold case or normalize names.
        let key: String = caseless::default_case_fold_str(&asset.name).nfd().collect();
        // Recovery can run after the original has already been moved.
        let original = match std::fs::canonicalize(root.real.join(&source_path)) {
            Ok(path) => Some(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if destinations.insert(key, (asset.id, original)).is_some() {
            return Err(bad(format!(
                "multiple selected files have destination {}",
                target.display()
            )));
        }
        changes.entries.push(Paths {
            from: Some(source_path),
            to: target,
            directory: false,
            expected_hash: Some(asset.content_hash.clone().ok_or_else(|| {
                bad(format!(
                    "asset {} has no stored hash; refresh it before moving",
                    asset.id
                ))
            })?),
        });
        changes
            .assets
            .push(asset_change(ctx, root, asset, &folder, parent.id, dest)?);
    }
    let target_parent = std::fs::canonicalize(root.real.join(dest))?;
    // A catalogue entry can reserve the destination even when its parent
    // was recorded through an alias and the original is currently missing.
    let mut statement = ctx
        .catalog()
        .connection()
        .prepare("SELECT id, path FROM asset")
        .map_err(icatalog_catalog::CatalogError::from)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(icatalog_catalog::CatalogError::from)?;
    for row in rows {
        ctx.check_cancelled()?;
        let (id, path) = row.map_err(icatalog_catalog::CatalogError::from)?;
        let path = Path::new(&path);
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let key: String = caseless::default_case_fold_str(name).nfd().collect();
        let Some((moving, original)) = destinations.get(&key) else {
            continue;
        };
        if !path.is_absolute() || *moving == id {
            continue;
        }
        if original.as_ref().is_some_and(|original| {
            std::fs::canonicalize(path).is_ok_and(|resolved| &resolved == original)
        }) {
            return Err(bad(format!(
                "original is also catalogued at {}",
                path.display()
            )));
        }
        if let Some(parent) = path.parent() {
            match std::fs::canonicalize(parent) {
                Ok(resolved) if resolved == target_parent => {
                    return Err(bad(format!(
                        "asset location is already catalogued: {}",
                        target_parent.join(name).display()
                    )));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(changes)
}

fn rename_changes(ctx: &Context, root: &Root, folder: &Folder, name: &str) -> Result<Changes> {
    let from = folder_path(folder)?;
    let parent = selected_folder(
        ctx,
        folder
            .parent_id
            .ok_or_else(|| bad("use Manage Sources for a source root"))?,
        root.source,
    )?;
    let parent_path = folder_path(&parent)?;
    if Path::new(from).parent() != Some(Path::new(parent_path)) {
        return Err(bad(
            "catalogue folder parent does not match its source path",
        ));
    }
    let to = child_path(parent_path, name);
    ensure_new_folder(ctx, root, root.source, parent.id, name, &to)?;
    let folders = ctx
        .catalog()
        .source_subtree(root.source, from, MAX_CHANGES + 1)?;
    let prefix = |relative: &str| -> Result<String> {
        let path: PathBuf = root.recorded.join(relative).components().collect();
        Ok(format!(
            "{}{sep}",
            text_path(&path)?,
            sep = std::path::MAIN_SEPARATOR
        ))
    };
    let old_prefix = prefix(from)?;
    let new_prefix = prefix(&to)?;
    let assets = ctx
        .catalog()
        .assets_below_directory(&old_prefix, MAX_CHANGES + 1)?;
    if !ctx
        .catalog()
        .assets_below_directory(&new_prefix, 1)?
        .is_empty()
    {
        return Err(bad("the destination already contains catalogue entries"));
    }
    if folders.len().saturating_add(assets.len()) > MAX_CHANGES as usize {
        return Err(bad("subtree exceeds the file operation limit"));
    }
    for asset in &assets {
        original_path(asset)?;
    }
    let affected: HashSet<_> = assets.iter().map(|asset| asset.id).collect();
    // Detached assets can have been recorded through another spelling of a
    // parent directory. Check both sides even when part of a path is missing.
    let origin = match std::fs::canonicalize(root.real.join(from)) {
        Ok(path) => Some(path),
        // On recovery the original directory can already be at its destination.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let destination = root.real.join(&to);
    let mut statement = ctx
        .catalog()
        .connection()
        .prepare("SELECT id, path FROM asset")
        .map_err(icatalog_catalog::CatalogError::from)?;
    let paths = statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(icatalog_catalog::CatalogError::from)?;
    for row in paths {
        ctx.check_cancelled()?;
        let (id, path) = row.map_err(icatalog_catalog::CatalogError::from)?;
        let path = Path::new(&path);
        if !path.is_absolute() {
            continue;
        }
        let mut ancestor = path;
        while let Some(parent) = ancestor.parent() {
            match std::fs::canonicalize(ancestor) {
                Ok(real) => {
                    if let Ok(suffix) = path.strip_prefix(ancestor) {
                        let resolved = real.join(suffix);
                        if super::protected_prefix(&resolved, &destination) {
                            return Err(bad("the destination already contains catalogue entries"));
                        }
                        if origin
                            .as_ref()
                            .is_some_and(|origin| resolved.starts_with(origin))
                            && !affected.contains(&id)
                        {
                            return Err(bad(
                                "subtree contains an asset owned outside this folder tree",
                            ));
                        }
                    }
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            ancestor = parent;
        }
    }
    let by_id: HashMap<_, _> = folders.iter().map(|folder| (folder.id, folder)).collect();
    let mut changes = Changes {
        folders: Vec::with_capacity(folders.len()),
        assets: Vec::with_capacity(assets.len()),
        entries: vec![Paths {
            from: Some(from.into()),
            to: PathBuf::from(&to),
            directory: true,
            expected_hash: None,
        }],
    };
    for child in &folders {
        let old = folder_path(child)?;
        let (parent_id, new_path, name) = if child.id == folder.id {
            (parent.id, to.clone(), name.to_owned())
        } else {
            let parent = child
                .parent_id
                .and_then(|id| by_id.get(&id))
                .ok_or_else(|| bad("subtree has an inconsistent parent"))?;
            if Path::new(old).parent() != Some(Path::new(folder_path(parent)?)) {
                return Err(bad("subtree has an inconsistent folder path"));
            }
            let suffix = old
                .strip_prefix(from)
                .ok_or_else(|| bad("invalid subtree path"))?;
            (parent.id, format!("{to}{suffix}"), child.name.clone())
        };
        changes.folders.push(FolderChange {
            id: Some(child.id),
            parent: parent_id,
            old: Some(old.into()),
            new: new_path,
            name,
        });
    }
    for asset in assets {
        let folder = asset
            .folder_id
            .and_then(|id| by_id.get(&id))
            .ok_or_else(|| bad("subtree contains an asset owned outside this folder tree"))?;
        let suffix = folder_path(folder)?
            .strip_prefix(from)
            .ok_or_else(|| bad("invalid asset path"))?;
        changes.assets.push(asset_change(
            ctx,
            root,
            asset,
            folder,
            folder.id,
            Path::new(&format!("{to}{suffix}")),
        )?);
    }
    // All assets assigned to these folders must be represented by the path scan.
    let count = ctx
        .catalog()
        .source_subtree_asset_count(root.source, from)?;
    if count != changes.assets.len() as u64 {
        return Err(bad("subtree contains inconsistent catalogue asset paths"));
    }
    Ok(changes)
}

pub(super) fn build(ctx: &Context, root: &Root, request: &Request) -> Result<Changes> {
    let folder = selected_folder(ctx, request.folder_id(), root.source)?;
    match request {
        Request::Create { name, .. } => {
            super::validate_name(name)?;
            let new = child_path(folder_path(&folder)?, name);
            ensure_new_folder(ctx, root, root.source, folder.id, name, &new)?;
            Ok(Changes {
                entries: vec![Paths {
                    from: None,
                    to: PathBuf::from(&new),
                    directory: true,
                    expected_hash: None,
                }],
                folders: vec![FolderChange {
                    id: None,
                    parent: folder.id,
                    old: None,
                    new,
                    name: name.clone(),
                }],
                assets: vec![],
            })
        }
        Request::Rename { name, .. } => {
            super::validate_name(name)?;
            rename_changes(ctx, root, &folder, name)
        }
        Request::Move { assets, .. } => move_changes(ctx, root, &folder, assets),
    }
}

impl Changes {
    pub(super) fn applied(&self, ctx: &Context, source: i64) -> Result<bool> {
        for change in &self.folders {
            let folder = ctx.catalog().folder_by_source_path(source, &change.new)?;
            if !folder.is_some_and(|row| {
                change.id.is_none_or(|id| row.id == id)
                    && row.name == change.name
                    && row.parent_id == Some(change.parent)
            }) {
                return Ok(false);
            }
        }
        for change in &self.assets {
            if !ctx.catalog().asset(change.id)?.is_some_and(|asset| {
                asset.uid == change.uid
                    && asset.path == change.new
                    && asset.folder_id == Some(change.to_folder)
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn apply(&self, ctx: &Context, source: i64) -> Result<()> {
        let catalog = ctx.catalog();
        for change in &self.folders {
            if let Some(id) = change.id {
                catalog.relocate_folder(id, &change.new, &change.name)?;
            } else {
                catalog.insert_folder_at(
                    Some(change.parent),
                    Some(source),
                    &change.name,
                    Some(&change.new),
                )?;
            }
        }
        for change in &self.assets {
            catalog.relocate_asset(change.id, change.to_folder, &change.new)?;
        }
        Ok(())
    }
}
