//! Server-authoritative catalogue, revision-checked user edits and pull-only previews.
use crate::{
    delta::{self, Change, Value},
    protocol::{self, HEADER_GENERATION, HEADER_ID, PATH_CATALOGUE, PATH_INFO},
    util, Result, SyncError,
};
use icatalog_catalog::{valid_catalogue_id, CatalogError, MAX_SYNC_BYTES};
use icatalog_engine::Context;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::mpsc;
use std::time::Duration;
use tiny_http::{Header, Request, Response, Server};

const MAX_PENDING_UPLOADS: usize = 4;

pub fn bind(addr: &str) -> Result<Server> {
    Server::http(addr).map_err(|e| SyncError::Http(format!("cannot bind {addr}: {e}")))
}
/// Bind using prevalidated settings without downgrading a failed retry.
pub fn bind_with_security(
    addr: &str,
    security: &mut crate::security::ServerSecurity,
) -> Result<Server> {
    if security.tls.is_none()
        && security.token.is_some()
        && !addr
            .parse::<std::net::SocketAddr>()
            .is_ok_and(|a| a.ip().is_loopback())
    {
        return Err(SyncError::Protocol(
            "token authentication requires TLS except on a loopback listener".into(),
        ));
    }
    match security.tls.as_ref() {
        Some(config) => Server::https(addr, config.clone()).map_err(|_| {
            SyncError::Http(
                "cannot start TLS listener; check the bind address, certificate and private key"
                    .into(),
            )
        }),
        None => bind(addr),
    }
}

pub fn serve_loop(server: Server, ctx: &mut Context) -> Result<()> {
    let security =
        crate::security::ServerSecurity::from_params(&icatalog_engine::Params::new(), "127.0.0.1")?;
    serve_loop_with_security(server, ctx, security)
}

/// Serve the unchanged v2 protocol, authenticating every request before routing.
pub fn serve_loop_with_security(
    server: Server,
    ctx: &mut Context,
    security: crate::security::ServerSecurity,
) -> Result<()> {
    // SQLite may silently fall back from a requested read/write open to a
    // read-only handle (for example, a Windows sharing conflict during open).
    // Reject that handle before accepting clients instead of failing uploads.
    if ctx
        .catalog()
        .connection()
        .is_readonly(rusqlite::DatabaseName::Main)
        .map_err(CatalogError::from)?
    {
        return Err(SyncError::Protocol(
            "server catalogue is read-only; check file permissions and other open file operations, then reopen the server".into(),
        ));
    }
    let row = ctx
        .catalog()
        .catalogue()?
        .ok_or_else(|| SyncError::Protocol("server catalogue is not initialised".into()))?;
    if !valid_catalogue_id(&row.id) {
        return Err(SyncError::Protocol(
            "server catalogue has an invalid id; use a valid catalogue or create a new one".into(),
        ));
    }
    if ctx.catalog().is_replica()? {
        return Err(SyncError::Protocol(
            "a synced replica cannot serve as the authoritative catalogue".into(),
        ));
    }
    // Only body reads run on workers. Catalogue access stays on this thread,
    // so a client that stops sending an edit batch cannot block other clients.
    let (completed_tx, completed_rx) = mpsc::channel();
    let mut pending_uploads = 0usize;
    loop {
        while let Ok((request, body)) = completed_rx.try_recv() {
            pending_uploads = pending_uploads.saturating_sub(1);
            if let Err(e) = finish_edits(request, body, ctx) {
                eprintln!("{} serve: {e}", icatalog_catalog::APP_NAME);
            }
        }
        let request = if pending_uploads == 0 {
            Some(server.recv().map_err(SyncError::Io)?)
        } else {
            server
                .recv_timeout(Duration::from_millis(100))
                .map_err(SyncError::Io)?
        };
        let Some(request) = request else { continue };
        if let Some(token) = &security.token {
            let mut authorization = request
                .headers()
                .iter()
                .filter(|h| h.field.equiv("Authorization"));
            let valid = authorization
                .next()
                .is_some_and(|h| token.matches(h.value.as_str()))
                && authorization.next().is_none();
            if !valid {
                let challenge = Header::from_bytes(
                    "WWW-Authenticate",
                    format!("Bearer realm=\"{}\"", icatalog_catalog::APP_NAME),
                )
                .map_err(|_| SyncError::Http("cannot construct authentication response".into()))?;
                if let Err(error) = request.respond_and_close(
                    Response::from_string("authentication required; check the token file")
                        .with_status_code(401)
                        .with_header(challenge),
                ) {
                    eprintln!("{} serve: {error}", icatalog_catalog::APP_NAME);
                }
                continue;
            }
        }
        let (path, _) = protocol::split_url(request.url());
        let is_edit = request.method().as_str() == "POST" && path == "/annotations";
        if is_edit {
            if request.body_length().is_some_and(|n| n > MAX_SYNC_BYTES) {
                if let Err(e) = respond_closed(request, 413, "edit batch exceeds 64 MiB") {
                    eprintln!("{} serve: {e}", icatalog_catalog::APP_NAME);
                }
                continue;
            }
            if pending_uploads >= MAX_PENDING_UPLOADS {
                if let Err(e) = respond_closed(request, 503, "too many pending uploads; retry") {
                    eprintln!("{} serve: {e}", icatalog_catalog::APP_NAME);
                }
                continue;
            }
            let sender = completed_tx.clone();
            match std::thread::Builder::new()
                .name("icatalog-upload-body".into())
                .spawn(move || {
                    let mut request = request;
                    let body = read_edit_body(&mut request);
                    let _ = sender.send((request, body));
                }) {
                Ok(_) => pending_uploads += 1,
                Err(e) => eprintln!(
                    "{} serve: cannot start upload reader: {e}",
                    icatalog_catalog::APP_NAME
                ),
            }
        } else if let Err(e) = handle(request, ctx) {
            eprintln!("{} serve: {e}", icatalog_catalog::APP_NAME);
        }
    }
}
fn handle(request: Request, ctx: &mut Context) -> Result<()> {
    let method = request.method().as_str().to_owned();
    let url = request.url().to_owned();
    let (path, _) = protocol::split_url(&url);
    match (method.as_str(), path) {
        ("GET", PATH_INFO) => {
            let row = ctx
                .catalog()
                .catalogue()?
                .ok_or_else(|| SyncError::Protocol("server catalogue is not initialised".into()))?;
            respond_text(
                request,
                200,
                &protocol::CatalogueInfo {
                    id: row.id,
                    generation: row.generation,
                }
                .encode(),
            )
        }
        ("GET", PATH_CATALOGUE) => respond_snapshot(request, ctx),
        ("POST", "/annotations") => handle_edits(request, ctx),
        ("POST", PATH_CATALOGUE) => respond_text(
            request,
            405,
            "snapshot uploads are retired; use protocol v2 user edits",
        ),
        ("GET", p) if p.starts_with("/preview/") => {
            let hash = p.strip_prefix("/preview/").unwrap_or("");
            if !icatalog_catalog::valid_preview_hash(hash) {
                return respond_text(request, 400, "invalid preview hash");
            }
            match icatalog_engine::previews::read(ctx.catalog(), ctx.path(), hash) {
                Ok(Some(bytes)) => respond_bytes(request, 200, bytes, None, "image/jpeg"),
                Ok(None) => respond_text(request, 404, "preview unavailable"),
                Err(e) => respond_text(request, 500, &format!("preview unavailable: {e}")),
            }
        }
        _ => respond_text(request, 404, "not found"),
    }
}
fn respond_snapshot(request: Request, ctx: &Context) -> Result<()> {
    match prepare_snapshot(ctx) {
        Ok(Snapshot::TooLarge) => respond_text(request, 413, "snapshot exceeds transfer limit"),
        Ok(Snapshot::Ready {
            bytes,
            id,
            generation,
        }) => respond_bytes(
            request,
            200,
            bytes,
            Some((&id, generation)),
            "application/octet-stream",
        ),
        Err(error) => {
            let message = format!("Cannot prepare catalogue download. Check that the server catalogue and its folder still exist and are writable. If they were moved, stop the service and restart it with the correct catalogue path. Server detail: {error}");
            eprintln!("{} serve: {message}", icatalog_catalog::APP_NAME);
            respond_text(request, 500, &message)
        }
    }
}

enum Snapshot {
    TooLarge,
    Ready {
        bytes: Vec<u8>,
        id: String,
        generation: i64,
    },
}

fn prepare_snapshot(ctx: &Context) -> Result<Snapshot> {
    // An open SQLite handle can outlive a catalogue moved to another folder
    // or the Trash. Do not serve it as though its original location were valid.
    if !std::fs::metadata(ctx.path())?.is_file() {
        return Err(SyncError::Protocol(
            "server catalogue path is not a file".into(),
        ));
    }
    let temp = util::TempPath::reserve(ctx.path(), "snapshot")?;
    let path = temp
        .path()
        .to_str()
        .ok_or_else(|| SyncError::Protocol("snapshot temporary path is not UTF-8".into()))?;
    // VACUUM INTO gives a consistent SQLite snapshot and removes free pages
    // left by an embedded-to-external conversion. It never copies a live file.
    ctx.catalog()
        .connection()
        .execute("VACUUM INTO ?1", [path])
        .map_err(CatalogError::from)?;
    if std::fs::metadata(temp.path())?.len() > protocol::MAX_SNAPSHOT_BYTES {
        return Ok(Snapshot::TooLarge);
    }
    let c = icatalog_catalog::Catalog::open_existing(temp.path())?;
    let row = c
        .catalogue()?
        .ok_or_else(|| SyncError::Protocol("server catalogue is not initialised".into()))?;
    let bytes = std::fs::read(temp.path())?;
    Ok(Snapshot::Ready {
        bytes,
        id: row.id,
        generation: row.generation,
    })
}
fn handle_edits(mut request: Request, ctx: &mut Context) -> Result<()> {
    if request.body_length().is_some_and(|n| n > MAX_SYNC_BYTES) {
        return respond_closed(request, 413, "edit batch exceeds 64 MiB");
    }
    let body = read_edit_body(&mut request);
    finish_edits(request, body, ctx)
}
fn read_edit_body(request: &mut Request) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    request
        .as_reader()
        .take(MAX_SYNC_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}
fn finish_edits(request: Request, body: std::io::Result<Vec<u8>>, ctx: &mut Context) -> Result<()> {
    let bytes = body?;
    if bytes.len() > MAX_SYNC_BYTES {
        return respond_closed(request, 413, "edit batch exceeds 64 MiB");
    }
    let (id, changes) = match delta::decode(&bytes) {
        Ok(v) => v,
        Err(e) => return respond_text(request, 400, &e.to_string()),
    };
    match apply_edits(ctx, &id, &changes) {
        Ok((generation, conflicts)) => respond_bytes(
            request,
            200,
            delta::encode_reply(generation, &conflicts)?,
            None,
            "application/octet-stream",
        ),
        Err(e) => respond_text(request, 400, &e.to_string()),
    }
}
/// Validate the complete batch first; apply non-conflicting entities in one transaction.
/// Retrying an already-applied value succeeds without changing its revision.
pub fn apply_edits(ctx: &Context, id: &str, changes: &[Change]) -> Result<(i64, Vec<String>)> {
    delta::validate(changes)?;
    if ctx.catalog().is_replica()? || ctx.catalog().catalogue()?.is_none_or(|r| r.id != id) {
        return Err(SyncError::Protocol(
            "wrong catalogue id or server is a replica".into(),
        ));
    }
    let c = ctx.catalog();
    c.connection()
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(CatalogError::from)?;
    let result = (|| -> Result<(i64, Vec<String>)> {
        let current: BTreeMap<_, _> = delta::current(c)?
            .into_iter()
            .map(|r| (r.key(), r))
            .collect();
        let mut conflicts = Vec::new();
        for change in changes {
            let key = change.key();
            let previous = current.get(&key);
            if previous.is_some_and(|p| change.same_value(p)) {
                continue;
            }
            if let Value::CollectionDeletion { uid, .. } = &change.value {
                let tombstone = c.collection_tombstone_revision(uid)?;
                if previous.is_none() {
                    if tombstone == change.base_revision {
                        continue;
                    }
                    conflicts.push(key);
                    continue;
                } else if tombstone.is_some() {
                    // A UID present both live and tombstoned is corrupt or was
                    // recreated outside the schema guard. Never delete it on retry.
                    conflicts.push(key);
                    continue;
                }
            }
            if let Value::Collection(collection) = &change.value {
                if previous.is_none()
                    && change.base_revision.is_none()
                    && c.collection_tombstone_revision(&collection.uid)?.is_some()
                {
                    conflicts.push(key);
                    continue;
                }
            }
            let matches = match previous {
                Some(p) => change.base_revision == Some(p.revision()),
                None => {
                    matches!(change.value, Value::Collection(_)) && change.base_revision.is_none()
                }
            };
            let mut missing_member = false;
            if let Value::Collection(v) = &change.value {
                for uid in &v.members {
                    if c.asset_by_uid(uid)?.is_none() {
                        missing_member = true;
                        break;
                    }
                }
            }
            let converted = matches!((&change.value, previous.map(|p| &p.value)), (Value::Collection(new), Some(Value::Collection(old))) if new.rules.is_some()!=old.rules.is_some());
            if !matches || missing_member || converted {
                conflicts.push(key);
                continue;
            }
            match &change.value {
                Value::Annotation(a) => {
                    c.apply_annotation_state(a, &icatalog_engine::utc_now_iso8601())?
                }
                Value::Collection(a) => c.apply_collection_state(a)?,
                Value::CollectionDeletion { uid, .. } => {
                    let collection_id = c.collection_id_by_uid(uid)?.ok_or_else(|| {
                        SyncError::Integrity(
                            "collection vanished during revision-checked deletion".into(),
                        )
                    })?;
                    c.delete_collection(collection_id)?;
                }
            }
        }
        let generation = c
            .generation()?
            .ok_or_else(|| SyncError::Protocol("uninitialised catalogue".into()))?;
        c.connection()
            .execute_batch("COMMIT")
            .map_err(CatalogError::from)?;
        Ok((generation, conflicts))
    })();
    if result.is_err() && !c.connection().is_autocommit() {
        c.connection()
            .execute_batch("ROLLBACK")
            .map_err(CatalogError::from)?;
    }
    result
}
fn respond_text(request: Request, status: u16, body: &str) -> Result<()> {
    respond_bytes(
        request,
        status,
        body.as_bytes().to_vec(),
        None,
        "text/plain; charset=utf-8",
    )
}
fn respond_bytes(
    request: Request,
    status: u16,
    body: Vec<u8>,
    info: Option<(&str, i64)>,
    content_type: &str,
) -> Result<()> {
    let mut response = Response::from_data(body).with_status_code(status);
    if let Some((id, generation)) = info {
        add_header(&mut response, HEADER_ID, id);
        add_header(&mut response, HEADER_GENERATION, &generation.to_string());
    }
    add_header(&mut response, "Content-Type", content_type);
    // Closing also cancels unsolicited bodies on GET/unknown routes. A peer
    // must never hold the catalogue thread by leaving an unread body stalled.
    request.respond_and_close(response).map_err(SyncError::Io)?;
    Ok(())
}
fn add_header<R: Read>(response: &mut Response<R>, name: &str, value: &str) {
    if let Ok(h) = Header::from_bytes(name, value) {
        response.add_header(h);
    }
}

fn respond_closed(request: Request, status: u16, text: &str) -> Result<()> {
    request.respond_and_close(Response::from_string(text).with_status_code(status))?;
    Ok(())
}
