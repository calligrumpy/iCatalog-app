//! Opt-in developer corpus. Only the fetch subcommand can use the network.
mod corpus;
mod transfer;

use std::{env, path::Path};

fn main() -> corpus::Result<()> {
    let args = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().map_err(|_| "expected UTF-8 arguments"))
        .collect::<Result<Vec<_>, _>>()?;
    let root = Path::new("target");
    std::fs::create_dir_all(root)?;
    corpus::check_directory(root)?;
    let mut source = transfer::Source::new("rsync://raw.pixls.us/data/");
    corpus::run(
        &root.join("raw-samples"),
        corpus::MANIFEST,
        &args,
        |case, dir, rsync| source.fetch(case, dir, rsync),
    )
}
