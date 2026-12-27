//! First-run private HTTPS for a single server. Never regenerate part of an
//! existing identity or downgrade to unauthenticated HTTP on setup failure.
use super::{
    client_files, invalid, read_file, server_tls, BearerToken, ServerSecurity, MAX_PEM_BYTES,
};
use crate::{Result, SyncError};
use icatalog_engine::Params;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose,
};
use rustls::client::{danger::ServerCertVerifier, WebPkiServerVerifier};
use rustls::pki_types::{ServerName, UnixTime};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;
use time::{Duration, OffsetDateTime};
use zeroize::Zeroizing;

const INCOMPLETE: &str = "incomplete or invalid HTTPS identity; restore the whole security directory or choose a new empty directory and distribute its new client folder";

pub(super) fn load_or_create(params: &Params) -> Result<ServerSecurity> {
    if ["token-file", "tls-cert", "tls-key"]
        .iter()
        .any(|key| params.get(key).is_some())
    {
        return Err(invalid(
            "automatic HTTPS cannot be combined with token-file, tls-cert or tls-key",
        ));
    }
    let host = params.require("auto-tls-host")?;
    let name = server_name(host)?;
    let root = Path::new(params.require("security-dir")?);
    let metadata = fs::symlink_metadata(root)
        .map_err(|_| invalid("security-dir must be an existing, accessible private directory"))?;
    if !metadata.is_dir() {
        return Err(invalid("security-dir must be a directory, not a link"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o022 != 0 {
            return Err(invalid(
                "security-dir must not be writable by group or others",
            ));
        }
    }
    let identity = root.join("identity");
    match fs::symlink_metadata(&identity) {
        Ok(_) => (),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if fs::read_dir(root)?.next().transpose()?.is_some() {
                return Err(invalid(
                    "first HTTPS setup needs a dedicated empty security-dir",
                ));
            }
            create(&identity, host)?;
        }
        Err(error) => return Err(error.into()),
    }
    let client = identity.join("client");
    let cert = identity.join("server.pem");
    let key = identity.join("server-key.pem");
    let ready = identity.join("ready");
    for dir in [&identity, &client] {
        check_private(dir, true)?;
    }
    check_private(&ready, false)?;
    if read_file(&ready, 3, "HTTPS identity marker")? != b"v1\n" {
        return Err(invalid(INCOMPLETE));
    }
    let (token, ca) = client_files(&client).map_err(|_| invalid(INCOMPLETE))?;
    for file in [&token, &ca, &cert, &key] {
        check_private(file, false)?;
    }
    let tls = server_tls(&cert, &key)?;
    verify(&tls.certificate, &ca, name)?;
    Ok(ServerSecurity {
        token: Some(BearerToken::from_file(&token)?),
        tls: Some(tls),
    })
}

fn server_name(host: &str) -> Result<ServerName<'_>> {
    let bad_name = || {
        invalid("auto-tls-host requires the server DNS name or IP clients use, without a URL, port, wildcard or brackets")
    };
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if ip.is_unspecified() || ip.is_multicast() {
            return Err(bad_name());
        }
        return Ok(ServerName::IpAddress(ip.into()));
    }
    if host.len() > 253
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || !matches!(url::Host::parse(host), Ok(url::Host::Domain(_)))
    {
        return Err(bad_name());
    }
    ServerName::try_from(host).map_err(|_| bad_name())
}

fn check_private(path: &Path, directory: bool) -> Result<()> {
    let entry = fs::symlink_metadata(path).map_err(|_| invalid(INCOMPLETE))?;
    if (directory && !entry.is_dir()) || (!directory && !entry.is_file()) {
        return Err(invalid(INCOMPLETE));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if entry.mode() & 0o077 != 0 || (!directory && entry.nlink() != 1) {
            return Err(invalid(
                "HTTPS identity requires private directories (0700) and unshared files (0600)",
            ));
        }
    }
    Ok(())
}

fn private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(path)?;
    crate::util::sync_parent(path)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    crate::util::sync_parent(path)
}

fn certificate_error(_: rcgen::Error) -> SyncError {
    invalid("cannot generate HTTPS credentials; check the server clock and system random source")
}

fn create(identity: &Path, host: &str) -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let start = now
        .checked_sub(Duration::minutes(5))
        .ok_or_else(|| invalid("check the server clock"))?;
    let end = now
        .checked_add(Duration::days(1095))
        .ok_or_else(|| invalid("check the server clock"))?;
    let ca_key = KeyPair::generate().map_err(certificate_error)?;
    let mut ca = CertificateParams::new(Vec::new()).map_err(certificate_error)?;
    ca.distinguished_name.push(
        DnType::CommonName,
        format!("{} private CA", icatalog_catalog::APP_NAME),
    );
    ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    ca.not_before = start;
    ca.not_after = end;
    let ca = ca.self_signed(&ca_key).map_err(certificate_error)?;
    let key = KeyPair::generate().map_err(certificate_error)?;
    let mut leaf = CertificateParams::new(vec![host.to_owned()]).map_err(certificate_error)?;
    leaf.distinguished_name.push(
        DnType::CommonName,
        format!("{} sync", icatalog_catalog::APP_NAME),
    );
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf.not_before = start;
    leaf.not_after = end;
    let cert = leaf
        .signed_by(&key, &ca, &ca_key)
        .map_err(certificate_error)?;
    drop(ca_key);

    let mut random = Zeroizing::new([0u8; 32]);
    getrandom::fill(random.as_mut()).map_err(|_| invalid("cannot generate a random sync token"))?;
    let mut token = Zeroizing::new(String::with_capacity(64));
    for byte in random.iter() {
        use std::fmt::Write;
        write!(token, "{byte:02x}").map_err(|_| invalid("cannot encode sync token"))?;
    }
    // Exclusive directory creation elects a single first start. The last file
    // commits the set so a second process cannot accept a partial token.
    private_dir(identity)?;
    let client = identity.join("client");
    private_dir(&client)?;
    write_new(
        &identity.join("server-key.pem"),
        Zeroizing::new(key.serialize_pem()).as_bytes(),
    )?;
    write_new(&identity.join("server.pem"), cert.pem().as_bytes())?;
    write_new(&client.join("ca.pem"), ca.pem().as_bytes())?;
    write_new(&client.join("sync.token"), token.as_bytes())?;
    write_new(&identity.join("ready"), b"v1\n")
}

// Validate the actual persisted pair against just the distributed CA, including
// the configured client hostname and expiration, before opening the listener.
fn verify(cert: &[u8], ca: &Path, name: ServerName<'_>) -> Result<()> {
    let ca = read_file(ca, MAX_PEM_BYTES, "private CA certificate")?;
    let mut roots = rustls::RootCertStore::empty();
    let mut certificates =
        rustls_pemfile::certs(&mut &ca[..]).collect::<std::io::Result<Vec<_>>>()?;
    if certificates.len() != 1 {
        return Err(invalid(INCOMPLETE));
    }
    roots
        .add(certificates.pop().ok_or_else(|| invalid(INCOMPLETE))?)
        .map_err(|_| invalid(INCOMPLETE))?;
    let verifier = WebPkiServerVerifier::builder_with_provider(
        roots.into(),
        rustls::crypto::ring::default_provider().into(),
    )
    .build()
    .map_err(|_| invalid(INCOMPLETE))?;
    let leaf = rustls_pemfile::certs(&mut &cert[..])
        .next()
        .transpose()?
        .ok_or_else(|| invalid(INCOMPLETE))?;
    verifier.verify_server_cert(&leaf, &[], &name, &[], UnixTime::now()).map_err(|_| invalid(
        "HTTPS identity verification failed; check auto-tls-host, server clock, certificate validity and client CA before restarting"
    ))?;
    Ok(())
}
