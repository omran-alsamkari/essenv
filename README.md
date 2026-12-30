<div align="center">

<img src="src/assets/essenv-logo.svg" width="96" alt="Essenv logo">

# Essenv

**A local development environment manager for Windows: runtimes, web servers, databases, cache, search and object storage in one light, native app.**

[![Latest release](https://img.shields.io/github/v/release/omran-alsamkari/essenv?include_prereleases&label=release)](https://github.com/omran-alsamkari/essenv/releases)
[![Downloads](https://img.shields.io/github/downloads/omran-alsamkari/essenv/total)](https://github.com/omran-alsamkari/essenv/releases)
[![CI](https://github.com/omran-alsamkari/essenv/actions/workflows/ci.yml/badge.svg)](https://github.com/omran-alsamkari/essenv/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Windows 10 / 11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4)

**[Download](#download)** · **[Getting started](#getting-started)** · **[Features](#features)** · **[Build from source](#build-from-source)**

<img src="docs/screenshots/groups.png" width="860" alt="The Groups page: two stacks of servers and projects">

</div>

> [!NOTE]
> Essenv is in **beta** (0.1.0-beta). Expect rough edges, and please
> [open an issue](https://github.com/omran-alsamkari/essenv/issues) when something breaks.

## Why Essenv?

- **Native and light.** A Rust backend (Tauri 2) with a small React UI. When the window is closed, Essenv waits in the tray, and after a minute it frees the page's memory; your servers keep running.
- **Every version side by side.** Install PHP 8.5 and 8.6, Node 22 and 26, Python 3.13 and 3.15, and pick one per project. The default for new terminals is one click.
- **Stacks, not single services.** A *group* starts MariaDB + Nginx + your PHP 8.5 site together. Several groups can run at once, and stopping one leaves running what another still needs.
- **Official builds.** Runtimes and servers come from their official downloads, with checksums verified where they are published.
- **Nothing hidden, everything removable.** Everything lives in `%LOCALAPPDATA%\Essenv`. Every version, tool and server Essenv installs can be removed again from the app, including the PATH entries and environment variables it set.

## Features

### Groups: start your stack in one click

Make a group per project, such as *Shop* = MariaDB + Redis + Nginx with a PHP 8.5 site + a queue worker, and *API* = PostgreSQL + Nginx + a Python 3.13 app.

- Servers start first (databases, cache, search, storage), then web servers, then your sites and projects; Stop runs backwards.
- Pin a server to a version per group, or leave it on Default.
- A server two running groups share keeps running until the last of them stops. A server you started by hand is never stopped by a group.
- A member that cannot start (its port is taken, a version is missing) shows why on its row, and the rest of the group still starts.
- Start a group when Essenv opens, and Essenv with Windows (it opens in the tray).

### Projects and `essenv.json`

- Run Node, PHP, Python, Go, Java, Flutter and Rust projects with the version you choose, on their own port, with live logs.
- Serve sites on Nginx, Apache, FrankenPHP or OpenLiteSpeed at `*.localhost` domains (no hosts-file edits needed), each with its own PHP version.
- Save a project's setup to an **`essenv.json`** in its folder and commit it. A teammate picks the folder in *New project*, presses *Set up from the file*, reviews exactly what it asks for, and gets the same versions, site and group in one step. Nothing in the file runs before you confirm it.

### Built-in runtimes and services

| Category | Included |
|---|---|
| Languages and runtimes | Node.js (with npm), PHP (FastCGI, extensions, Composer, Xdebug), Python (pip, uv), Java (Temurin JDKs), Kotlin, Gradle, Go, Rust (rustup, toolchains, targets), Flutter, Android SDK |
| Web servers | Nginx, Apache, FrankenPHP, OpenLiteSpeed |
| Databases | MariaDB, MySQL, PostgreSQL, MongoDB, with phpMyAdmin, pgAdmin and MongoDB Compass one click away |
| Cache | Redis (the official Linux build) |
| Search engines | Meilisearch, Typesense |
| Object storage | RustFS, MinIO, with a Buckets tab to browse, upload and download |
| Environment | WSL distributions: list, start, stop, remove |

<p align="center">
  <img src="docs/screenshots/server.png" width="420" alt="A server page: live CPU, memory and disk">
  <img src="docs/screenshots/versions.png" width="420" alt="PHP versions: installed side by side, more one click away">
</p>

Every server page has live CPU and memory charts, its logs, its config file with a check before saving, and its versions.
Databases add disk use, databases and users, export and import. Each language has its projects, versions and global packages (npm, pip / uv, Composer, `cargo install`, `go install`, Dart), kept per version.

> OpenLiteSpeed, Redis and Typesense have no Windows build. Essenv runs their official Linux builds in its own small WSL distributions (`Essenv-Redis`, ...), which it creates and can remove again. They need WSL 2.

## Download

Get the latest **`Essenv-<version>-windows-x64-portable.zip`** from [Releases](https://github.com/omran-alsamkari/essenv/releases), unzip it anywhere (e.g. `C:\Tools\Essenv`) and run `essenv.exe`.

- No installer and no admin rights. Keep the exe's name `essenv.exe`.
- Requirements: Windows 10 or 11 (x64) with WebView2, which is built into Windows 11 and current Windows 10. WSL 2 only for OpenLiteSpeed, Redis and Typesense.
- The exe is not code-signed yet, so Windows SmartScreen may warn on the first start: choose **More info**, then **Run anyway**.
- Each release lists the zip's SHA-256 and a build attestation (`gh attestation verify <zip> --repo omran-alsamkari/essenv`): the exe was built by GitHub Actions from this repository.

**Uninstall:** quit Essenv from its tray icon, remove what you installed in the app (the versions page of each language, each server's page) so PATH and environment variables are cleaned up, then delete the folder with `essenv.exe` and `%LOCALAPPDATA%\Essenv`.

## Getting started

1. **Install a runtime.** Open a language (e.g. Node.js), go to *Versions* and install one. *Set as default* puts it on PATH for new terminals.
2. **Add a project.** On the language's projects tab, pick your project folder, its version and port, and start it. A folder with an `essenv.json` offers *Set up from the file* instead.
3. **Install a server.** Open Nginx, MariaDB or any other server, install a version on its *Versions* tab and press Start. Add a site on Nginx's *Sites* tab, such as `shop.localhost` with PHP 8.5.
4. **Make a group.** On *Groups*, add the servers, sites and projects you use together, then Start them in one go. Switch on *Start when Essenv opens* for the stack you use every day.
5. **Close the window.** Essenv keeps running in the tray; Quit from the tray stops every server.

## Coming from other tools?

| If you use | Essenv may fit when you want |
|---|---|
| XAMPP / WAMP | Several versions of PHP, MySQL or MariaDB side by side, and more than PHP: Node, Python, Go, Java, Rust |
| Laragon | Official upstream builds, per-project versions, groups of services, and Linux-only servers (Redis, Typesense) without a Windows port |
| Laravel Herd | A free, open-source app that also runs databases, cache, search and object storage locally |
| Docker Desktop | Native processes with no containers or VM for most services: fast to start and light on memory. Essenv is not a replacement for Docker when you need your production images |

Essenv is heavily inspired by [FlyEnv](https://github.com/xpf0000/FlyEnv), a cross-platform environment manager. Essenv is Windows-only, built from scratch in Rust and React, with a focus on low memory use.

## Build from source

You need Windows, [Node.js](https://nodejs.org) (LTS), [Rust](https://rustup.rs) (stable, MSVC) and WebView2.

```sh
git clone https://github.com/omran-alsamkari/essenv.git
cd essenv
npm ci
npm run tauri dev                # the app with hot reload
npx tauri build --no-bundle      # src-tauri/target/release/essenv.exe
```

- `src/lib/bindings.ts` (the TypeScript types of the Rust commands) is generated by [tauri-specta](https://github.com/specta-rs/tauri-specta) when a debug build starts; don't edit it by hand.
- Unit tests: `cargo test --lib` in `src-tauri`. Tests that need the network or installed tools are `#[ignore]`d (`cargo test --lib -- --include-ignored`).
- End-to-end tests: build the exe, close Essenv, then `npm run e2e`. They drive a real window, never change your defaults or remove your tools, and write a report to `e2e/out/report.md`.
- How each part works, and the rules it follows, is written down in [`docs/modules`](docs/modules).

**Stack:** Rust · Tauri 2 · React 19 · TypeScript · Vite · Tailwind CSS v4 · shadcn/ui · TanStack Query · tauri-specta.

## Releases

Releases are built by GitHub Actions: pushing a tag such as `v0.1.0-beta.1` runs the tests, builds `essenv.exe`, and publishes the zip with its checksum and build attestation. Tags with a hyphen (`-beta.1`, `-rc.1`) are published as pre-releases.

## Contributing

Bug reports and ideas are welcome in [Issues](https://github.com/omran-alsamkari/essenv/issues). Before a pull request, please run the unit tests, and for a change to a page or server, the end-to-end tests of that part (`npm run e2e -- --only <group>`).

## License

[MIT](LICENSE) © Omran Alsamkari
