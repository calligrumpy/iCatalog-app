//! Exercise the release scripts against executable fixtures, then inspect and run
//! their extracted output. Linux package installation is tested in distro containers.
#![cfg(test)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn assert_notice_bundle(destination: &std::path::Path) {
    fn compare(source: &std::path::Path, destination: &std::path::Path) {
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let output = destination.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                compare(&entry.path(), &output);
            } else {
                assert_eq!(
                    std::fs::read(entry.path()).unwrap(),
                    std::fs::read(&output).unwrap(),
                    "{}",
                    output.display()
                );
            }
        }
    }
    for bundle in ["craft-libs", "ui-fonts"] {
        compare(
            &root().join("licenses").join(bundle),
            &destination.join(bundle),
        );
    }
}

#[cfg(unix)]
#[test]
fn notice_packaging_requires_the_bundle_only_for_craft_sources() {
    let scratch = tempfile::tempdir().unwrap();
    let destination = scratch.path().join("output with spaces");
    let run = || {
        Command::new("bash")
            .arg(root().join("packaging/copy-notices.sh"))
            .arg(&destination)
            .current_dir(scratch.path())
            .output()
            .unwrap()
    };
    std::fs::write(scratch.path().join("Cargo.lock"), "version = 4\n").unwrap();
    success(run());
    assert!(!destination.exists());
    std::fs::write(scratch.path().join("Cargo.lock"), "name = \"craft-raw\"\n").unwrap();
    assert!(!run().status.success());
    std::fs::create_dir_all(scratch.path().join("licenses/craft-libs")).unwrap();
    assert!(
        !run().status.success(),
        "an incomplete notice bundle must fail"
    );
}

#[cfg(unix)]
#[test]
fn ui_font_notices_are_required_complete_and_copied_byte_exactly() {
    let scratch = tempfile::tempdir().unwrap();
    let destination = scratch.path().join("output with spaces");
    let run = || {
        Command::new("bash")
            .arg(root().join("packaging/copy-notices.sh"))
            .arg(&destination)
            .current_dir(scratch.path())
            .output()
            .unwrap()
    };
    // Old releases with neither Craft nor bundled UI fonts still package.
    std::fs::write(scratch.path().join("Cargo.lock"), "version = 4\n").unwrap();
    success(run());
    assert!(!destination.exists());
    std::fs::create_dir_all(scratch.path().join("crates/icatalog-ui/assets/fonts")).unwrap();
    assert!(!run().status.success(), "font assets require their notices");
    let source = scratch.path().join("licenses/ui-fonts");
    std::fs::create_dir_all(&source).unwrap();
    for name in ["README.md", "OFL-Inter.txt", "OFL-JetBrainsMono.txt"] {
        assert!(!run().status.success(), "missing {name} must fail");
        std::fs::write(source.join(name), "").unwrap();
        assert!(!run().status.success(), "empty {name} must fail");
        std::fs::write(source.join(name), format!("Notice fixture for {name}\n")).unwrap();
    }
    success(run());
    for entry in std::fs::read_dir(&source).unwrap() {
        let entry = entry.unwrap();
        assert_eq!(
            std::fs::read(entry.path()).unwrap(),
            std::fs::read(destination.join("ui-fonts").join(entry.file_name())).unwrap()
        );
    }
}

#[test]
fn linux_desktop_associates_only_icatalog_files() {
    let desktop = std::fs::read_to_string(root().join("packaging/icatalog.desktop")).unwrap();
    let mime = std::fs::read_to_string(root().join("packaging/icatalog-mime.xml")).unwrap();
    assert!(desktop.contains("Exec=icatalog-ui %f"));
    assert!(desktop.contains("MimeType=application/x-icatalog;"));
    assert!(mime.contains("type=\"application/x-icatalog\""));
    assert!(mime.contains("pattern=\"*.icatalog\""));
    assert!(!mime.contains("*.sqlite"));
}

fn success(output: Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn release_tags_must_match_the_binary_versions() {
    let version = env!("CARGO_PKG_VERSION");
    for tag in [version.to_owned(), format!("v{version}")] {
        let output = Command::new("bash")
            .current_dir(root())
            .args(["packaging/version.sh", &tag])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), version);
        success(output);
    }
    for tag in ["v999.0.0", "", "v0.1.0/../../other", "$(echo injected)"] {
        let output = Command::new("bash")
            .current_dir(root())
            .args(["packaging/version.sh", tag])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Release tag must"));
    }
}

#[cfg(unix)]
#[test]
fn release_upload_requires_draft_and_explicit_recovery_for_replacement() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::tempdir().unwrap();
    let bin = scratch.path().join("bin");
    let assets = scratch.path().join("assets");
    std::fs::create_dir(&bin).unwrap();
    std::fs::create_dir(&assets).unwrap();
    for name in [
        "icatalog-1.0.0-windows-x64.zip",
        "icatalog-1.0.0-windows-x64.msi",
        "icatalog-1.0.0-windows-arm64.zip",
        "icatalog-1.0.0-windows-arm64.msi",
        "icatalog-1.0.0-macos-arm64.tar.gz",
        "icatalog-1.0.0-linux-amd64.deb",
        "icatalog-1.0.0-linux-x86_64.rpm",
        "icatalog-1.0.0-linux-x86_64.pkg.tar.zst",
        "icatalog-1.0.0-x86_64-unknown-linux-musl.tar.gz",
        "icatalog-1.0.0-aarch64-unknown-linux-musl.tar.gz",
    ] {
        std::fs::write(assets.join(name), "fixture").unwrap();
    }
    let gh = bin.join("gh");
    std::fs::write(&gh, "#!/bin/sh\nif [ \"$2\" = view ]; then printf '%s\\n' \"$DRAFT\"; else printf '%s\\n' \"$*\" > \"$CALL_LOG\"; fi\n").unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sha = bin.join("sha256sum");
    std::fs::write(&sha, "#!/bin/sh\nprintf 'fixture checksum\\n'\n").unwrap();
    std::fs::set_permissions(&sha, std::fs::Permissions::from_mode(0o755)).unwrap();
    let log = scratch.path().join("call");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let run = |draft: &str, recovery: &str| {
        Command::new("bash")
            .arg(root().join("packaging/upload-release.sh"))
            .args(["v1.0.0", recovery])
            .arg(&assets)
            .env("PATH", &path)
            .env("DRAFT", draft)
            .env("CALL_LOG", &log)
            .output()
            .unwrap()
    };
    assert!(!run("false", "false").status.success());
    assert!(!log.exists());
    success(run("true", "false"));
    assert!(!std::fs::read_to_string(&log).unwrap().contains("--clobber"));
    std::fs::remove_file(assets.join("SHA256SUMS")).unwrap();
    success(run("false", "true"));
    assert!(std::fs::read_to_string(&log).unwrap().contains("--clobber"));
}

#[cfg(unix)]
#[test]
fn unix_packaging_rejects_unsupported_targets_and_missing_binaries() {
    let scratch = tempfile::tempdir().unwrap();
    for target in [
        "x86_64-apple-darwin",
        "../../outside",
        "aarch64-apple-darwin",
        "x86_64-unknown-linux-gnu",
        "x86_64-unknown-linux-musl",
        "aarch64-unknown-linux-musl",
    ] {
        let output = Command::new("bash")
            .current_dir(root())
            .args(["packaging/package-unix.sh", target])
            .env("ICATALOG_RELEASE_BINARY_DIR", scratch.path())
            .env("ICATALOG_RELEASE_OUTPUT_DIR", scratch.path().join("output"))
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!scratch.path().join("output").exists());
    }
}

#[cfg(unix)]
fn package_unix(target: &str) -> Command {
    let mut package = Command::new("bash");
    package
        .args(["packaging/package-unix.sh", target])
        // Exercise the real gzip archive format at the fastest level with
        // either BSD tar's built-in writer or GNU tar's gzip subprocess.
        .env("TAR_WRITER_OPTIONS", "gzip:compression-level=1")
        .env("GZIP", "-1");
    package
}

#[cfg(unix)]
#[test]
fn nas_archives_contain_an_executable_cli_and_notices_for_each_target() {
    let scratch = tempfile::tempdir().unwrap();
    let binaries = scratch.path().join("CLI fixture with spaces");
    let assets = scratch.path().join("assets with spaces");
    std::fs::create_dir_all(&binaries).unwrap();
    // This exercises archive layout/permissions on every Unix host. Actual Linux
    // architecture/static linkage is checked separately, against the built ELF.
    std::fs::copy(env!("CARGO_BIN_EXE_icatalog"), binaries.join("icatalog")).unwrap();
    for target in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        success(
            package_unix(target)
                .current_dir(root())
                .env("ICATALOG_RELEASE_BINARY_DIR", &binaries)
                .env("ICATALOG_RELEASE_OUTPUT_DIR", &assets)
                .output()
                .unwrap(),
        );
        let archive = assets.join(format!(
            "icatalog-{}-{target}.tar.gz",
            env!("CARGO_PKG_VERSION")
        ));
        let listing = Command::new("tar")
            .arg("-tzf")
            .arg(&archive)
            .output()
            .unwrap();
        let names = String::from_utf8_lossy(&listing.stdout);
        assert!(names.lines().any(|name| name == "icatalog"));
        assert!(names
            .lines()
            .all(|name| name == "icatalog" || name.starts_with("licenses/")));
        success(listing);
        let extracted = scratch.path().join(target);
        std::fs::create_dir(&extracted).unwrap();
        success(
            Command::new("tar")
                .arg("-xzf")
                .arg(&archive)
                .arg("-C")
                .arg(&extracted)
                .output()
                .unwrap(),
        );
        let cli = extracted.join("icatalog");
        assert_notice_bundle(&extracted.join("licenses"));
        success(Command::new(&cli).arg("--version").output().unwrap());
        let catalogue = extracted.join("smoke.sqlite");
        success(
            Command::new(&cli)
                .arg("init")
                .arg(&catalogue)
                .output()
                .unwrap(),
        );
        success(
            Command::new(&cli)
                .arg("open")
                .arg(&catalogue)
                .output()
                .unwrap(),
        );
    }
}

#[cfg(unix)]
#[test]
fn nas_build_refuses_bad_actions_and_targets_before_invoking_cargo() {
    for (action, target) in [
        ("build", ""),
        ("build", "x86_64-unknown-linux-gnu"),
        ("build", "../../outside"),
        ("clean", "x86_64-unknown-linux-musl"),
    ] {
        let output = Command::new("bash")
            .current_dir(root())
            .args(["packaging/build-nas.sh", action, target])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Usage:"));
    }
}

#[cfg(unix)]
#[test]
fn nas_build_refuses_a_non_native_target() {
    let target = if cfg!(target_arch = "aarch64") {
        "x86_64-unknown-linux-musl"
    } else {
        "aarch64-unknown-linux-musl"
    };
    let output = Command::new("bash")
        .current_dir(root())
        .args(["packaging/build-nas.sh", "build", target])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("native Linux"));
}

#[cfg(target_os = "linux")]
#[test]
fn static_elf_check_accepts_static_and_rejects_dynamic_wrong_arch_and_corruption() {
    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("fixture.rs");
    std::fs::write(&source, "fn main() {}\n").unwrap();
    let static_binary = scratch.path().join("static executable");
    let dynamic_binary = scratch.path().join("dynamic executable");
    for (binary, linkage) in [
        (&static_binary, "target-feature=+crt-static"),
        (&dynamic_binary, "target-feature=-crt-static"),
    ] {
        success(
            Command::new("rustc")
                .args(["-C", linkage])
                .arg(&source)
                .arg("-o")
                .arg(binary)
                .output()
                .unwrap(),
        );
    }
    let (target, wrong_target) = if cfg!(target_arch = "aarch64") {
        ("aarch64-unknown-linux-musl", "x86_64-unknown-linux-musl")
    } else {
        ("x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl")
    };
    for (target, binary, valid) in [
        (target, &static_binary, true),
        (target, &dynamic_binary, false),
        (wrong_target, &static_binary, false),
        ("../../outside", &static_binary, false),
    ] {
        let output = Command::new("bash")
            .current_dir(root())
            .arg("packaging/check-static-elf.sh")
            .arg(target)
            .arg(binary)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            valid,
            "{target} {binary:?}: {output:?}"
        );
    }
    std::fs::write(&static_binary, b"\x7fELF truncated").unwrap();
    assert!(!Command::new("bash")
        .current_dir(root())
        .arg("packaging/check-static-elf.sh")
        .arg(target)
        .arg(&static_binary)
        .output()
        .unwrap()
        .status
        .success());
}

#[cfg(unix)]
#[test]
fn arch_package_metadata_rejects_spaced_dependencies_and_missing_glibc() {
    let scratch = tempfile::tempdir().unwrap();
    let archive = scratch.path().join("package.tar.gz");
    for (dependencies, valid) in [
        ("depend = glibc>=2.35\ndepend = gcc-libs\n", true),
        ("depend = glibc >= 2.35\ndepend = gcc-libs\n", false),
        ("depend = glibc>=2.35\ndepend = libx11 >= 1\n", false),
        ("depend = gcc-libs\n", false),
    ] {
        std::fs::write(
            scratch.path().join(".PKGINFO"),
            format!("pkgname = icatalog\narch = x86_64\n{dependencies}"),
        )
        .unwrap();
        success(
            Command::new("tar")
                .arg("-czf")
                .arg(&archive)
                .arg("-C")
                .arg(scratch.path())
                .arg(".PKGINFO")
                .env("COPYFILE_DISABLE", "1")
                .output()
                .unwrap(),
        );
        let output = Command::new("bash")
            .current_dir(root())
            .arg("packaging/check-arch-package.sh")
            .arg(&archive)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            valid,
            "{dependencies}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn desktop_archive_contains_both_executables_and_a_working_cli() {
    let scratch = tempfile::tempdir().unwrap();
    let binaries = scratch.path().join("binaries with spaces");
    let assets = scratch.path().join("assets with spaces");
    let extracted = scratch.path().join("extracted");
    std::fs::create_dir_all(&binaries).unwrap();
    std::fs::create_dir_all(&extracted).unwrap();
    // The small native test executable stands in for the GUI during packaging
    // and signing. The extracted CLI exercises real catalogue operations.
    let suffix = std::env::consts::EXE_SUFFIX;
    std::fs::copy(
        env!("CARGO_BIN_EXE_icatalog"),
        binaries.join(format!("icatalog{suffix}")),
    )
    .unwrap();
    std::fs::copy(
        std::env::current_exe().unwrap(),
        binaries.join(format!("icatalog-ui{suffix}")),
    )
    .unwrap();

    #[cfg(target_os = "macos")]
    let (mut package, archive, cli, ui) = {
        (
            package_unix("aarch64-apple-darwin"),
            assets.join(format!(
                "icatalog-{}-macos-arm64.tar.gz",
                env!("CARGO_PKG_VERSION")
            )),
            extracted.join("icatalog"),
            extracted.join("iCatalog.app/Contents/MacOS/icatalog-ui"),
        )
    };
    #[cfg(windows)]
    let (mut package, archive, cli, ui) = {
        let (target, arch) = if cfg!(target_arch = "aarch64") {
            ("aarch64-pc-windows-msvc", "arm64")
        } else {
            ("x86_64-pc-windows-msvc", "x64")
        };
        let mut package = Command::new("pwsh");
        package.args([
            "-NoProfile",
            "-File",
            "packaging/package-windows.ps1",
            "-Target",
            target,
        ]);
        (
            package,
            assets.join(format!(
                "icatalog-{}-windows-{arch}.zip",
                env!("CARGO_PKG_VERSION")
            )),
            extracted.join("icatalog.exe"),
            extracted.join("icatalog-ui.exe"),
        )
    };
    success(
        package
            .current_dir(root())
            .env("ICATALOG_RELEASE_BINARY_DIR", &binaries)
            .env("ICATALOG_RELEASE_OUTPUT_DIR", &assets)
            .output()
            .unwrap(),
    );
    assert!(archive.is_file());
    #[cfg(target_os = "macos")]
    {
        let listing = Command::new("tar")
            .arg("-tzf")
            .arg(&archive)
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&listing.stdout)
            .lines()
            .any(|name| name.split('/').any(|part| part.starts_with("._"))));
        success(listing);
        success(
            Command::new("tar")
                .arg("-xzf")
                .arg(&archive)
                .arg("-C")
                .arg(&extracted)
                .output()
                .unwrap(),
        );
        let plist =
            std::fs::read_to_string(extracted.join("iCatalog.app/Contents/Info.plist")).unwrap();
        assert!(plist.contains("<string>iCatalog</string>"));
        assert!(plist.contains("<string>org.icatalog.catalogue</string>"));
        assert!(plist.contains("<string>icatalog</string>"));
        assert!(!plist.contains("<string>sqlite</string>"));
        let role = Command::new("plutil")
            .args([
                "-extract",
                "CFBundleDocumentTypes.0.CFBundleTypeRole",
                "raw",
                "--",
            ])
            .arg(extracted.join("iCatalog.app/Contents/Info.plist"))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&role.stdout).trim(), "Editor");
        success(role);
        success(
            Command::new("codesign")
                .args(["--verify", "--strict"])
                .arg(extracted.join("iCatalog.app"))
                .output()
                .unwrap(),
        );
        assert_notice_bundle(&extracted.join("iCatalog.app/Contents/Resources/licenses"));
    }
    #[cfg(windows)]
    {
        success(
            Command::new("pwsh")
                .args([
                    "-NoProfile",
                    "-Command",
                    "Expand-Archive -LiteralPath $env:ARCHIVE -DestinationPath $env:EXTRACTED",
                ])
                .env("ARCHIVE", &archive)
                .env("EXTRACTED", &extracted)
                .output()
                .unwrap(),
        );
        assert!(extracted.join("associate.ps1").is_file());
        assert!(extracted.join("README.txt").is_file());
    }
    assert!(ui.is_file());
    assert_notice_bundle(&extracted.join("licenses"));
    success(Command::new(&cli).arg("--version").output().unwrap());
    let catalogue = scratch.path().join("smoke.sqlite");
    success(
        Command::new(&cli)
            .arg("init")
            .arg(&catalogue)
            .output()
            .unwrap(),
    );
    success(
        Command::new(&cli)
            .arg("open")
            .arg(catalogue)
            .output()
            .unwrap(),
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_document_claim_requires_finder_capable_app_source() {
    let scratch = tempfile::tempdir().unwrap();
    let old_manifest = scratch.path().join("old-ui.toml");
    std::fs::write(&old_manifest, "[package]\nname = \"icatalog-ui\"\n").unwrap();
    let old = Command::new("bash")
        .arg("packaging/macos-document-types.sh")
        .arg(&old_manifest)
        .current_dir(root())
        .output()
        .unwrap();
    assert!(old.stdout.is_empty());
    success(old);
    let current = Command::new("bash")
        .arg("packaging/macos-document-types.sh")
        .arg("crates/icatalog-ui/Cargo.toml")
        .current_dir(root())
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&current.stdout).contains("CFBundleDocumentTypes"));
    success(current);
}
