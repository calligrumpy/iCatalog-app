//! Exercise the recovery scripts against local release tags and newer tooling.
#![cfg(unix)]

use std::{fs, path::Path, process::Command};

#[test]
fn recovery_updates_tooling_but_keeps_the_tagged_application_artwork() {
    let git = |dir: &Path, args: &[&str]| {
        let result = Command::new("git")
            .current_dir(dir)
            .env("GIT_ALLOW_PROTOCOL", "file")
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?}: {result:?}");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    let scratch = tempfile::tempdir().unwrap();
    let repo = scratch.path().join("origin");
    fs::create_dir_all(repo.join("packaging/icons")).unwrap();
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["config", "user.name", "test"]);
    git(&repo, &["config", "user.email", "fixture@example.invalid"]);
    let svg = "packaging/icons/app-icon.svg";
    let script = "packaging/package-unix.sh";
    for version in ["pre-icon", "tagged", "current"] {
        fs::write(repo.join("Taskfile.yml"), version).unwrap();
        fs::write(repo.join(script), version).unwrap();
        if version != "pre-icon" {
            fs::write(repo.join(svg), version).unwrap();
        }
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", version]);
        git(&repo, &["tag", version]);
    }
    let tooling = git(&repo, &["rev-parse", "HEAD"]);
    for (name, count) in [("release.yml", 2), ("nas.yml", 1)] {
        let workflow = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.github/workflows")
            .join(name);
        let yaml = fs::read_to_string(workflow).unwrap();
        let steps: Vec<_> = yaml
            .split("- name: Use corrected release tooling")
            .skip(1)
            .collect();
        assert_eq!(steps.len(), count, "{name}");
        for step in steps {
            let overlay = step
                .split_once("run: |")
                .unwrap()
                .1
                .lines()
                .skip(1)
                .take_while(|line| line.starts_with("          "))
                .collect::<Vec<_>>()
                .join("\n");
            for (tag, expected) in [("tagged", "tagged"), ("pre-icon", "current")] {
                let checkout = tempfile::tempdir_in(scratch.path()).unwrap();
                git(
                    checkout.path(),
                    &["clone", "--branch", tag, repo.to_str().unwrap(), "."],
                );
                let result = Command::new("bash")
                    .current_dir(checkout.path())
                    .env("GIT_ALLOW_PROTOCOL", "file")
                    .env("WORKFLOW_SHA", &tooling)
                    .args(["-eu", "-c", &overlay])
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{name} {tag}: {result:?}");
                for (path, value) in [
                    (svg, expected),
                    (script, "current"),
                    ("Taskfile.yml", "current"),
                ] {
                    assert_eq!(
                        fs::read_to_string(checkout.path().join(path)).unwrap(),
                        value,
                        "{name} {tag} {path}"
                    );
                }
            }
        }
    }
}
