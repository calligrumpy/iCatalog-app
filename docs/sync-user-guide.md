# Using iCatalog sync

Use sync to share a catalogue between computers while keeping a local copy on each one. One machine—usually your NAS—holds the main catalogue and original media. Other computers browse their local copies and send back ratings, categories, keywords and Collection edits.

Sync is available in the desktop app through **Server → Connect to Server…** and **Server → Sync…**, as well as the CLI. Opening a catalogue does not sync automatically. When using the CLI to sync, close the desktop app first and reopen it afterward; desktop sync refreshes the open catalogue itself.

## Before you start

**Update the server and all clients before opening catalogues for writing.**
Schema v13 stores the image search index in the catalogue (D240). Older builds
refuse upgraded files. Keep a backup of the original catalogue.

For [SigLIP 2 search](development.md#semantic-search), index images on the
server catalogue and sync each client. Install the model locally on each
search computer. Synced copies can search offline without downloading
preview JPEGs or indexing the library again.

Multiple-format Smart Collection rules (D109) keep their existing text representation. Update every client and the server before using format lists or extension aliases; older builds retain that text but match it as one literal format and can show different membership. No schema or protocol migration is involved.

Ten color categories require schema v11 (D152). Upgrade iCatalog on the server
and every client before syncing an upgraded catalogue. Existing assignments
carry over. The new colors are Teal, Brown and Gray.

Grouped AND/OR Smart Collections require schema-v9 support (D117). Update iCatalog on the server and every client before syncing upgraded catalogues. Existing collections retain their original AND meaning. Older applications refuse the newer catalogue, and older servers reject unsupported grouped-rule uploads while preserving the client draft. When grouped rules conflict, choose the complete local or server **Rules** expression; Name remains a separate choice. Expand **Full rules** when a preview is shortened to inspect every condition before choosing. Read-only browsing of older recovery backups remains available without migrating the backup file.

Collection deletion from a replica requires schema-v10 support (D125). Update the server and every client before deleting on a replica; an older server rejects the deletion record while retaining the local draft. Delete through the Collection menu or `collection delete --id`, then explicitly sync. If the server changed that Collection meanwhile, recovery offers a choice between keeping the deletion and keeping the server Collection.

Maximum Rating Smart rules require schema-v8 support (D57). Update iCatalog on the server and each client before syncing an upgraded catalogue. Older apps refuse the newer catalogue; an older server rejects a maximum-rule upload and leaves the client draft intact. Minimum and maximum are inclusive, can be used independently, and sync with the Collection’s other rules. A maximum of 0 matches unrated assets.

Use builds containing protocol v2 (D20/D44) on both server and clients, and the new client-side `clone` command (D45) for the recommended setup below. Older builds cannot sync with this protocol. If running from this repository, `task build` creates the CLI and desktop binaries under `target/debug/`; use `task cli:run --` in place of `icatalog`, and `task ui:run --` in place of `icatalog-ui` in the examples below. Installed binaries are assumed to be on your PATH.

For a Linux NAS, download the static CLI archive for x86-64 or ARM64, extract
`icatalog` and place it on PATH. Both architectures passed hosted checks and
shipped in [v0.2.0](releases/v0.2.0.md). Use a release compatible with your
clients and catalogue schema. The [NAS build guide](development.md#8a-static-nas-cli-builds-d58)
covers building the archives and finding CI artifacts.

For Docker on a NAS, use the [Docker/Compose setup guide](nas-docker.md) (D60).
It covers image building/loading, non-root permissions, persistent catalogue and
preview storage, read-only media, explicit initialization/import and maintenance.
Images are built locally; no registry image is published yet.

The examples use macOS/Linux shell paths. Replace the catalogue paths, media path and `nas` hostname with your own. On Windows, use the corresponding local paths and installed executables.

Use `.icatalog` for new files. Existing `.sqlite` catalogues work as before;
neither extension is trusted without checking the file contents. Sync backups
keep the original catalogue's extension.

Keep catalogues in a data folder outside the build directory. For a local repository test, `sync-demo/server.icatalog` is suitable; `target/` is build output and is removed by `task clean`.

The service supports HTTPS and shared-token authentication (D98). Use the secure setup below when protecting access to your catalogue. The simple HTTP examples remain available for trusted local networks; they provide no encryption or authentication. `0.0.0.0` listens on every IPv4 interface; you can instead bind to the server's specific LAN address.

## 1. Prepare the main catalogue on the server

For a new shared catalogue, run these commands on the machine that can read the original media. Create a new catalogue filename in a directory you can write to:

```sh
mkdir -p "$HOME/iCatalog"
icatalog init "$HOME/iCatalog/Library.icatalog"
icatalog import "$HOME/iCatalog/Library.icatalog" --path "/path/to/photos"
```

Replace `/path/to/photos` with the actual media directory on that machine. Import scans its subfolders too.

If you already have the main catalogue, use its existing file instead of creating another one. Its stored media paths must be accessible on the server for Import, Update and preview generation; moving the catalogue alone does not rewrite those paths.

Optionally, prepare larger previews on the server:

```sh
icatalog previews "$HOME/iCatalog/Library.icatalog" external
icatalog previews "$HOME/iCatalog/Library.icatalog" generate
```

External storage keeps these previews in a `previews` directory beside the catalogue, so clients can download them individually. Small grid thumbnails remain inside SQLite. Preview generation is optional for normal desktop browsing, which currently displays those small thumbnails.

## 2. Start the service on the server

Choose one setup. For authenticated access, skip the HTTP example and follow
[Secure server and clients](#secure-server-and-clients). For an unauthenticated
service on a trusted LAN, run the following command and leave its terminal open.

```sh
icatalog serve "$HOME/iCatalog/Library.icatalog" --bind 0.0.0.0 --port 8080
```

Clients will use `http://nas:8080`, replacing `nas` with the server's hostname or LAN IP address. If you omit `--bind`, the default is `127.0.0.1`, which accepts connections only from the server itself. Allow the chosen port through the server's firewall for trusted LAN clients.

The service runs until stopped with Ctrl-C. `serve` requires an existing catalogue
file and never creates a missing file; check the configured path/mount or initialize
a new catalogue explicitly. Docker/Compose packaging is available through the
[NAS Docker guide](nas-docker.md). For a native Linux service, follow the
[systemd installation instructions](nas-service.md).

### Secure server and clients

If you already started the HTTP example, stop it with Ctrl-C and close its
port 8080 firewall rule. Starting HTTPS on port 8443 leaves any other
listener running with its own settings. Allow only the intended clients
through the firewall on the new port.

For a private NAS, [automatic HTTPS in Docker](nas-docker.md#automatic-https-for-a-private-nas)
generates the certificate and token on first start. The CLI supports the same
setup with an existing, empty, private directory owned by the service account.
Replace `nas.home.arpa` with the name or IP clients use.

```sh
mkdir -m 700 "$HOME/icatalog-security"
icatalog serve "$HOME/iCatalog/Library.icatalog" --bind 0.0.0.0 --port 8443 \
  --auto-tls-host nas.home.arpa --security-dir "$HOME/icatalog-security"
```

Copy only `identity/client` privately to each trusted client. Enter the HTTPS
URL first, then use **Choose client folder…** under **Security settings** or
in **Settings → Sync — current catalogue**. Changing the address clears the
selected files. The CLI uses the same two files as `--ca-file` and `--token-file`.
Keep the entire security directory on the server for restarts. See the
[NAS guide](nas-docker.md#automatic-https-for-a-private-nas) for expiry and rotation.

For **manual setup**, obtain a PEM server certificate chain and an unencrypted PEM private key for the
hostname clients will use. A public CA certificate works with the bundled roots;
for a private CA, copy its public CA certificate to each client. The certificate
must cover the hostname or IP in the URL. You manage renewal.

Create a random token on the server, for example with OpenSSL:

```sh
(umask 077; openssl rand -hex 32 > "$HOME/iCatalog/sync.token")
```

Keep the token and server private key readable only by the service account.
Transfer the token privately to each authorised client. Everyone holding this
token can read the catalogue and submit supported edits. Start the server with:

```sh
icatalog serve "$HOME/iCatalog/Library.icatalog" --bind 0.0.0.0 --port 8443 \
  --tls-cert /path/to/server-chain.pem --tls-key /path/to/server-key.pem \
  --token-file "$HOME/iCatalog/sync.token"
```

For the CLI, supply the client token file on each clone, sync or preview fetch:

```sh
mkdir -p "$HOME/Pictures/iCatalog"
icatalog clone "$HOME/Pictures/iCatalog/Library.icatalog" --url https://nas:8443 \
  --token-file /path/to/client.token --ca-file /path/to/private-ca.pem
icatalog sync "$HOME/Pictures/iCatalog/Library.icatalog" --url https://nas:8443 \
  --token-file /path/to/client.token --ca-file /path/to/private-ca.pem
```

Omit `--ca-file` when the certificate is trusted by the bundled public roots.
Do not put tokens in URLs. There is no option to disable certificate validation.
A token file contains 32–4096 ASCII token characters with an optional final
newline; the example above produces a suitable random hexadecimal token.

In **Connect to Server** or **Sync catalogue**, enter the HTTPS address and expand
**Security settings** to choose the token file and optional CA file. After a
successful clone or a sync attempt, iCatalog can reuse these paths while the
catalogue stays open, even after you close the dialog. Select **Remember token
and CA file paths on this computer** to save the paths across sessions.
iCatalog never saves token contents.

Rotate a token by replacing the server file, restarting the service, and securely
replacing clients' copies. Restart after renewing the certificate/key as well.
No catalogue migration or re-clone is needed. Authentication or certificate
errors leave local work intact; correct the credentials or trust configuration
and retry. These errors differ from an offline `sync deferred` result.

For a TLS reverse proxy on the same host, `serve --bind 127.0.0.1 --port 8080
--token-file ...` allows authenticated loopback HTTP. Forward Authorization to
iCatalog and expose only the proxy's HTTPS endpoint. Remote token use requires
HTTPS; a hostname such as `localhost` is not a literal loopback address.

## 3. Clone a local catalogue on each client

If you have no local catalogue yet, use the CLI. Create the parent directory,
clone to an unused filename, then open the replica.

```sh
mkdir -p "$HOME/Pictures/iCatalog"
icatalog clone "$HOME/Pictures/iCatalog/Library.icatalog" --url http://nas:8080
icatalog-ui "$HOME/Pictures/iCatalog/Library.icatalog"
```

For an authenticated server, use the [HTTPS clone options](#secure-server-and-clients).
From this repository you can also run `task cli:clone -- local.icatalog --url http://nas:8080`.

If you already have a working catalogue open, you can clone from the desktop.
**Connect to Server…** is unavailable on Home.

1. Choose **Server → Connect to Server…**.
2. Enter the **Server address**, for example `http://nas:8080` (or `http://127.0.0.1:8080` when testing on the same computer).
3. Click **Choose local file…** and select a new `.icatalog` filename in an existing local folder.
4. Click **Clone**. The app shows progress, downloads and verifies the catalogue, then opens the new replica. Click **Close** to browse and edit it.

The catalogue you previously had open is preserved. Existing destinations are refused even if the native save picker offers to replace them. Errors keep your address and chosen path so you can correct the problem and retry. A successful clone remembers the server address for this local catalogue.

Clone downloads a consistent copy while the server remains running, verifies it, preserves its catalogue identity and records the starting point for your future edits. It reports the catalogue ID, generation and download size. The resulting local replica is ready to use immediately: **do not run `init` or copy a file first, and no separate first sync is required.** Your first edits after cloning will be uploaded by your next ordinary sync.

The destination directory must already exist. Clone refuses an existing destination, including an empty file, symlink, SQLite sidecar, leftover sync recovery companion or folder-operation journal, and rejects the bare `:memory:` path before connecting. Choose another filename if you already have local work; use `sync` to update an established replica. A failed download or validation leaves no new destination file, so you can correct the reported problem and retry. Clone does not upload anything or modify the server catalogue. An unreachable server makes clone fail rather than reporting a successful deferred sync.

Repeat this section for each additional client. Each computer uses its own local SQLite file; clients do not open the main file over SMB/NFS. With an external preview store, the download includes catalogue data and small thumbnails; larger previews can be fetched later. Embedded preview bytes travel inside the catalogue.

CLI commands still require `--url` each time. Desktop connection settings are local to that catalogue filename and are not sent to the server.

## 4. Alternative: copy an existing server catalogue, then sync

To seed a client manually, follow [Copy an authoritative catalogue](development.md#copy-an-authoritative-catalogue).
Stop writers, preserve the source directory and finish recovery on the
original machine before copying the database to an unused local filename.
Restart the service afterwards. Never overwrite a client with unsynced edits.
An unrelated empty catalogue created with `init` lacks the server's identity.

Before editing a manually copied catalogue, open it in the desktop, choose **Server → Sync…**, enter the address, and acknowledge the first-sync message before clicking **Sync now**. The acknowledgement is required because unknown local edits are backed up rather than uploaded. Alternatively, close the desktop app and run:

```sh
icatalog sync "$HOME/Pictures/iCatalog/Library.icatalog" --url http://nas:8080
```

If the file changes while the desktop Sync dialog is open or the replica
loses its baseline, reopen the intended catalogue. Sync stops before treating
it as a first sync (D182).

The first sync installs the current server state and saves the previous local
file in a timestamped backup such as `Library.rejected-20261031T120000Z.icatalog`.
The same policy applies to copies last synced with the older protocol.

**Keep the backup if you edited this copy before its first sync.** Without a
baseline, iCatalog uploads no edits and creates no conflict session for them.
Inspect a copy of the backup, identify the assets and Collections you changed,
then re-enter the edits you want in the new replica and sync again. Check the
identity of each item because numeric IDs can differ between copies.

In the desktop, an asset remains selected only if its stable identity is present in the downloaded catalogue; a reused row number cannot select a different asset (D87). After server state is installed, a folder or device view returns to All because its previous location may not identify the same place on the server. An offline attempt keeps the current view.

The `rejected` filename is also used for backups made during successful syncs; it does not by itself mean edits were rejected. Keep backups until you have checked the result.

This backup-first setup applies to manual copies. A catalogue created by `clone` already has its starting point recorded and can be edited straight away.

## Everyday use

1. Open your local catalogue and choose **Server → Sync… → Sync now** to fetch the latest catalogue. The server address is filled in after your first desktop connection or sync attempt; CLI-created replicas need the address entered once.
2. Close the results dialog. Browse, rate, assign categories, add or remove keywords, and create or edit manual and Smart Collections.
3. Choose **Server → Sync… → Sync now** again to send your edits and receive the latest server state. The current view and inspector refresh automatically.

The dialog shows the command result, backup paths and any conflict keys in selectable, scrollable text. If you see `sync deferred`, the server may already have accepted edits. [Retry and check the result](#read-the-sync-result). Wait for an operation to finish before closing the app. There is no cancellation during transfer or automatic startup/background sync.

For CLI use, close the app, run `icatalog sync … --url …`, then reopen it. Supply `--url` on every CLI invocation. Sync is explicit, so other computers see your changes after they run their own sync.

**Settings… → Sync — current catalogue** lets you save the server address and
connection options without starting a sync. Close, X or Escape discards unsaved
connection changes. Editing the address clears security paths and the opening
check in the draft; saving commits those changes.

The desktop remembers the URL and options in a versioned, catalogue-ID-bound `<catalogue>.sync.toml` file beside the local catalogue, using bounded, atomic replacement. **Remember token and CA file paths on this computer** opts in to saving absolute token/CA paths. Token contents are never stored. The required-sync marker comes from the recovery journal. Choosing to browse read-only lasts for the current session. The settings file stays local. Existing `.sync-url` files migrate with check-on-open and security-path remembering disabled. If saving settings fails, the dialog reports it separately and the completed sync still stands. The app reports malformed or wrong-catalogue settings without applying them.

### Moving or renaming a replica

Finish pending sync, conflict resolution and recovery **at the original path**.
If recovery is blocked, preserve the directory in place. Recent recovery
records refer to backups by absolute path. Moving only the catalogue and
settings can hide pending uploads, required sync and saved choices.

Close all writers and back up the directory. Move the catalogue together with
its `.sync-state.sqlite` journal, `.sync.toml` settings and any external previews.
When renaming, change the catalogue part of each companion filename too.
For example, `Old.icatalog.sync-state.sqlite` becomes
`New.icatalog.sync-state.sqlite`. Keep backups until you verify the new copy.

### Optional check when opening

In **Settings… → Sync — current catalogue**, enable **Check for updates when opening**
and choose **Save connection settings** to check this local
catalogue against its saved server when you next open it. The check runs for a
tracked replica after checking local recovery state; an untracked catalogue
skips it. The check does not replace the catalogue. If it finds server changes
or pending local edits, choose whether to sync now or continue browsing
read-only. Saved conflicts or an interrupted replacement instead open a
read-only recovery banner with a **Resolve conflicts** or recovery action.
Read-only mode disables catalogue edits but leaves sync and recovery available.
When sync is not required, **Edit this copy** in the status area resumes local
editing. A required-sync marker cannot be cleared this way.

An opening check that needs a token or private CA requires **Remember token
and CA file paths on this computer**. If you prefer to keep paths only for
the current session, leave the opening check off and select the files in
**Server → Sync…** when you connect.

If the server is unreachable before a required sync has succeeded, the copy
stays read-only until you can sync. If no sync was already required, an
unreachable check reports the problem and you can keep working offline. A
successful conflict-free sync clears the required marker.

### Resume an interrupted sync

Opening iCatalog checks the local recovery journal but does not retry a
transfer or install a staged snapshot automatically. The desktop shows the
recovery phase and offers the action that matches it: **Resume interrupted
sync** for `snapshot_ready`, **Sync now** for `retry` or `applied`, and **Apply
saved choices and sync** for `applying`.

For CLI use, inspect the phase first:

```sh
icatalog sync-resolve Library.icatalog --action list
```

For `snapshot_ready`, explicitly verify and resume the staged local replacement:

```sh
icatalog sync-resolve Library.icatalog --action recover
```

This checks the staged digest, catalogue identity and generation. Before
installation, the active file must still match the preserved backup byte
for byte. If they differ, keep both copies and the journal for inspection.
Recovery installs the staged snapshot (or confirms that it was already
installed). It does not contact the server or upload edits. Reopen the catalogue
in iCatalog after recovery. For `retry` or `applied`, run an ordinary `sync`
with its server URL and any required security files. For `applying`, repeat
`sync-resolve --action apply --session-id <session> --url <server>` with the
session ID returned by `list`. These actions are explicit; opening the
catalogue and read-only checks never restart the transfer.

If the local catalogue disappears or is empty while desktop sync is running,
reopening reports an error and leaves the file absent or empty. Restore the
catalogue from a backup, then use **Reopen catalogue**; recovery does not
initialise a replacement file (D75).

| Change | Where to make it |
|---|---|
| Rating, category, keywords | Any established client copy or the server, including photos with captions or credits; those text fields are preserved |
| Collection creation, rename, conversion, Smart rules, manual membership | Any established client copy or the server |
| Import new media, rescan files, refresh extracted metadata | Server |
| Generate or remove larger previews or change their storage mode | Server |

Import and Update are disabled on client copies. Original media is not copied by sync. Client copies support Collection deletion (D125) and [conversion between manual and Smart Collections](development.md#manual-and-smart-collections) (D231). Update the server and clients together before converting.

You can also make user edits through the CLI. First inspect your local asset and Collection IDs:

```sh
icatalog list "$HOME/Pictures/iCatalog/Library.icatalog"
icatalog collection "$HOME/Pictures/iCatalog/Library.icatalog" list
```

For example, if the chosen asset has ID `3`:

```sh
icatalog edit "$HOME/Pictures/iCatalog/Library.icatalog" --id 3 --rating 5 --keyword Favourite
icatalog collection "$HOME/Pictures/iCatalog/Library.icatalog" create --name "To print"
icatalog sync "$HOME/Pictures/iCatalog/Library.icatalog" --url http://nas:8080
```

Use the IDs from the current local catalogue, including when editing Collection membership. Full CLI examples are in the [development guide](development.md#4-driving-the-cli).

## Read the sync result

| Output | Meaning and next action |
|---|---|
| `cloned catalogue …` | New local replica created and ready to edit. Subsequent updates use `sync`. |
| `initial sync: …` | Starting state established. Keep the printed backup if the old local copy contained edits. |
| `already up to date …` | Nothing needed sending or downloading. |
| `push: accepted …` | Your supported edits were accepted and the local catalogue refreshed. |
| `pull: local copy updated …` | The server snapshot was downloaded and the previous local copy backed up. |
| `conflicting user edits preserved in backup …` and `conflict: …` | Some edits need reconciliation. Read the recovery steps below. |
| `sync deferred: …` | The connection failed. The server may have committed the upload before the reply was lost. Retry sync when connected and check the affected records. |

Keep the replica and its `.sync-state.sqlite` file together. Retry with the
updated client. It remembers which records it tried to upload (D172). If
you undo an edit while offline and the server has a different value, review
the conflict and choose **Local** to keep your undo. For attempts made by
older clients, retry unchanged before undoing or editing those records again.

Read the output even when the command exits successfully: deferred sync and reported conflicts are normal results, not proof that every edit reached the server. Keep the backup paths printed by sync until you have checked the result.

Use the real catalogue file path for sync. A symlink is refused; on Unix and
Windows, a catalogue with multiple hard links is also refused. Replacement would leave
the other pathname stale (D74/D81).

Both computers need protocol v2 and compatible catalogue schemas. When both
support incremental sync, iCatalog reuses matching parts of your local
catalogue and downloads the rest. Sync downloads the full catalogue when a
compatible server lacks incremental support, there is little to reuse or the
server's temporary copy expires. The result reports the transfer method and
download size. Clone and the first sync of a manually copied catalogue
download a complete copy.

## Working offline

After cloning or the first successful sync of a manual copy, you can browse
stored thumbnails and metadata offline. You can edit annotations and
Collections unless a required sync or recovery has made the desktop read-only.
Keep the journal with the catalogue and run sync again when connected.
Pending edits survive closing and reopening the app.

Two clients can work independently offline. Edits to different assets or Collections normally both succeed. Changes to the same asset's rating, category or keyword set can conflict, even when the two people changed different fields. Name, rules and membership changes within one Collection are also treated as one unit for conflict detection.

When you convert a Smart Collection to manual, the client saves every
asset matching the rules on that copy at that time. Sync sends that list
even if ratings or keywords on another computer have since changed.
Converting a manual Collection to Smart sends the new rules. Each copy
then shows matches from its own catalogue.

You can delete a Collection while offline. Its assets and other Collections
remain. On the next explicit sync, deletion succeeds if the server Collection
still has the revision you started from. If it changed, recovery shows an
`existence` choice: **Delete Collection and server changes** deletes the
Collection after reviewing the server values; **Keep server Collection** keeps
it. The backup preserves the local state. You also get this choice if the
server received a new Collection, the reply was lost and you deleted it
locally before retrying. Check its name and members before choosing.

## Recovering conflicting edits or pre-first-sync work

For edits made before a manual copy's first sync, follow the
[backup instructions](#4-alternative-copy-an-existing-server-catalogue-then-sync).

### If a conflicting Collection is absent from the server

A Collection you edited offline may have been deleted on the server. The
server can also reject a new manual Collection if one of its members is
no longer in the catalogue. Sync saves your local catalogue in a recovery
backup and shows the server catalogue in the active replica.

1. Check the Collection name, stable ID and saved members or Smart rules.
   Use **Open recovery backup read-only** to inspect the complete draft.
2. Choose **Accept server absence**. This keeps the Collection out of the
   active replica. The full draft stays in the backup.
3. Resolve any other conflicts and select **Apply choices and sync**.

In the CLI, follow the [session steps below](#if-sync-reports-conflict-keys-and-a-backup)
with the Collection key. For example, substitute the actual session ID and UID in
`icatalog sync-resolve Library.icatalog --action choose --session-id SESSION --key 'collection:UID' --field existence --choice server`.
Use the returned session ID for the next action.

Keep the backup. To bring the Collection back, create a new one after sync
and use the backup to restore its rules or add the members still available.
If an older client stopped before creating a backup, preserve the replica
and its companion files and retry sync with the updated client.

### If sync reports conflict keys and a backup

Finish reviewing and applying the saved choices before editing an affected
asset or changing or deleting an affected Collection. The CLI still allows
edits to other records during review. Once the choices have been applied
locally, retrying the transfer preserves later edits.

The active local catalogue now shows the server state. Your draft survives in the backup identified by the output, and a recovery journal stores both sides and any choices beside the catalogue. Other non-conflicting edits from the same sync can still be accepted. The desktop shows each asset by filename and each Collection by name, alongside its stable key. It shows changed fields with both values and the values that match on both sides as read-only shared context. Conflicts are paged, with previous/next controls; the desktop shows the current position. Keyword sets and manual Collection membership also allow a combined choice.

Both the desktop and CLI (including `show`) display at most five entries
from a keyword or member set and can shorten long values. Matching previews
can hide differences. Before choosing, compare the active replica for the
server version with your local draft using **Open recovery backup read-only**
in the desktop. For Smart rules, use **Full rules**.

If one copy is Smart and the other is manual, choose which complete
definition to keep. You can choose the name separately. For example, to
keep your local rules and a server rename, choose **Keep your Smart rules**
and the server name. In the CLI choose `--field type --choice local`
and then `--field name --choice server` with the updated session ID.
If a member of your frozen list is missing, choose the server definition
and use the backup to recover any surviving additions. Recheck the type
choice if you previously reviewed it with an older client.

If the server removed an asset belonging to an existing manual Collection,
**Local** and **Combined** can include the missing asset. If Apply reports
an absent member, choose **Server** for membership, apply, then use the
backup to re-add any surviving local additions and sync again.

1. Keep the backup file and note the reported conflict keys. They are stable identities, which may differ from the numeric IDs shown by `list`.
2. In the desktop conflict recovery view, inspect each field's local and server value and choose **Local**, **Server** or **Combined** where offered. Choices persist if the app closes.
3. Choose a value for **every differing field** across all pages. Then choose **Apply choices and sync**. iCatalog applies the choices together and retries sync. If the retry fails, keep the backup and journal and retry after fixing the reported issue.

For CLI recovery, start with a page of conflicts:

```sh
icatalog sync-resolve Library.icatalog --action list --page 0 --page-size 50
```

The output includes a session ID, total and page counts, readable asset/Collection names, differing local/server values, saved choices, and shared fields. Request `--page 0` for the first page, displayed as page 1. The default `--page-size` is 50 and it accepts 1–200. Start with that ID. After each `choose`, use the ID it prints for the next command.

```sh
icatalog sync-resolve Library.icatalog --action show --session-id SESSION --key 'asset:UID'
icatalog sync-resolve Library.icatalog --action choose --session-id SESSION --key 'asset:UID' --field rating --choice local
icatalog sync-resolve Library.icatalog --action apply --session-id UPDATED_SESSION --url https://nas:8443
```

Use `--action choose` for every differing field, with `--choice local`, `server` or `combined` where offered. The combined choice is supported for keyword and manual member sets. Include the latest `--session-id` for later pages. If another editor changes a choice, reload the list and review all saved choices before applying. `apply` also accepts `--token-file` and `--ca-file`, applies all saved choices transactionally and immediately retries sync. The journal is stored in `<catalogue>.sync-state.sqlite` and remains available after a failed attempt. Replacing the current copy with a stale backup can reproduce the same conflict.

If the server removed an asset you edited offline, review the saved rating,
category and keywords alongside the backup path. Choose **Accept server deletion**
and then **Apply choices and sync**. In the CLI, use `--field existence
--choice server` with the asset key and session ID, then run `apply`.
The active replica follows the server catalogue and your offline annotations
remain in the backup. The original media file may still exist. Keep the backup
and use an updated client until recovery completes.

To map a conflict key to a filename or Collection name, use the optional
read-only queries below with the separate `sqlite3` command. Replace the
paths and use the part after `asset:` or `collection:` as the UID. For an
asset deleted on the server, look in the backup. For a Collection deleted
locally, its row exists only on the server side, in the active replica.

```sh
sqlite3 -readonly "/path/to/Library.rejected-TIMESTAMP.icatalog" <<'SQL'
SELECT id, name, path FROM asset WHERE uid='ASSET_UID';
SQL
sqlite3 -readonly "/path/to/Library.icatalog" <<'SQL'
SELECT id, name FROM collection WHERE uid='COLLECTION_UID';
SQL
```

For complete sets, run the relevant query against both files, substituting
each path for `FILE` and the same UID in both queries.

```sh
sqlite3 -readonly FILE <<'SQL'
SELECT k.name FROM asset a JOIN asset_keyword ak ON ak.asset_id=a.id JOIN keyword k ON k.id=ak.keyword_id WHERE a.uid='ASSET_UID' ORDER BY k.name;
SQL
sqlite3 -readonly FILE <<'SQL'
SELECT a.uid,a.name FROM collection c JOIN collection_asset ca ON ca.collection_id=c.id JOIN asset a ON a.id=ca.asset_id WHERE c.uid='COLLECTION_UID' ORDER BY a.uid;
SQL
```

If a UID contains a single quote, double that quote inside the SQL string. Keep the quoted `'SQL'` delimiters in these shell examples to prevent shell expansion. Ordinary iCatalog use does not require `sqlite3`.

## Updating the server's media

On the server, rescan each imported root where you added or changed media.
Use the same path you supplied to Import to include new subfolders and
sources that were empty at import time.

```sh
icatalog update "$HOME/iCatalog/Library.icatalog" --path "/path/to/photos"
```

Without `--path`, Update scans only folders already holding catalogued files.
It does not descend into new subfolders. Desktop **Catalogue → Update** has
the same scope.

Import a separate media root with `icatalog import … --path …`. If you use
larger previews, generate them again after updating.

```sh
icatalog previews "$HOME/iCatalog/Library.icatalog" generate
```

Clients receive the catalogue changes on their next sync. Generate reports unavailable, changed or unsupported source files; make sure the originals are accessible and run Update before retrying changed files.

## Larger previews

Use `icatalog previews <catalogue> status` on the server to see its storage mode and count. `external` stores JPEG files beside the catalogue; `embed` copies referenced preview bytes back inside SQLite for a portable file. Conversion verifies the bytes before committing and retains external files afterward.

In Grid or List, select one image and press **Space** to open its stored preview.
If the image has only a thumbnail, Space leaves the viewer closed. You can
always double-click the image or choose **View preview** in its context menu
to check preview availability.

With several images selected, press **Space** to browse them in the order
shown in Grid or List. The carousel starts on the focused image if it belongs
to the selection, otherwise on the primary image. Use the **Left** and **Right**
arrow keys or click the triangles on either side of the preview. Going
past the last image returns to the first. A missing preview still has a place
in the carousel. You can move on or use the available actions for that image.
Closing the viewer preserves your selection.

The filename appears directly below the image. Hover over a shortened name
to see it in full. The count at the bottom of the dialog shows your position
in the carousel.

**Fit** centres the whole stored preview in the viewing area. **100%** shows
one image pixel per display pixel. The image stays centred wherever it fits,
and you can scroll to see the rest. Choose **Close** or press **Escape** to return
to browsing. The viewer works offline with embedded or cached previews,
including in read-only catalogues. Opening it never reads original media.
Stored previews are at most 1920 pixels on the long edge.

On a standalone catalogue or on the server with the originals available, choose one of these desktop actions.

- **Catalogue → Generate Previews for Entire Catalogue** includes every asset, even when a search or Collection shows only part of the catalogue.
- Select one or more items in Grid or List, then right-click and choose **Generate preview** or **Generate previews**.
- In the viewer, choose **Generate preview** if offered for a missing preview, failed checksum or invalid header or dimensions. The viewer reloads the image after successful generation.

Generation can reuse a preview whose checksum and header pass even if its pixels fail to decode. See [preview cache checks](media-support.md#preview-cache-checks). **Protect originals** can stay enabled. The progress display offers **Cancel**, which rolls back catalogue changes. External cache files already written may remain. Review batch counts in **Catalogue → Last scan result**. For unavailable images, check that the drive is connected and run **Update** if the originals have changed.

To remove previews, select items in Grid or List, right-click and choose **Remove preview…** or **Remove previews…**. For every item, choose **Catalogue → Remove Previews from Entire Catalogue…**. Review the scope and choose **Remove**. The status bar reports how many previews were removed. You can now open the viewer to test generation again.

Removal keeps your originals, grid thumbnails and annotations. External preview files remain on disk because other catalogues may share them. You need access to the originals to generate previews again. Server changes reach replicas on the next sync.

On a replica, sync after generating previews on the server. If an external preview is not cached, open it in the desktop and choose **Fetch preview**. The viewer offers token and CA file pickers when needed; selections for that preview stay in the dialog. Fetching is available for an editable replica with a configured server address. A catalogue opened read-only, or awaiting a sync check or recovery, can still view cached previews but cannot fetch new bytes. The fetch only downloads that preview; it does not send pending edits or refresh catalogue data.

The CLI remains available when the desktop fetch is unavailable or a script needs the preview:

```sh
icatalog sync "$HOME/Pictures/iCatalog/Library.icatalog" --url http://nas:8080 --preview "<64-character SHA-256>"
```

Replace the placeholder with the desired preview's hash; in an external server store, it is the filename without `.jpg`. Run ordinary catalogue sync first so the local copy knows that preview. Valid cached bytes are reused. Generating and converting previews happens on the server, where the originals are available.

## Troubleshooting

| Problem | What to check |
|---|---|
| HTTP 401 | Select the correct token file for this server; after token rotation, update the client copy. Local edits remain pending. |
| TLS/certificate error | Use the certificate's hostname, check expiry and the machine clock, and select the correct private CA file if needed. Never bypass verification. |
| Clone cannot install the downloaded file | Ensure the parent directory is writable and the local filesystem supports hard links; check whether a completed catalogue already exists before retrying. |
| Catalogue download returns HTTP 500 | Check the server terminal. Its catalogue or containing folder may have been moved, trashed or become unwritable while the service kept an old SQLite handle open. Stop the service, restore the catalogue to an existing writable folder, and restart `serve` with its correct path; then retry Clone. Do not initialise a replacement over an existing catalogue. |
| Clone destination already exists | Choose a new filename, or use `sync` for an existing replica. Do not delete a catalogue or its sidecars to force clone over local work. |
| Server unreachable / sync deferred | Service still running, correct hostname/IP and port, firewall access, and a LAN `--bind` address rather than the default localhost-only listener. |
| Catalogue ID mismatch | The client must start from the server's catalogue. Preserve the existing file and use `clone` at a separate local path. Do not change IDs to force two unrelated catalogues to match. |
| Protocol version error | Upgrade both server and client to builds supporting protocol v2. |
| Database locked or old-connection error | Close the desktop app and other tools using that local catalogue, then retry and reopen the app. |
| Import/Update unavailable on a client | Run those commands against the main server catalogue. |
| Backup, disk-space or download verification error | Keep the current local file and existing backups, resolve the reported problem, then retry sync. Avoid copying an unverified download over your catalogue. |

For implementation details, transfer limits and exact recovery guarantees, see the [sync protocol reference](sync.md).

For unattended bare-metal Linux hosting, see the [systemd service setup](nas-service.md). The supplied unit uses a dedicated account, token authentication and a loopback listener; the optional HTTPS drop-in supports remote clients.
