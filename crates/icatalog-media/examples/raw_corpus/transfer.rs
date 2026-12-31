use crate::corpus::{Result, Sample};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MIRROR: &str =
    "https://github.com/tellodaniel/revelraw-sample-raw-files/releases/download/v1";
const SDCB: &str = "https://raw.githubusercontent.com/sdcb/Sdcb.LibRaw.TestData/3126723f0f79aa9dd7333fe0a46503d36ada78cf/files";
const INDEX_LIMIT: u64 = 8 * 1024 * 1024;

pub struct Source<'a> {
    archive: &'a str,
    index: Option<String>,
}

impl<'a> Source<'a> {
    pub fn new(archive: &'a str) -> Self {
        Self {
            archive,
            index: None,
        }
    }

    pub fn fetch(&mut self, sample: &Sample, dir: &Path, rsync: bool) -> Result<PathBuf> {
        if !rsync {
            let dest = dir.join("download");
            let url = match &sample.sdcb_file {
                Some(file) => format!("{SDCB}/{file}"),
                None => format!("{MIRROR}/{}", sample.file),
            };
            let status = Command::new("curl")
                .args([
                    "-q",
                    "--fail",
                    "--silent",
                    "--show-error",
                    "--location",
                    "--proto",
                    "=https",
                    "--connect-timeout",
                    "15",
                    "--max-time",
                    "300",
                    "--max-filesize",
                    &sample.bytes.to_string(),
                    "--output",
                ])
                .arg(&dest)
                .arg(url)
                .status()
                .map_err(|e| format!("cannot start curl: {e}"))?;
            if !status.success() {
                return Err(format!("curl failed for {} ({status})", sample.file).into());
            }
            return Ok(dest);
        }
        if self.index.is_none() {
            let path = copy_one(self.archive, "filelist.sha256", dir, INDEX_LIMIT)?;
            let mut text = String::new();
            File::open(path)?
                .take(INDEX_LIMIT + 1)
                .read_to_string(&mut text)?;
            if text.len() as u64 > INDEX_LIMIT {
                return Err("oversized raw.pixls.us index".into());
            }
            self.index = Some(text);
        }
        let index = self.index.as_deref().ok_or("missing RAW index")?;
        let remote = find_path(index, &sample.sha256)?;
        copy_one(self.archive, remote, dir, sample.bytes)
    }
}

// The mirror renames files. Match the original by pinned content, never by a guessed path.
pub fn find_path<'a>(index: &'a str, hash: &str) -> Result<&'a str> {
    for line in index.lines() {
        if let Some(rest) = line.strip_prefix(hash) {
            let Some(name) = rest.strip_prefix(" *").or_else(|| rest.strip_prefix("  ")) else {
                continue;
            };
            let path = name.strip_prefix("./").unwrap_or(name);
            if path.split('/').any(|part| matches!(part, "" | "." | ".."))
                || path.contains(['\\', ':'])
                || path.chars().any(char::is_control)
            {
                return Err("invalid raw.pixls.us path".into());
            }
            return Ok(path);
        }
    }
    Err(format!("no raw.pixls.us entry for {hash}, try fetching without --rsync").into())
}

fn copy_one(root: &str, name: &str, dir: &Path, limit: u64) -> Result<PathBuf> {
    let mut command = Command::new("rsync");
    if root.starts_with("rsync://") {
        command.args(["--timeout=60", "--contimeout=15"]);
    }
    let mut child = command
        .args(["-L", "--no-relative", "--files-from=-"])
        .arg(format!("--max-size={limit}"))
        .arg(root)
        .arg(dir)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start rsync: {e}"))?;
    let write = child
        .stdin
        .take()
        .ok_or("missing rsync input")
        .and_then(|mut input| {
            writeln!(input, "{name}").map_err(|_| "could not send rsync file list")
        });
    let status = child.wait()?;
    write?;
    if !status.success() {
        return Err(format!("rsync failed for {name} ({status})").into());
    }
    let dest = dir.join(Path::new(name).file_name().ok_or("missing filename")?);
    let info = dest
        .symlink_metadata()
        .map_err(|e| format!("missing rsync output for {name}: {e}"))?;
    if !info.is_file() || info.len() > limit {
        return Err("invalid rsync output".into());
    }
    Ok(dest)
}
