//! Private HTTPS first start, reuse and recovery using disposable directories.
#![cfg(test)]

use icatalog_engine::Params;
use icatalog_sync::security::{client_files, ServerSecurity};
use std::fs;
use std::path::Path;

fn automatic(path: &Path, name: &str) -> Params {
    let mut params = Params::new();
    params.set("security-dir", path.to_str().unwrap());
    params.set("auto-tls-host", name);
    params
}

fn load(p: &Params) -> icatalog_sync::Result<ServerSecurity> {
    ServerSecurity::from_params(p, "0.0.0.0")
}

#[test]
fn setup_validates_all_options_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    for host in [
        "",
        "https://nas",
        "nas:8080",
        "0.0.0.0",
        "::",
        "*.home",
        "nas..home",
        "nas/path",
        "127.1",
        "-nas",
        "example.",
        "bad name",
        "user@nas",
        "[::1]",
    ] {
        assert!(load(&automatic(dir.path(), host)).is_err(), "{host}");
    }
    for manual in ["tls-cert", "tls-key", "token-file"] {
        let mut p = automatic(dir.path(), "nas");
        p.set(manual, "unused");
        assert!(load(&p).is_err());
    }
    for (flag, value) in [
        ("security-dir", dir.path().to_str().unwrap()),
        ("auto-tls-host", "nas"),
    ] {
        let mut p = Params::new();
        p.set(flag, value);
        assert!(load(&p).is_err());
    }
    assert!(dir.path().read_dir().unwrap().next().is_none());
    fs::write(dir.path().join("existing"), "preserve").unwrap();
    assert!(load(&automatic(dir.path(), "nas")).is_err());
    assert!(!dir.path().join("identity").exists());
}

#[test]
fn credentials_are_persistent_and_only_two_files_are_distributed() {
    for host in ["nas", "nas.home.arpa", "192.168.1.20", "2001:db8::1"] {
        let dir = tempfile::tempdir().unwrap();
        let p = automatic(dir.path(), host);
        assert!(load(&p).unwrap().uses_tls());
        let identity = dir.path().join("identity");
        let client = identity.join("client");
        #[cfg(unix)]
        for directory in [&identity, &client] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                directory.metadata().unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        let (token, ca) = client_files(&client).unwrap();
        assert_eq!(client.read_dir().unwrap().count(), 2);
        assert_eq!(identity.read_dir().unwrap().count(), 4);
        assert_eq!(fs::read(&token).unwrap().len(), 64);
        let paths = [
            token,
            ca,
            identity.join("server-key.pem"),
            identity.join("server.pem"),
        ];
        let before = paths.each_ref().map(|path| fs::read(path).unwrap());
        assert!(load(&p).unwrap().uses_tls());
        assert!(load(&automatic(dir.path(), "other.home.arpa")).is_err());
        for (path, bytes) in paths.iter().zip(before) {
            assert!(fs::read(path).unwrap() == bytes);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
    }
}

#[test]
fn incomplete_or_mixed_identities_are_never_regenerated() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let p = automatic(dir.path(), "nas");
    load(&p).unwrap();
    load(&automatic(other.path(), "nas")).unwrap();
    let id = dir.path().join("identity");
    for file in [
        "ready",
        "server-key.pem",
        "server.pem",
        "client/ca.pem",
        "client/sync.token",
    ] {
        let path = id.join(file);
        let backup = dir.path().join("backup");
        fs::rename(&path, &backup).unwrap();
        assert!(load(&p).is_err());
        assert!(!path.exists());
        fs::rename(backup, path).unwrap();
    }
    let token = id.join("client/sync.token");
    let ca = id.join("client/ca.pem");
    let original = fs::read(&token).unwrap();
    fs::copy(other.path().join("identity/client/ca.pem"), &ca).unwrap();
    assert!(load(&p).is_err());
    assert!(fs::read(token).unwrap() == original);
}

#[test]
#[cfg(unix)]
fn private_identity_rejects_shared_files_and_links() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let p = automatic(dir.path(), "nas");
    load(&p).unwrap();
    let client = dir.path().join("identity/client");
    let (token, _) = client_files(&client).unwrap();
    fs::set_permissions(&token, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(load(&p).is_err());
    fs::set_permissions(&token, fs::Permissions::from_mode(0o600)).unwrap();
    let backup = dir.path().join("original");
    fs::rename(&token, &backup).unwrap();
    symlink(&backup, &token).unwrap();
    assert!(client_files(&client).is_err());
    assert!(load(&p).is_err());
    assert!(backup.exists());
}
