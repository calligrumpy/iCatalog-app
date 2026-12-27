# <img src="packaging/icons/app-icon.svg" alt="" width="40" height="40" align="top">&nbsp;iCatalog

**Browse and organise your photos and artwork even when your drives are offline.**

Leave the originals on your external drives or NAS. iCatalog stores thumbnails and metadata locally, so you can search your library, rate images, add keywords and build Collections on your laptop. When you reconnect, you can [sync your edits across computers](#sync-between-computers).

![iCatalog Grid view showing photos and artwork with the selected photo’s metadata and rating in the Details panel](docs/images/icatalog-gridview.png)

<details>
<summary>List view</summary>

![iCatalog List view showing thumbnails alongside filenames, ratings, dimensions and camera settings](docs/images/icatalog-listview.png)

</details>

[Get started](#get-started) · [Features](#features) · [Sync](#sync-between-computers) · [Development setup](#development-setup) · [Project status](#project-status)

## Features

- **Organise and find media.** Import directories into a source and folder tree, browse thumbnails or a list, search by name, path and generated description, and filter by metadata, ratings, categories, keywords and Collections. Rescan with **Update** when files change.
- **Search image content.** In the optional [semantic search prototype](docs/development.md#semantic-search), SigLIP 2 ranks indexed previews for queries like “peaks reflected in a lake”. Adjust sensitivity to filter weak matches and select an image to see why it appeared. The index travels with the catalogue. Search runs locally after a one-time model download.
- **Try local image descriptions.** The [prototype](docs/development.md#local-image-descriptions) generates searchable English text from stored previews on your computer. [SmolVLM-500M-Instruct](docs/description-comparison.md) is the default captioner. You can also choose BLIP Base or Florence-2 Base FT. Generation requires a feature-enabled build and a one-time model download.
- **Keep your edits in the catalogue.** Add ratings, one of ten color categories and keywords without changing the original files. Manual Collections group chosen assets; Smart Collections use nested All/Any rules and show a live match preview.
- **Browse useful previews.** iCatalog stores grid thumbnails and can generate larger JPEG previews for common raster formats, HEIC and AVIF stills, camera RAW files and selected creative documents. See [Supported Media Formats](docs/media-support.md) for extensions and preview limits.
- **Work locally or with a NAS.** A standalone catalogue needs no server. For a shared library, each computer has a local SQLite copy, while an optional NAS service supplies catalogue updates and receives annotation and Collection edits. Sync is explicit and reports conflicts for recovery.
- **Use the desktop or CLI.** The native egui app provides browsing, editing, Collection controls and sync dialogs. The `icatalog` CLI supports the same catalogue actions and can run headlessly on a NAS.

## Get started

Download packaged builds from [GitHub Releases](https://github.com/calligrumpy/iCatalog-app/releases), or [build from source](#development-setup). New catalogues normally use the `.icatalog` extension; existing `.sqlite` catalogues remain supported.

**Desktop:** launch `icatalog-ui` to see New, Open and recently opened catalogues. Create a catalogue, then use **Catalogue → Import…** to select a media directory. Open an existing catalogue by passing its path to `icatalog-ui` or choosing **File → Open…**.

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

Run `icatalog serve` against an existing catalogue on the machine that can access the original media. Use `icatalog clone` to create a local replica, then sync explicitly from the desktop app or CLI. Replicas send ratings, categories, keywords and Collection edits; media files are never uploaded. A failed transfer preserves local work, and conflicts have an explicit recovery flow.

Start with the [sync user guide](docs/sync-user-guide.md) for server setup, HTTPS and token options, cloning, everyday use and recovery. The [NAS Docker guide](docs/nas-docker.md) and [systemd guide](docs/nas-service.md) cover deployment.

## Development setup

Install Git and [Rust through rustup](https://rustup.rs/). The repository pins Rust and its formatting, linting and editor components in [`rust-toolchain.toml`](rust-toolchain.toml); rustup installs that toolchain when you run Cargo from the repository root. Install the native build tools for your platform:

- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Ubuntu/Debian desktop:** `sudo apt-get update && sudo apt-get install -y build-essential pkg-config libxkbcommon-dev libwayland-dev libgtk-3-dev libvulkan1 mesa-vulkan-drivers`.
- **Windows:** Visual Studio C++ Build Tools with the **Desktop development with C++** workload and a Windows SDK. Windows ARM64 also needs the MSVC ARM64/ARM64EC tools and LLVM/Clang. For workspace tests, install PowerShell 7 and check that `pwsh --version` works on your PATH. See the [platform details](docs/development.md#1-prerequisites).

Clone the repository, then run these commands from its root:

```sh
git clone https://github.com/calligrumpy/iCatalog-app.git
cd iCatalog-app
rustup show active-toolchain
cargo run -p icatalog-cli -- --help
cargo run -p icatalog-ui
```

The desktop app opens its Home screen without creating a catalogue. Run `task test` for the workspace tests or `task ci` for the full pre-submission gate. Both run unit and integration tests concurrently, followed by doctests. The full gate also checks formatting, Clippy and the patched HTTP dependency.

[go-task](https://taskfile.dev) is optional for everyday work. You can run the workspace tests directly with `cargo test --workspace`. Task also provides the `task ui:run` and `task cli:run -- <args>` launch shortcuts. Read the [development guide](docs/development.md) for focused tests, debugging and platform notes, and [`AGENTS.md`](AGENTS.md) for architecture and contribution rules. The optional `samples/` media submodule is only needed for [corpus tests](docs/media-corpus.md).

## Under the hood

iCatalog is a native, open-source media catalogue. It’s a clean-room rebuild of the discontinued iView Media Pro organiser and its Expression Media / Phase One Media Pro lineage.

The Rust workspace includes the [`ivc` research crate](ivc-file-research/) for studying the legacy format and separate app crates for SQLite storage, media decoding, command execution, sync, CLI and native UI. Every catalogue action is a command, so the desktop and CLI share behaviour. SQLite transactions, bounded media decoding and verified sync snapshots protect catalogue data. See the [architecture](docs/architecture.md), [schema](docs/schema.md) and [sync protocol](docs/sync.md) for details.

## Project status

iCatalog is under active development. Desktop and CLI cataloguing, manual and Smart Collections, stored previews, and explicit local-copy sync are implemented. **Importing legacy `.ivc` / `.mpcatalog` catalogues is not yet available**, although format research and a parser exist. The browser/wasm app is also planned, not shipped. See the [roadmap](docs/roadmap.md) for current gaps and priorities.

Contributions and bug reports are welcome. Please include your operating system, the iCatalog version, the command or UI action, and steps to reproduce the issue. Do not attach personal media or private catalogues to public reports. Development conventions are in [`AGENTS.md`](AGENTS.md), and third-party notices are in [`ATTRIBUTION.md`](ATTRIBUTION.md).
