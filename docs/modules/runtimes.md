# Runtime pages (e.g. Node.js)

What every runtime page shares, then a section per runtime. Kotlin has no rules of its own; Gradle's home folder is under Flutter.

## Shared rules

- Tabs on top, with the main action ("New Project") on the right.
  Node.js tabs: Node projects, Versions, npm, `.npmrc`.
- Tab names are the same on every runtime: "<Runtime> projects", "Versions" (also for Rust's
  toolchains), the tool's own name for a tool tab (npm, pip, uv, Composer, rustup), "Global packages"
  (also for `cargo install`), and the settings file's name (`.npmrc`, `php.ini`, `config.toml`).
  Only features unique to one runtime get their own name (PHP Extensions, Rust Targets & components).
- Versions tab: help text on top, then the "Major versions" toggle and Refresh, then two tables:
  "Installed" (all versions on this machine: Default / Installed state as text, no star; Set as default,
  per-version options as icon buttons with tooltips, open folder, uninstall) and "Not installed"
  (downloadable versions; Install, or a progress bar while downloading). Set as default updates the
  user PATH (HKCU\Environment).
- Running installs are kept in Rust (`commands::versions::RunningInstall`, `running_installs`): the page
  shows them again after a visit elsewhere, and the same version is refused while it installs. Uninstall
  asks first.
- Versions tab has a "Major versions" toggle next to Refresh: on = newest release per line,
  off = every release. Installed versions are always listed. A line is the major version, or
  major.minor where minors are separate products (PHP 8.3 / 8.4): `lineParts` in `src/lib/runtimes.ts`.
- Optional per-version features (PHP certificate, Xdebug, error log, ...) are buttons next to
  "Set as default" on the Versions row, not automatic.
- Every runtime with a package manager gets a "Global packages" tab (shared component): list,
  outdated/update, remove, install by name, and one-click "Popular" packages
  (npm globals, pip/uv per Python version, Composer global).
- A project runs its main process (its command and port, as the fields always were) and up to 16 more
  (`Site.processes`): a name, a command for a shell, a language (none: the project's, with the project's
  version), an optional port (given as PORT, checked to be free). Ids: the project's own id is its main
  process, `<project>/<name>` the others (`Site::process_id`), for the state, the log and its events.
  `services::language` is the one place that says what a language needs (variables, folders on PATH); a
  process of another language gets the project's behind its own.
- Start starts the main process first; when that fails nothing else starts, when another one fails the rest
  runs and the error names it. Stop ends all, the last started first. Running (groups, the green name) means the
  main process; `ServiceManager::is_active` means any of them (stopping, a version in use). Saving a
  project stops the processes it no longer has. "Start again when it ends" (`Process.restart`, off by
  default): a second after the process ended by itself, on its reader thread (`ServiceEvent::Ended`), with the
  config of that moment; after 5 ends within a minute it stays down and its log says so. In the form, removing a process asks nothing: Cancel undoes it.
- Global packages always belong to ONE runtime version (Node: per version; Composer: per PHP version,
  via a per-version COMPOSER_HOME; Dart: per Flutter version, via a per-version PUB_CACHE, the user
  PUB_CACHE follows the default version). Never share global packages across versions.
- Each installed global package can be switched to any published version in place (overwrites it).
- Long-running commands (installs, package updates) run as tasks with live output.
- Settings files are edited with the shared `ConfigEditor` (CodeMirror 6, lazy-loaded) with syntax
  highlighting: `language="ini"` (php.ini, .npmrc, pip.ini), `"json"` or `"conf"` (the servers' configs). Its styling is Tailwind
  classes (highlight tags map to classes; `[&_.cm-*]:` variants, `!` where CodeMirror's base theme wins).
  Unsaved text is kept per file (query key `["draft", ...queryKey]`) until it is saved or discarded with
  Reload. A form next to an editor keeps only what the user changed (`edits`), the rest follows the file.
- Bundled tools that can be versioned separately get their own tab inside their runtime
  (npm inside Node.js, pip inside Python, FastCGI inside PHP), not their own sidebar entry.
  npm, pip and uv share `src/components/bundled-tool-tab.tsx` (backend: `BundledToolOverview`):
  current version + "Change to" any compatible release. uv is a package manager: its tab sits next to pip.
- All runtime pages use the shared `src/views/runtime/runtime-page.tsx` (Projects + Versions tabs,
  New Project button) and pass runtime-specific extra tabs. Per-runtime text/defaults live in
  `src/lib/runtimes.ts`. Do not copy a runtime page; extend the shared one.
- Tools that run on a runtime (Composer on PHP) use a `.bat` shim that calls Essenv's default
  runtime by its path, rewritten when the default changes (`defaults::apply`). The path starts at the
  shim's own folder (`%~dp0..`): cmd misreads letters like `é` of a full path in a batch file. Never rely
  on `php` / `node` from PATH: other tools (e.g. Laravel Herd) put their own versions first.

## Node.js

- npm tab: each installed Node.js version has its own npm. Upgrades run that version's npm with
  `--prefix <install dir>` and only offer npm releases whose `engines.node` matches that Node.js.

## PHP

- PHP extensions show three states: Active, Inactive (installed but disabled), Not installed (downloadable).

## Python

- Python: the portable builds have no `pip.exe`, so each version's `Scripts` gets `pip.bat`, `pip3.bat`,
  `pip3.X.bat` (`python -m pip`, relative path), written at install and at start-up (`ensure_pip_shims`).

## Java

- Java: Eclipse Temurin JDKs from the Adoptium API. Set as default puts `<jdk>\bin` on PATH and sets
  JAVA_HOME (only if JAVA_HOME is unset or already managed by Essenv). Java projects run a `.jar`
  with `java -jar` or a command (`mvnw spring-boot:run`) with PORT, SERVER_PORT and JAVA_HOME set.

## Android SDK

- Android SDK: one SDK in Essenv's folder (`%LOCALAPPDATA%\Essenv\android-sdk`), never the user's
  existing SDK. Packages through Google's Android CLI (`android --no-metrics sdk ...`, it replaced sdkmanager
  and accepts the license on install) as tasks. No emulators, no licenses tab.

## Rust

- Rust: rustup in Essenv's folder (`%LOCALAPPDATA%\Essenv\rust\rustup` + `rust\cargo`, user RUSTUP_HOME /
  CARGO_HOME), never the user's existing `.rustup` / `.cargo`. Toolchains, targets, components and
  `cargo install` run through that rustup / cargo as tasks. `Runtime::Rust` is special: its "versions"
  are the installed toolchains, there are no zip installs or config default (rustup keeps the default),
  and projects run the cargo proxy (`cargo [+toolchain] <command>`). Always build Rust commands with
  `rust::command(tool)` so RUSTUP_HOME / CARGO_HOME point to Essenv's folder. Cancelled installs clear
  rustup's partial `downloads` / `tmp`.

## Flutter

- Flutter: versions from Google's `releases_windows.json` (stable + beta, sha256), one folder each.
  Run the tool with `flutter::command(version, args)`: it passes the default JDK, ANDROID_HOME and
  GRADLE_USER_HOME from the registry (Essenv's own environment can be older) and turns analytics off.
  Flutter's own settings (`flutter config --jdk-dir / --android-sdk`, shared by all versions) win over
  JAVA_HOME / ANDROID_HOME: `flutter::sync_config()` keeps them on the default JDK and Essenv's SDK.
  Everything Flutter / Android downloads stays in Essenv's folder: Gradle home `Essenv\gradle`
  (`gradle::move_home`), Android packages in Essenv's SDK.

## Go

- Go (`go.rs`): versions from `go.dev/dl/?mode=json&include=all` (stable Windows amd64 zips, sha256).
  Everything Go downloads stays in Essenv's folder (decided): user `GOPATH` = `Essenv\go` (module
  cache `go\pkg\mod`), `GOCACHE` = `Essenv\go\cache`. `go install` tools are per version in
  `versions\go\<ver>\gobin` (user `GOBIN` follows the default; the default's `bin` and `gobin` go on
  PATH). `GOTOOLCHAIN=local` (decided): the picked version always runs; a go.mod asking for a newer
  Go fails with Go's own message instead of downloading a toolchain. These variables are set only
  when unset or already Essenv's (`go::var_changes`, tested) and go when no default is left. GOROOT is
  never set (and removed from what Essenv runs). Run Go with `go::command(version)` / `go::apply_vars`
  (fresh registry values, like `flutter::command`). Projects: `go run .` when the command is empty.
  A fresh install must answer `go version` or it is removed again. Page: the shared runtime page
  (Go projects, Versions, Global packages, Caches); uninstalling the last version asks whether to delete `Essenv\go` (the
  caches, Delete focused; `go::remove_home`, the read-only module files included).
- Go global packages (`go_tools.rs`, `PackageManager::Go`): a tool is its package path
  (`golang.org/x/tools/gopls`); what is installed is read from the exes in the version's gobin with
  `go version -m <gobin>` (path, module, version). Versions from `proxy.golang.org/<module>/@v/list`
  (the package path is shortened until the proxy knows a module: 200, even with an empty list for a
  module without tags, then stop: its parent is another module; upper case escaped as `!x`). No search
  exists: a typed path the proxy knows comes back as the one hit. Install / update run
  `go install <path>@latest` (`@v<ver>` for a picked version; several joined with `&&`, Go refuses
  them in one call from different modules); Remove deletes the exe.
- Go Caches tab (`go::caches`): module and build cache folders from `go env -json` (so a user's own
  GOPATH counts) with their sizes, Clean each as a task (`go clean -modcache` / `-cache`, asks
  first), and the whole `go env` read-only. Uses the default version, else the newest installed.
- e2e group `go`: `go version` and `go env` as a new terminal sees them (Essenv's GOPATH / GOCACHE /
  GOBIN, GOTOOLCHAIN=local, GOROOT its own folder), a project with an empty command (`go run .`)
  answering on its PORT, and a go.mod asking for Go 1.99 failing with Go's message and no toolchain
  downloaded, and `go install golang.org/x/example/hello` built into gobin, run, listed, removed
  (plus the proxy's versions and a typed-path search), and the Caches tab (both caches in Essenv's
  go folder with sizes, the build cache cleaned). `defaults` checks Go's bin and GOBIN, `leftovers` Go's variables; `--downloads` starts
  and cancels an older Go.
