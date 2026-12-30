//! Exercise the release scripts against executable fixtures, then inspect and run
//! their extracted output. Linux package installation is tested in distro containers.
#![cfg(test)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn hosted_checks_are_manual_for_branches_and_required_for_releases() {
    let workflow = |name: &str| {
        std::fs::read_to_string(root().join(".github/workflows").join(name))
            .unwrap()
            .replace("\r\n", "\n")
    };
    for name in ["ui.yml", "nas.yml"] {
        let checks = workflow(name);
        assert!(!checks
            .lines()
            .any(|line| line.trim_start().starts_with("push:")));
        for event in ["pull_request:", "workflow_dispatch:", "workflow_call:"] {
            assert!(
                checks.lines().any(|line| line.trim() == event),
                "{name} {event}"
            );
        }
        assert!(checks.contains("inputs.source_ref || github.sha"));
    }
    let release = workflow("release.yml");
    assert!(release.contains("types: [published]"));
    assert!(release.contains("github.event.release.tag_name || inputs.release_tag"));
    for name in ["ui.yml", "nas.yml"] {
        let call = release
            .split_once(&format!("uses: ./.github/workflows/{name}"))
            .unwrap()
            .1;
        assert!(call
            .split("\n\n")
            .next()
            .unwrap()
            .contains("source_ref: ${{ needs.version.outputs.source_sha }}"));
    }
    let upload = release.split_once("  publish:").unwrap().1;
    assert!(upload.contains("github.event_name == 'workflow_dispatch' && inputs.release_tag != ''"));
    for job in ["ui", "nas", "build", "linux-install"] {
        assert!(upload.contains(&format!("needs.{job}.result == 'success'")));
    }
    let draft = workflow("draft.yml");
    assert!(draft.contains("needs: draft"));
    assert!(draft.contains("uses: ./.github/workflows/release.yml"));
    assert!(draft.contains("draft_id: ${{ needs.draft.outputs.release_id }}"));
    assert!(draft.contains("draft_sha: ${{ needs.draft.outputs.source_sha }}"));
    assert!(release.contains("ref: ${{ inputs.draft_sha || (inputs.release_tag"));
    assert!(upload.contains("DRAFT_SHA: ${{ inputs.draft_sha }}"));
    assert!(upload.contains(r#"--jq .object.sha)" == "$DRAFT_SHA""#));
}

#[cfg(unix)]
#[test]
fn draft_workflow_creates_only_new_tags_and_unpublished_releases() {
    let workflow = std::fs::read_to_string(root().join(".github/workflows/draft.yml")).unwrap();
    let script = workflow
        .split_once("run: |\n")
        .unwrap()
        .1
        .split("\n\n")
        .next()
        .unwrap();
    // Exercise the real versioning and atomic push against a disposable local
    // remote. Only the GitHub API calls are simulated.
    let scratch = tempfile::tempdir().unwrap();
    let work = scratch.path().join("work");
    let remote = scratch.path().join("origin.git");
    std::fs::create_dir(&work).unwrap();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .current_dir(&work)
            .env("GIT_ALLOW_PROTOCOL", "file")
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?}: {result:?}");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-b", "main"]);
    git(&["init", "--bare", remote.to_str().unwrap()]);
    git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    git(&["config", "user.name", "test"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    std::fs::create_dir(work.join("packaging")).unwrap();
    std::fs::copy(
        root().join("packaging/version.sh"),
        work.join("packaging/version.sh"),
    )
    .unwrap();
    let manifest = |dir: &std::path::Path, text: &str| {
        let file = tempfile::NamedTempFile::new_in(scratch.path()).unwrap();
        std::fs::write(file.path(), text).unwrap();
        file.persist(dir.join("Cargo.toml")).unwrap();
    };
    manifest(
        &work,
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n",
    );
    for name in ["icatalog-cli", "icatalog-ui", "unrelated"] {
        let dir = work.join("crates").join(name);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}").unwrap();
        manifest(
            &dir,
            &format!("[package]\nname = \"{name}\"\nversion = \"0.4.0-alpha.5\"\n"),
        );
    }
    success(
        Command::new("cargo")
            .current_dir(&work)
            .args(["generate-lockfile", "--offline"])
            .output()
            .unwrap(),
    );
    git(&["add", "."]);
    git(&["commit", "-m", "initial"]);
    git(&[
        "push",
        "origin",
        "HEAD:refs/heads/main",
        "HEAD:refs/tags/v0.4.0-alpha.5",
    ]);
    let initial = git(&["rev-parse", "HEAD"]);
    let output = scratch.path().join("output");
    let mock = r#"
        gh() {
            case "$*" in
                *--paginate*) echo "$EXISTING" ;;
                *'POST repos/test/project/releases '*) echo "$*" >&2; echo 42 ;;
                *) return 1 ;;
            esac
        }
    "#;
    let run = |tag: &str, existing: &str, sha: &str| {
        Command::new("bash")
            .current_dir(&work)
            .args(["-e", "-c", &format!("{mock}\n{script}")])
            .env("CARGO_NET_OFFLINE", "true")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("RELEASE_TAG", tag)
            .env("GITHUB_REPOSITORY", "test/project")
            .env("GITHUB_REF", "refs/heads/main")
            .env("GITHUB_SHA", sha)
            .env("GITHUB_OUTPUT", &output)
            .env("EXISTING", existing)
            .output()
            .unwrap()
    };
    let tag = "v0.4.0-alpha.6";
    for (invalid, existing) in [
        ("v0.4.0-alpha.5", ""),
        (tag, tag),
        ("v0.4.0-alpha.200", ""),
        ("v0.4.0-beta.0", ""),
        ("v0.4.0-rc.01", ""),
        ("v0.4.65", ""),
        ("v0.4.0/other", ""),
    ] {
        assert!(
            !run(invalid, existing, &initial).status.success(),
            "{invalid}"
        );
        assert!(!output.exists());
        assert_eq!(git(&["rev-parse", "HEAD"]), initial);
    }
    let check_release = |tag: &str, sha: &str, prerelease: bool| {
        let result = run(tag, "", sha);
        let calls = String::from_utf8(result.stderr).unwrap();
        assert!(result.status.success(), "{calls}");
        let head = git(&["rev-parse", "HEAD"]);
        for name in ["refs/heads/main".to_owned(), format!("refs/tags/{tag}")] {
            assert_eq!(
                git(&["ls-remote", "origin", &name]),
                format!("{head}\t{name}")
            );
        }
        assert!(calls.contains(&format!("draft=true -F prerelease={prerelease}")));
        assert!(calls.contains(&format!("target_commitish={head}")));
        assert!(std::fs::read_to_string(&output)
            .unwrap()
            .ends_with(&format!("release_id=42\nsource_sha={head}\n")));
        head
    };
    // A matching version needs no extra commit.
    assert_eq!(check_release("0.4.0-alpha.5", &initial, true), initial);
    let bumped = check_release(tag, &initial, true);
    assert_eq!(git(&["rev-parse", "HEAD^"]), initial);
    assert_eq!(
        git(&["diff", "--name-only", &initial, &bumped]),
        "Cargo.lock\ncrates/icatalog-cli/Cargo.toml\ncrates/icatalog-ui/Cargo.toml"
    );
    let lock = git(&["show", "HEAD:Cargo.lock"]);
    for name in ["icatalog-cli", "icatalog-ui"] {
        assert!(lock.contains(&format!("name = \"{name}\"\nversion = \"0.4.0-alpha.6\"")));
    }
    assert!(lock.contains("name = \"unrelated\"\nversion = \"0.4.0-alpha.5\""));
    let stable = check_release("v0.4.0", &bumped, false);

    // Simulate a dispatch checked out before a competing push advanced main.
    git(&["checkout", "--detach", &bumped]);
    let previous = std::fs::read(&output).unwrap();
    assert!(!run("v0.4.1", "", &bumped).status.success());
    assert_eq!(std::fs::read(&output).unwrap(), previous);
    assert!(git(&["ls-remote", "origin", "refs/tags/v0.4.1"]).is_empty());
    assert_eq!(
        git(&["ls-remote", "origin", "refs/heads/main"]),
        format!("{stable}\trefs/heads/main")
    );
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
    for bundle in ["craft-libs", "heifer", "ui-fonts"] {
        compare(
            &root().join("licenses").join(bundle),
            &destination.join(bundle),
        );
    }
}

#[cfg(unix)]
#[test]
fn notice_packaging_requires_the_bundles_used_by_each_release() {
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
    std::fs::write(scratch.path().join("Cargo.lock"), "name = \"heifer\"\n").unwrap();
    assert!(!run().status.success());
    let heifer = scratch.path().join("licenses/heifer");
    std::fs::create_dir_all(&heifer).unwrap();
    for name in ["LICENSE-MIT", "NOTICE"] {
        assert!(!run().status.success(), "missing {name} must fail");
        std::fs::write(heifer.join(name), "").unwrap();
        assert!(!run().status.success(), "empty {name} must fail");
        std::fs::write(heifer.join(name), name).unwrap();
    }
    success(run());
    for name in ["LICENSE-MIT", "NOTICE"] {
        assert_eq!(
            std::fs::read_to_string(destination.join("heifer").join(name)).unwrap(),
            name
        );
    }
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
    std::fs::create_dir_all(scratch.path().join("assets")).unwrap();
    std::fs::rename(
        scratch.path().join("crates/icatalog-ui/assets/fonts"),
        scratch.path().join("assets/fonts"),
    )
    .unwrap();
    assert!(
        !run().status.success(),
        "shared fonts require their notices"
    );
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
    assert!(desktop.lines().any(|line| line == "Icon=icatalog"));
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
#[test]
fn desktop_packages_reject_another_executable_with_the_current_svg() {
    let scratch = tempfile::tempdir().unwrap();
    let binaries = scratch.path();
    let icons = binaries.join("icons");
    std::fs::create_dir(&icons).unwrap();
    for name in ["icatalog", "icatalog-ui"] {
        std::fs::copy("/bin/sh", binaries.join(name)).unwrap();
    }
    std::fs::copy(
        root().join("packaging/icons/app-icon.svg"),
        icons.join("app-icon.svg"),
    )
    .unwrap();
    std::fs::write(icons.join("icatalog.icns"), b"stand-in").unwrap();
    std::fs::write(icons.join("icatalog-ui.sha256"), b"sha256:older").unwrap();
    for target in ["x86_64-unknown-linux-gnu", "aarch64-apple-darwin"] {
        let output = package_unix(target)
            .current_dir(root())
            .env("ICATALOG_RELEASE_BINARY_DIR", binaries)
            .env("ICATALOG_RELEASE_OUTPUT_DIR", binaries.join("assets"))
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("stale desktop artwork"),
            "{output:?}"
        );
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

    let icons = binaries.join("icons");
    std::fs::create_dir(&icons).unwrap();
    #[cfg(target_os = "macos")]
    let (mut package, archive, cli, ui) = {
        std::fs::write(icons.join("icatalog.icns"), b"icns\0\0\0\x08").unwrap();
        std::fs::write(icons.join("app-icon.svg"), b"earlier export").unwrap();
        let stale = package_unix("aarch64-apple-darwin")
            .current_dir(root())
            .env("ICATALOG_RELEASE_BINARY_DIR", &binaries)
            .env("ICATALOG_RELEASE_OUTPUT_DIR", &assets)
            .output()
            .unwrap();
        assert!(!stale.status.success());
        assert!(String::from_utf8_lossy(&stale.stderr).contains("stale macOS icon"));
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
    std::fs::copy(
        root().join("packaging/icons/app-icon.svg"),
        icons.join("app-icon.svg"),
    )
    .unwrap();
    #[cfg(target_os = "macos")]
    let digest = Command::new("shasum")
        .args(["-a", "256"])
        .arg(binaries.join("icatalog-ui"))
        .output()
        .unwrap();
    #[cfg(windows)]
    let digest = Command::new("pwsh")
        .current_dir(&binaries)
        .args([
            "-NoProfile",
            "-Command",
            "(Get-FileHash icatalog-ui.exe).Hash",
        ])
        .output()
        .unwrap();
    assert!(digest.status.success());
    let hash = String::from_utf8(digest.stdout).unwrap();
    std::fs::write(
        icons.join("icatalog-ui.sha256"),
        format!(
            "sha256:{}",
            hash.split_whitespace().next().unwrap().to_lowercase()
        ),
    )
    .unwrap();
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
        assert!(plist.contains("<key>CFBundleIconFile</key><string>icatalog.icns</string>"));
        assert_eq!(
            std::fs::read(extracted.join("iCatalog.app/Contents/Resources/icatalog.icns")).unwrap(),
            std::fs::read(binaries.join("icons/icatalog.icns")).unwrap()
        );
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
