//! The `icatalog` command-line interface: a thin wrapper that dispatches
//! commands by id, from the engine registry and the sync registry.

mod args;

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    match std::panic::catch_unwind(|| {
        let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
        run(&raw)
    }) {
        Ok(code) => code,
        Err(_) => {
            eprintln!(
                "icatalog: internal error (panic caught); reopen the catalogue to check its state"
            );
            ExitCode::from(70)
        }
    }
}

fn run(raw: &[OsString]) -> ExitCode {
    let (protect_originals, raw) = match raw.split_first() {
        Some((flag, rest)) if flag == "--read-only-media" => (true, rest),
        _ => (false, raw),
    };
    let Some(first) = raw.first() else {
        println!("{}", help_text());
        return ExitCode::SUCCESS;
    };
    let Some(cmd) = first.to_str() else {
        eprintln!("icatalog: command name must be valid UTF-8");
        return ExitCode::from(2);
    };
    match cmd {
        "help" | "--help" | "-h" => {
            println!("{}", help_text());
            ExitCode::SUCCESS
        }
        "--version" | "-V" => {
            println!("icatalog {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "commands" => {
            for c in all_commands() {
                println!("{}  {}", c.id(), c.label());
            }
            ExitCode::SUCCESS
        }
        "check-updates" => {
            if raw.len() != 1 {
                eprintln!("icatalog: check-updates takes no arguments");
                return ExitCode::from(2);
            }
            let result = icatalog_engine::Context::open_in_memory().and_then(|mut ctx| {
                let mut params = icatalog_engine::Params::new();
                params.set("version", env!("CARGO_PKG_VERSION"));
                dispatch_any(&mut ctx, "check-updates", &params)
            });
            match result {
                Ok(outcome) => {
                    println!("{}", outcome.render());
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("icatalog: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => dispatch_cli(cmd, raw.get(1..).unwrap_or(&[]), protect_originals),
    }
}

/// The engine registry plus the sync registry (`icatalog-sync` is L3, above the
/// engine, so it cannot join the engine's `ALL`; the L4 shells merge them).
fn all_commands() -> Vec<&'static dyn icatalog_engine::Command> {
    let mut v: Vec<&'static dyn icatalog_engine::Command> = icatalog_engine::commands().to_vec();
    v.extend(icatalog_sync::commands().iter().copied());
    v
}

fn is_known(cmd: &str) -> bool {
    icatalog_engine::find_command(cmd).is_some() || icatalog_sync::find_command(cmd).is_some()
}

fn dispatch_any(
    ctx: &mut icatalog_engine::Context,
    id: &str,
    params: &icatalog_engine::Params,
) -> icatalog_engine::Result<icatalog_engine::Outcome> {
    if icatalog_engine::find_command(id).is_some() {
        icatalog_engine::dispatch_guarded(ctx, id, params)
    } else {
        icatalog_sync::dispatch_guarded(ctx, id, params)
    }
}

fn dispatch_cli(cmd: &str, rest: &[OsString], protect_originals: bool) -> ExitCode {
    if !is_known(cmd) {
        eprintln!("unknown command '{cmd}'");
        eprintln!("{}", help_text());
        return ExitCode::from(2);
    }
    let inv = match args::parse(cmd, rest) {
        Ok(i) => i,
        Err(msg) => {
            eprintln!("icatalog: {msg}\n");
            eprintln!("{}", help_text());
            return ExitCode::from(2);
        }
    };
    let protect_originals = match icatalog_engine::media_protection_from_env() {
        Ok(environment_protection) => protect_originals || environment_protection,
        Err(error) => {
            eprintln!("icatalog: {error}");
            return ExitCode::from(2);
        }
    };
    let session = match inv.command.as_str() {
        "clone" => icatalog_engine::Context::for_destination(&inv.catalogue),
        "init" => icatalog_engine::Context::open(&inv.catalogue),
        "sync-check" | "preview" | "original" => {
            icatalog_engine::Context::open_read_only(&inv.catalogue)
        }
        "semantic" if inv.params.get("action") == Some("search") => {
            icatalog_engine::Context::open_read_only(&inv.catalogue)
        }
        "describe" if inv.params.get("action") == Some("show") => {
            icatalog_engine::Context::open_read_only(&inv.catalogue)
        }
        "sync-resolve" if matches!(inv.params.get("action"), Some("list" | "show")) => {
            icatalog_engine::Context::open_read_only(&inv.catalogue)
        }
        "collection" if inv.params.get("action") == Some("preview-smart") => {
            icatalog_engine::Context::open_read_only(&inv.catalogue)
        }
        "folder" if matches!(inv.params.get("action"), Some("list" | "pending")) => {
            icatalog_engine::Context::open_read_only(&inv.catalogue)
        }
        "source"
            if matches!(inv.params.get("action"), Some("list" | "show"))
                || (matches!(inv.params.get("action"), Some("relink" | "forget"))
                    && inv.params.get("confirm").is_none()) =>
        {
            icatalog_engine::Context::open_read_only(&inv.catalogue)
        }
        "previews" if inv.params.get("expected-catalogue-id").is_some() => {
            icatalog_engine::Context::open_current(&inv.catalogue)
        }
        _ => icatalog_engine::Context::open_existing(&inv.catalogue),
    };
    let mut ctx = match session {
        Ok(c) => c,
        Err(e) => {
            if inv.catalogue.to_str().is_none() {
                eprintln!(
                    "icatalog: could not open catalogue path containing non-UTF-8 bytes: {e}"
                );
            } else {
                eprintln!("icatalog: {e}");
            }
            return ExitCode::FAILURE;
        }
    };
    ctx.set_media_read_only(protect_originals);
    if let Some(label) = match (cmd, inv.params.get("action")) {
        ("describe", Some("generate")) => Some("Descriptions"),
        ("semantic", Some("index")) => Some("SigLIP 2"),
        _ => None,
    } {
        ctx.set_scan_progress_sink(Some(std::sync::Arc::new(move |progress| {
            if let Some(total) = progress.total {
                eprintln!("{label} {}/{total}", progress.completed);
            }
        })));
    }
    match dispatch_any(&mut ctx, &inv.command, &inv.params) {
        Ok(o) => {
            println!("{}", o.render());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("icatalog: {e}");
            ExitCode::FAILURE
        }
    }
}

fn help_text() -> String {
    let mut out =
        String::from("Usage: icatalog [--read-only-media] <command> <catalogue> [options]\n\n");
    out.push_str("Commands:\n");
    for c in all_commands() {
        if c.id() == "check-updates" {
            out.push_str(
                "  check-updates  check for a newer iCatalog release (no catalogue required)\n",
            );
            continue;
        }
        out.push_str(&format!("  {}  {}\n", c.id(), c.label()));
        for p in c.params() {
            let req = if p.required { " (required)" } else { "" };
            let shown = if p.positional {
                format!("<{}>", p.name)
            } else if args::is_flag(c.id(), p.name) {
                format!("--{}", p.name)
            } else {
                format!("--{} <value>", p.name)
            };
            out.push_str(&format!("      {shown}{req}  {}\n", p.doc));
        }
    }
    out.push_str("\nGlobal:\n");
    out.push_str(
        "  --read-only-media  protect original files and folders while allowing catalogue edits\n",
    );
    out.push_str("                    also enabled by ICATALOG_READ_ONLY_MEDIA=true\n");
    out.push_str("  --help      show this help\n");
    out.push_str("  --version   show the version\n");
    out.push_str("  commands    list registered commands\n");
    out
}
