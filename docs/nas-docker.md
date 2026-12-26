# Run iCatalog in a NAS container

The container runs the existing `icatalog` CLI and HTTP sync service. Each desktop
keeps its own local catalogue. On a new client,
[clone and open a replica](sync-user-guide.md#3-clone-a-local-catalogue-on-each-client).
Clients never open the NAS SQLite file over a network share.

Images can be built for Linux x86-64 (`linux/amd64`) and ARM64 (`linux/arm64`).
There is no published container registry image yet; build locally or load an image
built for your NAS architecture. For a networked NAS, use
[automatic HTTPS](#automatic-https-for-a-private-nas) with the secure Compose
override. The base file alone serves unauthenticated HTTP. It publishes to
loopback by default, but the example `.env` selects a LAN address.

## Build the image

On native Linux of the NAS's architecture, install the [NAS build prerequisites](development.md#8a-static-nas-cli-builds-d58)
and a container engine with Compose support. From the repository root, for ARM64:

```sh
task nas:build -- aarch64-unknown-linux-musl
task docker:build -- aarch64-unknown-linux-musl icatalog:local
task docker:test -- icatalog:local
```

Use `x86_64-unknown-linux-musl` on x86-64. These commands reuse the locked static
CLI build and verify its ELF architecture and absence of dynamic dependencies.
The image contains the CLI, licence notices and empty mount directories, with no
shell, compiler or desktop libraries. Its build context contains only those files; catalogues,
media and the repository are not sent to the image builder.

`ICATALOG_CONTAINER_ENGINE=podman` selects Podman for the build and container tests.
The standard Compose example below uses Docker Engine; the rootless variant uses
Podman Compose. `CARGO_TARGET_DIR` is honored;
`ICATALOG_DOCKER_BINARY=/absolute/path/to/icatalog` can select an extracted, trusted
NAS archive binary instead of a local build. Verify the archive against its
release `SHA256SUMS`, check out the matching release tag and confirm the
executable's `--version` before building. The image version
and licence notices come from the checkout. The ELF checker requires `readelf`
on the machine invoking `docker:build` and checks architecture and static linkage.
Neither task builds through CPU emulation.

To transfer an image from another Linux builder of the same architecture:

```sh
docker save --output icatalog-image.tar icatalog:local
# Copy icatalog-image.tar to the NAS, then run there:
docker load --input icatalog-image.tar
```

## Automatic HTTPS for a private NAS

Use an image built from this checkout and a stable DNS name or IP address
that your clients can reach. You need no public domain, Let's Encrypt account
or internet connection for certificate setup. The server issues one private
certificate for that name or IP and requires a shared token.

1. Start with the [base Compose file](../packaging/docker/compose.yml), your
   existing catalogue and media mounts, and the same service UID and GID.
   For a new catalogue, [create and import it](#create-and-import-a-catalogue)
   before starting the server. Keep the existing catalogue filename when
   upgrading. Stop any previous HTTP service for that catalogue.
2. Copy [compose.secure.yml](../packaging/docker/compose.secure.yml) beside
   `compose.yml` in the same service directory. As the service account, create
   a dedicated empty directory with `mkdir -m 700 "$HOME/icatalog-security"`.
   Keep it outside the media and catalogue trees. In the service directory's
   `.env`, set the following values once, substituting your own address and
   absolute path. `ICATALOG_BIND` selects the NAS interface. `ICATALOG_TLS_HOST`
   must match the address clients type, without scheme, port or brackets.

```dotenv
ICATALOG_BIND=192.168.1.20
ICATALOG_PORT=8080
ICATALOG_TLS_HOST=192.168.1.20
ICATALOG_SECURITY_DIR=/home/YOUR_USER/icatalog-security
```

3. Run these commands from the service directory. Check that `config` shows
   `--auto-tls-host`, `--security-dir` and the writable `/security` mount before
   starting. Keep both `-f` options on every Compose command, including upgrades
   and maintenance. Using the base file alone with `up` can switch back to HTTP.
   With Podman Compose use `podman-compose` in place of `docker compose`.

```sh
docker compose -f compose.yml -f compose.secure.yml config
docker compose -f compose.yml -f compose.secure.yml up -d
docker compose -f compose.yml -f compose.secure.yml logs --tail 100 icatalog
```

4. Confirm the listener reports HTTPS. Allow only intended clients through
   the NAS firewall. Privately copy **only `identity/client`** from the security
   directory to a protected local folder on each trusted computer. Keep both
   `ca.pem` and `sync.token` together. Anyone with the token has catalogue
   read and edit access. Keep `server-key.pem` on the NAS.
5. In **Connect to Server** or **Sync catalogue**, enter the URL first
   (for example `https://192.168.1.20:8080`). Open **Security settings**,
   select **Choose client folder…** and pick the local copy. Choose whether to
   remember the paths, then clone or sync. Existing replicas can keep their
   offline edits. For the CLI, supply `--ca-file client/ca.pem` and
   `--token-file client/sync.token` with the HTTPS URL.

The bind mount persists across container replacement. Back it up privately
with the service stopped. On Unix the generated directories use mode 0700
and files use 0600. Preserve those permissions on restore. If first startup
was interrupted or files are missing, restore the complete directory or select
a fresh empty one and distribute its new client folder. Existing files are
never overwritten by setup.

The certificate lasts 1,095 days. The CA signing key is discarded. Before
expiry or a change of hostname or IP, stop the service, select a new empty
security directory, adjust the host if needed and repeat steps 3–5. For a
token-only rotation, replace `identity/client/sync.token` with a
[new random token](sync-user-guide.md#secure-server-and-clients), retain private
permissions, restart and update the trusted clients' copies. No re-clone is
required. For existing certificates see [manual HTTPS](#enable-https-and-token-authentication).

## Container Compose on an x86-64 VM

The supplied [`compose.yml`](../packaging/docker/compose.yml) serves both Docker
and Podman deployments. For rootless Podman, set `ICATALOG_USERNS_MODE=keep-id`
so the service account can write its own catalogue directory. Run all commands
as that account, without `sudo`.
`podman compose` needs an installed Compose provider (`podman-compose` or Docker
Compose). To use the familiar `docker compose` spelling in the commands below,
make a shell alias:

```sh
alias docker=podman
docker compose version
```

Repeat the alias in each new interactive shell or add it to that account's shell
configuration. For scripts, use `podman compose` directly. See
[Podman's Compose instructions](https://docs.podman.io/en/latest/markdown/podman-compose.1.html)
for provider setup.

Build the static CLI as above or extract `icatalog` from the published x86-64
NAS archive. For the archive, [match the checkout to the release](#build-the-image),
then build from the repository root.

```sh
ICATALOG_CONTAINER_ENGINE=podman ICATALOG_DOCKER_BINARY=/absolute/path/to/icatalog \
  bash packaging/docker/build.sh x86_64-unknown-linux-musl icatalog:local
```

Create the catalogue directory on storage local to the VM. The photos must be
visible inside the VM at the path supplied below. Replace the example media
path and LAN address, then copy the supplied Compose and environment examples
to a service directory. Compose finds `compose.yml` and `.env` automatically:

```sh
mkdir -p "$HOME/icatalog-data"
mkdir -p "$HOME/icatalog-service"
cp packaging/docker/compose.yml "$HOME/icatalog-service/compose.yml"
cp packaging/docker/.env.example "$HOME/icatalog-service/.env"
```

Edit `.env` in the service directory: set the catalogue and media paths, the
VM's LAN IP address, and the account's numeric UID/GID (`id -u` and `id -g`).
Keep `ICATALOG_USERNS_MODE=keep-id` for rootless Podman. The example uses
`Library.icatalog`; keep the filename consistent in every command below.

The following walkthrough uses **unauthenticated HTTP**. For automatic HTTPS,
run only the one-off `init` and `import` commands here, then follow
[the secure startup steps](#automatic-https-for-a-private-nas) before `up`.
Run these from the service directory. `config` checks the resolved paths and
port; `init` is required only for a new catalogue. Import reads the media bind
mount.

```sh
cd "$HOME/icatalog-service"
docker compose config
docker compose run --rm icatalog init /catalogue/Library.icatalog
docker compose run --rm icatalog import /catalogue/Library.icatalog --path /media
docker compose up -d
docker compose logs --tail 100 icatalog
```

After adding photos to the mounted host directory, rescan the existing source
while the service is stopped:

```sh
cd "$HOME/icatalog-service"
docker compose stop icatalog
docker compose run --rm icatalog update /catalogue/Library.icatalog --path /media
docker compose start icatalog
```

The explicit `--path /media` matters when the catalogue was created before
photos were added: without any assets yet, a plain `update` has no existing
asset folders to scan.

For larger previews, run `previews ... external` followed by `previews ... generate`
with the same Compose `run --rm icatalog` prefix while the service is stopped,
then use `start`. These previews persist under the catalogue directory.
`podman-compose` 1.0.6 tries to create a second container when `up -d` follows
`stop`; `start` resumes the existing container.

Allow port 8080 through the VM and Proxmox firewalls for trusted clients. Use
`http://192.168.1.20:8080` to [clone and open a local replica](sync-user-guide.md#3-clone-a-local-catalogue-on-each-client).
**Server → Connect to Server…** requires an editable catalogue already open.
Use **Server → Sync…** after edits. This example has no HTTPS or authentication.
Keep its port off the public internet. Configure TLS
and a token as described below before protected remote access. On SELinux hosts,
assign suitable bind-mount labels for the catalogue and media directories.
Rootless Podman restart behavior after a VM reboot depends on its systemd setup;
verify that separately when moving beyond an initial test.

## Set paths and ownership

Run the following from the repository root. Replace the example directories with
existing absolute NAS paths. Create a dedicated catalogue directory owned by the
non-root account that will run iCatalog; that account must also be able to read
and traverse the media directory. Do not change ownership of an existing media
library just to match the image's default UID.

```sh
export ICATALOG_CATALOGUE_DIR=/srv/icatalog
export ICATALOG_MEDIA_DIR=/srv/photos
export ICATALOG_UID=$(id -u)
export ICATALOG_GID=$(id -g)
export ICATALOG_IMAGE=icatalog:local
```

The example assumes the current NAS account is non-root. Otherwise set the UID
and GID to the intended service account's numeric values. Create the catalogue
directory with that account, or have the NAS administrator grant it write access.
It needs write access to the directory as well as the SQLite file for journals,
snapshots and external previews. Media is mounted read-only at `/media`.
The supplied Compose service also sets `ICATALOG_READ_ONLY_MEDIA=true` for
`serve` and for one-off maintenance commands. This makes iCatalog refuse to
create or rename subfolders, move originals, or resume pending file operations.
Import, refresh, preview generation, catalogue edits and sync can still run
with the writable catalogue mount. The read-only media mount enforces filesystem
permissions independently.

Compose refuses missing host directories instead of creating them. Store these
variables in your service environment or an environment file and supply it with
`docker compose --env-file /absolute/path/to/settings.env -f packaging/docker/compose.yml …`.
Environment-file values use `NAME=value`, without `export`. Keep the host paths
absolute so they do not depend on Compose's project directory.

## Create and import a catalogue

For a **new** catalogue, explicitly initialize it, then import through the mounted
media path:

```sh
docker compose -f packaging/docker/compose.yml run --rm --no-deps icatalog init /catalogue/catalogue.sqlite
docker compose -f packaging/docker/compose.yml run --rm --no-deps icatalog import /catalogue/catalogue.sqlite --path /media
docker compose -f packaging/docker/compose.yml run --rm --no-deps icatalog previews /catalogue/catalogue.sqlite external
docker compose -f packaging/docker/compose.yml run --rm --no-deps icatalog previews /catalogue/catalogue.sqlite generate
```

The preview steps are optional. The whole catalogue directory is persistent,
including `previews/<sha>.jpg`. Startup never initializes a missing catalogue;
`serve` reports an error without creating a SQLite file. `init` remains explicit.

For an existing authoritative catalogue, follow the
[safe copy procedure](development.md#copy-an-authoritative-catalogue) on the
original machine to back up the directory and resolve interrupted writes or file
moves. Copy the closed catalogue and its external `previews` directory into the
mounted data directory. Compose defaults to `catalogue.sqlite`. If you use another
name, set `ICATALOG_CATALOGUE_FILE` and use the same name in maintenance commands.

Copying preserves stored media paths. If the catalogue references `/srv/photos`,
keep the media bind target at `/srv/photos` or reimport into a new catalogue
using `/media`. Keep those targets stable across container updates.

## Start, connect and maintain

For [automatic HTTPS](#automatic-https-for-a-private-nas), keep both Compose
files active as shown above. The following examples use the base HTTP setup
on a trusted LAN.

```sh
export ICATALOG_BIND=192.168.1.20
export ICATALOG_PORT=8080
docker compose -f packaging/docker/compose.yml up -d
docker compose -f packaging/docker/compose.yml logs --tail 100 icatalog
```

Inside the container the listener binds to `0.0.0.0:8080`; `ICATALOG_BIND` controls
the published host interface. Omit it to retain the loopback-only default. Allow
the selected port through the NAS firewall for trusted clients.

On each new client, [clone and open a replica](sync-user-guide.md#3-clone-a-local-catalogue-on-each-client)
using `http://192.168.1.20:8080`. If an editable catalogue is already open,
**Server → Connect to Server…** can clone to a new local file.

For a CLI round trip, replace `ASSET_ID` with an ID from the list before editing.

```sh
icatalog clone local.sqlite --url http://192.168.1.20:8080
icatalog list local.sqlite
icatalog edit local.sqlite --id ASSET_ID --rating 5
icatalog sync local.sqlite --url http://192.168.1.20:8080
```

See the [sync user guide](sync-user-guide.md) for offline edits and conflict recovery.

For a rescan, stop the service, run `update` once per imported root and then
restart. Substitute the recorded **container** path for `/media` in each run.
For example, use `--path /srv/photos` if you kept that target. The image
contains an empty `/media` directory even when photos are mounted elsewhere,
so scanning the default path can miss every change.

```sh
docker compose -f packaging/docker/compose.yml stop icatalog
docker compose -f packaging/docker/compose.yml run --rm --no-deps icatalog update /catalogue/catalogue.sqlite --path /media
docker compose -f packaging/docker/compose.yml run --rm --no-deps icatalog previews /catalogue/catalogue.sqlite generate
docker compose -f packaging/docker/compose.yml up -d
```

Compose injects an init process to forward stop signals. Committed edits and
previews survive stopping, removing and recreating the container; SQLite recovers
interrupted transactions on reopening. In-flight requests may need retrying.
`docker compose … down` removes containers and the project network while retaining
the bind-mounted catalogue and media. Back up the data directory with writers
stopped. To upgrade, stop the service, back up its data, load/build the replacement
image, then use `up -d --force-recreate` with the same mounts.

If using `docker run` directly, pass `--init` and
`--env ICATALOG_READ_ONLY_MEDIA=true`, mount the catalogue directory read/write
and media read-only, and select an appropriate `--user UID:GID`.
The image defaults to UID/GID `1000:1000`; it does not chown mounts or elevate
permissions. Its default command is `serve /catalogue/catalogue.sqlite --bind
0.0.0.0 --port 8080`.

## Enable HTTPS and token authentication

Prepare the certificate chain, unencrypted private key and random token using
the [secure sync instructions](sync-user-guide.md#secure-server-and-clients).
Mount their directory separately from media/catalogue data, read-only, with files
readable by the configured numeric UID. Do not bake secrets into the image.

Keep the configured catalogue filename when adding the TLS and token options
to the supplied Compose service. Use this `command` entry.

```yaml
command: [serve, "/catalogue/${ICATALOG_CATALOGUE_FILE:-catalogue.sqlite}",
          --bind, "0.0.0.0", --port, "8080",
          --tls-cert, /security/server-chain.pem, --tls-key, /security/server-key.pem,
          --token-file, /security/sync.token]
```

Add a read-only bind mount under the existing `volumes` list:

```yaml
- type: bind
  source: /absolute/existing/security-directory
  target: /security
  read_only: true
  bind:
    create_host_path: false
```

Keep the existing catalogue/media mounts, numeric user, init, read-only root,
capability restrictions and port mapping. Recreate the service with
`docker compose up -d` from the service directory to apply the changed
command and mount. Restart it after rotating secrets. Clients connect to
`https://<certificate-host>:<published-port>`
and select their token and, for a private CA, its public certificate. HTTPS trust
uses bundled roots or an explicit CA file, so the scratch image does not need an
OS certificate package. The default supplied Compose file itself stays in HTTP
mode until its command and security mount are changed.

## Verification

`task docker:test` uses disposable generated media and catalogues, an isolated
container network and no host-published port by default. To exercise the supplied
Compose service, set `ICATALOG_TEST_COMPOSE=1` and use the Docker CLI with Compose
v2. Leave `ICATALOG_CONTAINER_ENGINE` unset or set it to `docker`, even when
using Podman's Docker-compatible API. The Compose test uses an ephemeral
loopback port and its isolated network. It checks
startup failure without file creation, import, external-preview
generation/fetch, originals protection, read-only mounts, non-root
configuration, clone/edit/Collection sync, prompt signal handling and
fresh-clone persistence after replacing the server container. The secure
Compose test also copies the two client files, checks that TLS trust alone
does not grant access and authenticates again after service replacement.
On 2026-12-24, [NAS run 51581552318](https://github.com/calligrumpy/iCatalog-app/actions/runs/51581552318)
passed these HTTP and HTTPS checks on x86-64 and ARM64 at `22d9047`.
The Compose fixture uses the non-root host account for bind mounts so
the test can read private previews and client files. On a root runner
the container keeps its unprivileged default.

Run runtime checks on Linux-local storage visible to the engine. Local validation
passed on native ARM64 Linux and with the x86-64 application under emulation.
Compose v2.40.3 also passed using Podman's Docker-compatible API. Native Docker
and Compose lifecycle checks subsequently passed on both x86-64 and ARM64 in
[hosted run 43113311871](https://github.com/calligrumpy/iCatalog-app/actions/runs/43113311871)
at `a26a708` on 2026-11-11, including explicit up/stop/down/replacement checks. The Mac/libkrun shared
filesystem returned a SQLite I/O error editing a cloned fixture, so those checks
used the VM's native temporary storage instead.

On SELinux hosts, arrange appropriate bind-mount labels for the data and media
directories using your runtime's configuration. The automated Podman fixture
disables label separation only for its disposable test mounts; it retains the
numeric user, dropped capabilities and read-only restrictions. The supplied
Compose service keeps normal host labeling enabled.

The native x86-64/ARM64 `docker.yml` workflow builds and tests images without
publishing to a registry. The corresponding native static CLI builds, ELF checks,
archive extraction and catalogue creation/reopen checks passed in
[hosted run 43113311921](https://github.com/calligrumpy/iCatalog-app/actions/runs/43113311921)
at the same commit. Both NAS archives shipped in [v0.2.0](releases/v0.2.0.md).
Container registry publication remains open.

The TLS-enabled build at `f59b12b` passed both native architectures again on
2026-11-13: [container run 43439617255](https://github.com/calligrumpy/iCatalog-app/actions/runs/43439617255)
covers Docker round trips and supplied Compose up/stop/down/replacement checks.
These container fixtures use HTTP; the separate [NAS run 43439617184](https://github.com/calligrumpy/iCatalog-app/actions/runs/43439617184)
passed all 10 authentication/HTTPS and 27 sync integration tests per musl target,
plus static ELF, packaging and extracted-CLI checks. Both NAS archives were
uploaded as workflow artifacts, without release or registry publication.

Implementation references: [Docker USER and exec-form ENTRYPOINT](https://docs.docker.com/reference/dockerfile/),
[Compose bind mounts and init](https://docs.docker.com/reference/compose-file/services/).

For hosts where a container is unnecessary, the [systemd service guide](nas-service.md) provides a restricted native service and optional HTTPS configuration. D99 also passed both native architectures in [NAS run 43640244806](https://github.com/calligrumpy/iCatalog-app/actions/runs/43640244806) and [Docker/Compose run 43640244692](https://github.com/calligrumpy/iCatalog-app/actions/runs/43640244692) at `a117808` on 2026-11-14.

D105 images also retain Craft dependency and embedded-font/profile notices at
`/usr/share/licenses/icatalog/craft-libs/`. D232 adds the Heifer licence and
notice in `/usr/share/licenses/icatalog/heifer/`. The [D121 checks](development.md#current-platform-qualification-d121)
passed native x86-64 and ARM64 musl builds, synthetic media tests and
container lifecycle tests. Real-library benchmarking remains open.
