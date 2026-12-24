//! Server-authoritative catalogue, revision-checked user edits and pull-only previews.
use crate::{
    blocks::{self, Manifest},
    delta::{self, Change, Value},
    protocol::{self, HEADER_GENERATION, HEADER_ID, PATH_CATALOGUE, PATH_INFO},
    util, Result, SyncError,
};
use icatalog_catalog::{valid_catalogue_id, CatalogError, MAX_SYNC_BYTES};
use icatalog_engine::Context;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tiny_http::{Header, Request, Response, Server};

const MAX_BODY_WORKERS: usize = 4;
const MAX_REPLY_WORKERS: usize = 2;
const SNAPSHOT_TTL: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
enum BodyRoute {
    Edits,
    Blocks,
}

impl BodyRoute {
    fn limit(self) -> usize {
        match self {
            Self::Edits => MAX_SYNC_BYTES,
            Self::Blocks => blocks::MAX_REQUEST_BYTES,
        }
    }
}

enum WorkerEvent {
    Body(BodyRoute, Box<Request>, std::io::Result<Vec<u8>>),
    Sent,
}

struct TransferWorkers {
    sender: mpsc::Sender<WorkerEvent>,
    reading: usize,
    replying: usize,
}

impl TransferWorkers {
    fn spawn(&self, work: impl FnOnce() -> WorkerEvent + Send + 'static) -> Result<()> {
        let sender = self.sender.clone();
        std::thread::Builder::new()
            .name("icatalog-transfer".into())
            .spawn(move || {
                let _ = sender.send(work());
            })?;
        Ok(())
    }

    fn send_snapshot_data(
        &mut self,
        request: Request,
        body: Vec<u8>,
        snapshot: &Snapshot,
    ) -> Result<()> {
        if self.replying >= MAX_REPLY_WORKERS {
            return respond_closed(request, 503, "too many pending incremental replies; retry");
        }
        let id = snapshot.id.clone();
        let generation = snapshot.generation;
        self.spawn(move || {
            if let Err(error) = respond_bytes(
                request,
                200,
                body,
                Some((&id, generation)),
                "application/octet-stream",
            ) {
                eprintln!("{} serve: {error}", icatalog_catalog::APP_NAME);
            }
            WorkerEvent::Sent
        })?;
        self.replying += 1;
        Ok(())
    }
}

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

/// Serve sync protocol v2, authenticating every request before routing.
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
    // Bounded input workers keep stalled request bodies off the catalogue thread.
    let (sender, completed_rx) = mpsc::channel();
    let mut workers = TransferWorkers {
        sender,
        reading: 0,
        replying: 0,
    };
    let mut cache: Option<CachedSnapshot> = None;
    loop {
        if cache.as_ref().is_some_and(CachedSnapshot::expired) {
            cache = None;
        }
        while let Ok(event) = completed_rx.try_recv() {
            let result = match event {
                WorkerEvent::Body(BodyRoute::Edits, request, body) => {
                    workers.reading = workers.reading.saturating_sub(1);
                    finish_edits(*request, body, ctx)
                }
                WorkerEvent::Body(BodyRoute::Blocks, request, body) => {
                    workers.reading = workers.reading.saturating_sub(1);
                    finish_blocks(*request, body, ctx, cache.as_mut(), &mut workers)
                }
                WorkerEvent::Sent => {
                    workers.replying = workers.replying.saturating_sub(1);
                    Ok(())
                }
            };
            if let Err(e) = result {
                eprintln!("{} serve: {e}", icatalog_catalog::APP_NAME);
            }
        }
        let timeout = if workers.reading > 0 || workers.replying > 0 {
            Some(Duration::from_millis(100))
        } else {
            cache
                .as_ref()
                .map(|snapshot| SNAPSHOT_TTL.saturating_sub(snapshot.created.elapsed()))
        };
        let request = match timeout {
            Some(timeout) => server.recv_timeout(timeout).map_err(SyncError::Io)?,
            None => Some(server.recv().map_err(SyncError::Io)?),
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
        let route = match (request.method().as_str(), path) {
            ("POST", "/annotations") => Some(BodyRoute::Edits),
            ("POST", blocks::BLOCKS_PATH) => Some(BodyRoute::Blocks),
            _ => None,
        };
        if let Some(route) = route {
            if request.body_length().is_some_and(|n| n > route.limit()) {
                if let Err(e) = respond_closed(request, 413, "request body exceeds transfer limit")
                {
                    eprintln!("{} serve: {e}", icatalog_catalog::APP_NAME);
                }
                continue;
            }
            let result = if workers.reading >= MAX_BODY_WORKERS {
                respond_closed(request, 503, "too many pending request bodies; retry")
            } else {
                workers
                    .spawn(move || {
                        let mut request = request;
                        let body = read_body(&mut request, route.limit());
                        WorkerEvent::Body(route, Box::new(request), body)
                    })
                    .map(|()| workers.reading += 1)
            };
            if let Err(error) = result {
                eprintln!("{} serve: {error}", icatalog_catalog::APP_NAME);
            }
        } else if request.method().as_str() == "GET" && path == blocks::MANIFEST_PATH {
            let result = if workers.replying >= MAX_REPLY_WORKERS {
                respond_closed(request, 503, "too many pending incremental replies; retry")
            } else {
                respond_manifest(request, ctx, &mut cache, &mut workers)
            };
            if let Err(error) = result {
                eprintln!("{} serve: {error}", icatalog_catalog::APP_NAME);
            }
        } else if let Err(e) = handle(request, ctx, &mut cache) {
            eprintln!("{} serve: {e}", icatalog_catalog::APP_NAME);
        }
    }
}
fn handle(request: Request, ctx: &mut Context, cache: &mut Option<CachedSnapshot>) -> Result<()> {
    let method = request.method().as_str().to_owned();
    let url = request.url().to_owned();
    let (path, _) = protocol::split_url(&url);
    if method == "GET" && (path == PATH_INFO || path.starts_with("/preview/")) {
        if let Err(error) = check_snapshot_path(ctx) {
            return catalogue_error(request, &error);
        }
    }
    match (method.as_str(), path) {
        ("GET", PATH_INFO) => {
            let row = ctx
                .catalog()
                .catalogue()?
                .ok_or_else(|| SyncError::Protocol("server catalogue is not initialised".into()))?;
            let mut info = protocol::CatalogueInfo {
                id: row.id,
                generation: row.generation,
            }
            .encode();
            info.push_str(blocks::CAPABILITY);
            info.push('\n');
            respond_text(request, 200, &info)
        }
        ("GET", PATH_CATALOGUE) => {
            // Leave room for a full download on NAS volumes that fit one snapshot.
            *cache = None;
            respond_snapshot(request, ctx)
        }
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
        Ok(None) => respond_text(request, 413, "snapshot exceeds transfer limit"),
        Ok(Some(snapshot)) => respond_binary(
            request,
            Response::from_file(snapshot.file),
            Some((&snapshot.id, snapshot.generation)),
            "application/octet-stream",
        ),
        Err(error) => snapshot_error(request, &error),
    }
}

fn catalogue_error(request: Request, error: &SyncError) -> Result<()> {
    respond_text(request, 500, &format!("Server catalogue unavailable. Check the path and restart the service. Server detail: {error}"))
}

fn snapshot_error(request: Request, error: &SyncError) -> Result<()> {
    let message = format!("Cannot prepare catalogue download. Check that the server catalogue and its folder still exist and are writable. If they were moved, stop the service and restart it with the correct catalogue path. Server detail: {error}");
    eprintln!("{} serve: {message}", icatalog_catalog::APP_NAME);
    respond_text(request, 500, &message)
}

struct Snapshot {
    file: File,
    id: String,
    generation: i64,
    size: u64,
}

struct CachedSnapshot {
    snapshot: Snapshot,
    manifest: Manifest,
    created: Instant,
}

impl CachedSnapshot {
    fn expired(&self) -> bool {
        self.created.elapsed() >= SNAPSHOT_TTL
    }
}

fn respond_manifest(
    request: Request,
    ctx: &Context,
    cache: &mut Option<CachedSnapshot>,
    workers: &mut TransferWorkers,
) -> Result<()> {
    let prepared = (|| {
        check_snapshot_path(ctx)?;
        let row = ctx
            .catalog()
            .catalogue()?
            .ok_or_else(|| SyncError::Protocol("server catalogue is not initialised".into()))?;
        if cache.as_ref().is_none_or(|cached| {
            cached.expired()
                || cached.snapshot.id != row.id
                || cached.snapshot.generation != row.generation
        }) {
            *cache = None;
            if let Some(mut snapshot) = prepare_snapshot(ctx)? {
                let manifest = Manifest::read(&mut snapshot.file, snapshot.size)?;
                *cache = Some(CachedSnapshot {
                    snapshot,
                    manifest,
                    created: Instant::now(),
                });
            }
        }
        Ok(())
    })();
    if let Err(error) = prepared {
        return snapshot_error(request, &error);
    }
    match cache.as_ref() {
        Some(cached) => {
            workers.send_snapshot_data(request, cached.manifest.encode(), &cached.snapshot)
        }
        None => respond_text(request, 413, "snapshot exceeds transfer limit"),
    }
}

fn finish_blocks(
    request: Request,
    body: std::io::Result<Vec<u8>>,
    ctx: &Context,
    cache: Option<&mut CachedSnapshot>,
    workers: &mut TransferWorkers,
) -> Result<()> {
    let body = body?;
    if body.len() > blocks::MAX_REQUEST_BYTES {
        return respond_closed(request, 413, "block request exceeds transfer limit");
    }
    let Ok((digest, indexes)) = blocks::decode_request(&body) else {
        return respond_text(request, 400, "invalid catalogue block request");
    };
    let Some(cached) = cache.filter(|cached| !cached.expired() && cached.manifest.digest == digest)
    else {
        return respond_text(request, 409, "catalogue snapshot expired or superseded");
    };
    if let Err(error) = check_snapshot_path(ctx) {
        return snapshot_error(request, &error);
    }
    let ranges = indexes
        .into_iter()
        .map(|index| cached.manifest.range(index))
        .collect::<Result<Vec<_>>>();
    let Ok(ranges) = ranges else {
        return respond_text(request, 400, "catalogue block index out of range");
    };
    let read = (|| {
        let file = &mut cached.snapshot.file;
        let mut bytes = Vec::with_capacity(ranges.iter().map(|&(_, len)| len).sum());
        let mut buffer = [0; blocks::BLOCK_SIZE];
        for (offset, len) in ranges {
            let block = buffer
                .get_mut(..len)
                .ok_or_else(|| SyncError::Protocol("invalid catalogue block length".into()))?;
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(block)?;
            bytes.extend_from_slice(block);
        }
        Ok(bytes)
    })();
    match read {
        Ok(bytes) => workers.send_snapshot_data(request, bytes, &cached.snapshot),
        Err(error) => snapshot_error(request, &error),
    }
}

fn check_snapshot_path(ctx: &Context) -> Result<()> {
    // An open SQLite handle can outlive a catalogue moved to another folder.
    ctx.verify_catalogue_identity()?;
    Ok(())
}

fn prepare_snapshot(ctx: &Context) -> Result<Option<Snapshot>> {
    check_snapshot_path(ctx)?;
    let (temp, file) = util::TempPath::reserve_file(ctx.path(), "snapshot")?;
    let path = temp
        .path()
        .to_str()
        .ok_or_else(|| SyncError::Protocol("snapshot temporary path is not UTF-8".into()))?;
    // VACUUM INTO gives a consistent SQLite snapshot and removes free pages.
    ctx.catalog()
        .connection()
        .execute("VACUUM INTO ?1", [path])
        .map_err(CatalogError::from)?;
    let size = file.metadata()?.len();
    if size == 0 {
        return Err(SyncError::Integrity("server snapshot file is empty".into()));
    }
    if size > protocol::MAX_SNAPSHOT_BYTES {
        return Ok(None);
    }
    let c = icatalog_catalog::Catalog::open_read_only(temp.path())?;
    let row = c
        .catalogue()?
        .ok_or_else(|| SyncError::Protocol("server catalogue is not initialised".into()))?;
    drop(c);
    temp.unlink()?;
    check_snapshot_path(ctx)?;
    Ok(Some(Snapshot {
        file,
        id: row.id,
        generation: row.generation,
        size,
    }))
}

fn read_body(request: &mut Request, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    request
        .as_reader()
        .take(limit as u64 + 1)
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
    if let Err(error) = check_snapshot_path(ctx) {
        return catalogue_error(request, &error);
    }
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
        if ctx.path() != std::path::Path::new(":memory:") {
            check_snapshot_path(ctx)?;
        }
        let current: BTreeMap<_, _> = delta::current(c)?
            .into_iter()
            .map(|r| (r.key(), r))
            .collect();
        let mut conflicts = Vec::new();
        let mut applied = false;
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
            // A conversion uses the same complete, revision-checked state as
            // other Collection edits. Manual members are the replica's frozen
            // selection, even if server annotations have changed since.
            if !matches || missing_member {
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
            applied = true;
        }
        drop(current);
        if applied {
            // Independently valid offline edits can jointly exceed the row
            // or encoded byte limits. Require the same baseline as a clone
            // before committing any of this batch.
            delta::encode(id, &delta::current(c)?)?;
        }
        let generation = c
            .generation()?
            .ok_or_else(|| SyncError::Protocol("uninitialised catalogue".into()))?;
        if ctx.path() != std::path::Path::new(":memory:") {
            check_snapshot_path(ctx)?;
        }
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
    respond_binary(
        request,
        Response::from_data(body).with_status_code(status),
        info,
        content_type,
    )
}

fn respond_binary<R: Read>(
    request: Request,
    mut response: Response<R>,
    info: Option<(&str, i64)>,
    content_type: &str,
) -> Result<()> {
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
