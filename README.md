# iCatalog

**A native, open-source media catalogue built in Rust.** iCatalog is a clean-room rebuild of the discontinued iView Media Pro organiser and its Expression Media / Phase One Media Pro lineage. It keeps your catalogue in SQLite, with a command-line interface, a desktop app and optional sync between local copies.

![iCatalog desktop showing a photo grid, Smart Collection, and media details](docs/images/icatalog-desktop.png)

[Get started](#get-started) · [Features](#features) · [Sync](#sync-between-computers) · [Build from source](#build-from-source) · [Project status](#project-status)

## Features

- **Organise and find media.** Import directories into a source and folder tree, browse thumbnails or a list, search by name and path, and filter by metadata, ratings, labels, keywords and Collections. Rescan with **Update** when files change.
- **Keep your edits in the catalogue.** Add ratings, colour labels and keywords without changing the original files. Manual Collections group chosen assets; Smart Collections use nested All/Any rules and show a live match preview.
- **Browse useful previews.** iCatalog stores grid thumbnails and can generate larger JPEG previews. It supports common raster formats, camera RAW previews and selected creative documents; [the media support guide](docs/media-support.md) lists the exact coverage and limits.
- **Work locally or with a NAS.** A standalone catalogue needs no server. For a shared library, each computer has a local SQLite copy, while an optional NAS service supplies catalogue updates and receives annotation and Collection edits. Sync is explicit and reports conflicts for recovery.
- **Use the desktop or CLI.** The native egui app provides browsing, editing, Collection controls and sync dialogs. The `icatalog` CLI supports the same catalogue actions and can run headlessly on a NAS.

## Get started

Download packaged builds from [GitHub Releases](https://github.com/giant-jungle-squirrel/iCatalog-app/releases), or [build from source](#build-from-source). New catalogues normally use the `.icatalog` extension; existing `.sqlite` catalogues remain supported.

**Desktop:** launch `icatalog-ui` to see New, Open and recently opened catalogues. Create a catalogue, then use **File → Import…** to select a media directory. Open an existing catalogue by passing its path to `icatalog-ui` or choosing **File → Open…**.

**CLI:** create a catalogue, import a directory, then browse it:

```sh
icatalog init photos.icatalog
icatalog import photos.icatalog --path /path/to/photos
icatalog list photos.icatalog
icatalog find photos.icatalog beach
icatalog update photos.icatalog
```

The CLI also provides `edit`, `collection`, `previews`, `preview`, `status`, `clone`, `sync`, `sync-check`, `sync-resolve` and `serve`. Run `icatalog --help` for command usage; [the development guide](docs/development.md#4-driving-the-cli) has more examples.

To see the installed version and check for a newer iCatalog release, choose **iCatalog → About iCatalog** on macOS or **Help → About** on Windows and Linux, then **Check for Updates**. You can also run `icatalog check-updates`. No catalogue is needed. Checks contact GitHub only when requested; stable installations check stable releases, while prerelease installations also check prereleases. The result links to the releases page for downloads; it does not install updates.

## Sync between computers

Run `icatalog serve` against an existing catalogue on the machine that can access the original media. Use `icatalog clone` to create a local replica, then sync explicitly from the desktop app or CLI. Replicas send ratings, labels, keywords and Collection edits; media files are never uploaded. A failed transfer preserves local work, and conflicts have an explicit recovery flow.

Start with the [sync user guide](docs/sync-user-guide.md) for server setup, HTTPS and token options, cloning, everyday use and recovery. The [NAS Docker guide](docs/nas-docker.md) and [systemd guide](docs/nas-service.md) cover deployment.

## Build from source

The repository pins its Rust toolchain in [`rust-toolchain.toml`](rust-toolchain.toml). From the repository root:

```sh
cargo run -p icatalog-ui
cargo run -p icatalog-cli -- --help
cargo test --workspace
```

Windows builds also require the Visual Studio C++ build tools and Windows SDK; see [prerequisites](docs/development.md#1-prerequisites). [go-task](https://taskfile.dev) is optional for shortcuts such as `task ui:run`, `task cli:run -- <args>` and `task ci`.

## Under the hood

iCatalog has one Rust workspace. The [`ivc` research crate](ivc-file-research/) studies the legacy format; the app crates separate SQLite storage, media decoding, command execution, sync, CLI and native UI. Every catalogue action is a command, so the desktop and CLI share behaviour. SQLite transactions, bounded media decoding and verified sync snapshots protect catalogue data. See the [architecture](docs/architecture.md), [schema](docs/schema.md) and [sync protocol](docs/sync.md) for details.

## Project status

iCatalog is under active development. Desktop and CLI cataloguing, manual and Smart Collections, stored previews, and explicit local-copy sync are implemented. **Importing legacy `.ivc` / `.mpcatalog` catalogues is not yet available**, although format research and a parser exist. The browser/wasm app is also planned, not shipped. See the [roadmap](docs/roadmap.md) for current gaps and priorities.

Contributions and bug reports are welcome. Please include your operating system, the iCatalog version, the command or UI action, and steps to reproduce the issue. Do not attach personal media or private catalogues to public reports. Development conventions are in [`AGENTS.md`](AGENTS.md), and third-party notices are in [`ATTRIBUTION.md`](ATTRIBUTION.md).
