# Servers (shared rules)

What every server follows: web servers, databases, cache, search and object storage. Each kind also has its own file.

## The server page and processes

- Every server uses the shared `src/views/server/server-page.tsx` (Stats, Versions, Sites, Logs, the
  config file's tab) and `servers::Servers` in Rust (start with a `ServerSpec`, process tree, stats).
  A server's config, logs and sites live in `%LOCALAPPDATA%\Essenv\servers\<id>`, not in the version
  folder, so they survive a version change. Saving the config runs the server's own check first.
- Server processes join a kill-on-close Windows job (`servers::job`), so they end even when Essenv
  is killed or crashes. Never start a server outside `Servers::launch`. Projects have a job of their
  own (`job::projects`), released at a normal quit: a browser that a project opened stays open.
- Each server has its own turn: `Servers` marks it Starting or Stopping while something is done to it, a
  second start or stop of the same server waits, and the others go on. Its state lock is held for
  moments only. For a page use `status` / `active_version` (never wait); for a decision ("Stop X
  first", restart to use a new password) use `settled` / `running`, which wait for the turn to end.
- A start reads the sites from the config inside its turn: never start, stop or wait for a server
  while holding `cfg` or `svc`. Nothing inside `launch`'s `build` may wait for that same server.
- A starting server claims its ports, so two that start together cannot take the same one; it waits
  for a server that is stopping and has its port, and is refused by one that restarts. A server that
  just started and does not listen yet (a database recovering) keeps its port (`about_to_listen`). The
  php-cgi pools have a range per web server (`sites::first_port`: Nginx 9100, Apache 9300).
- Starting and Stopping are amber with the buttons off (`isChanging` in `lib/servers.ts`), also when
  a group, the tray or another page started it.
- Everything that differs between servers is in its `impl Server` (`servers::server`), at the end of
  that server's own file: config path, logs, ports, config check, how it is started. Code outside
  asks `server::get(runtime)` / `server::all()` and never matches on the runtime. A new server is a
  new file with that `impl`, plus its line in `server::get` (the compiler asks for it).
- Official builds only, with one decided exception: MinIO has no downloads since its community
  edition was archived (`dl.min.io` answers 410), so Essenv's MinIO comes from Pigsty's fork
  `pgsty/silo` (as FlyEnv does). RustFS, the other object storage, uses its official builds.

## Servers in WSL

- Essenv's WSL distributions share `servers::distro::Distro` (create from Ubuntu 24.04's official
  image with sha256 and wsl.conf, run as root, write files through `\\wsl$`, run scripts,
  unregister). Use it for any new Linux-only server; don't copy OpenLiteSpeed's code.
- Reading a file through `\\wsl$` starts its distribution: only do it on that server's own page or when it
  runs. Other pages (Groups) take the port from `server::known_ports` (running, else last seen in
  `servers\<id>\port.txt`, else the default).
- A server in WSL is a reported server (`ServerSpec.reported`): Essenv runs a script in the
  distribution that starts it, prints `@essenv-stats <cpu ticks> <memory> <processes> <ports>` once a
  second (`stats::Source::Reported`) and stops it on exit; `ServerSpec.stop` stops it cleanly before
  the process tree is killed. Linux pids are never added to the Windows job. Start waits for the
  first report. WSL's `wslrelay.exe` keeps a port for a few seconds after Stop: start waits for it.

## Tests

- Server tests (group `servers`): per web server, start / serve / Stats (CPU, RAM) / the request in
  the logs / a bad config refused / Stop frees its ports, a slow start in WSL that blocks nobody
  (Starting shown, Nginx starts meanwhile, Stop waits), and a static plus a PHP site on their
  domains. Requests right after a start go through `whenUp` (a server binds a moment later). A test
  for a server that is not installed is skipped. Never change the user's server settings or
  passwords (the OpenLiteSpeed WebAdmin test only reads the login page); the OpenLiteSpeed install
  is started and cancelled (`--downloads`) only when it is not installed.
