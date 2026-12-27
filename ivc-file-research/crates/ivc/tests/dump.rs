#![cfg(all(test, unix))]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

#[test]
fn dump_handles_non_utf8_arguments_and_continues_after_read_errors() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let missing = dir.join(OsStr::from_bytes(b"missing-\xff.ivc"));
    let decoy = dir.join("missing-\u{fffd}.ivc");
    let good = dir.join("good.ivc");
    let empty = b"\0\0\0\x00025iTOTL\0\0\0\x00025i\0\0\0\x08";
    std::fs::write(&decoy, empty).unwrap();
    std::fs::write(&good, empty).unwrap();

    // Cargo exposes CARGO_BIN_EXE_* only for binaries. Exercise the example's
    // actual argument iterator in a child process with an isolated build.
    let output = Command::new(env!("CARGO"))
        .args([
            "run",
            "--locked",
            "--offline",
            "--quiet",
            "--example",
            "dump",
            "--",
        ])
        .env("CARGO_TARGET_DIR", dir.join("example"))
        .arg(missing)
        .arg(good)
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(
        errors.contains("cannot read") && errors.contains("missing-"),
        "{errors}"
    );
    assert!(!errors.contains("panicked") && !errors.contains("truncated"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("good.ivc: items=0 trailer=8"), "{stdout}");
    assert!(!stdout.contains("missing-"));
}
