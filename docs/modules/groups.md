# Groups (Console)

The Groups page, the tray icon and starting with Essenv or Windows.

## Groups

- `groups.rs` (pure, unit-tested: migration, ids / names, order, a site's server, clean, version to
  start, check, port clashes, `to_stop`, `version_conflict`, `state_of`) and `commands::groups`.
  Replaced section 16's single Startup group (`config.startup` is read once into a group named
  "Startup" when it had members, then dropped: `commands::groups::migrate` at start-up).
  `config.groups`: `[{ id, name, members, with_essenv }]`, members `{ kind: server | site | project,
  id, version }`. A site is a server site (`config.server_sites`): it runs while its server runs, so
  saving adds its server (`with_site_servers`) and a group without it is refused. Languages come with
  sites and projects (a site's PHP version, a project's version; decided: no language members).
  Members whose server was uninstalled or site / project deleted are dropped (logged) when read.
- "Open project" sets a project up from the `essenv.json` in its folder and makes its group: `project-file.md`.
- A project with more processes counts as running while its main one runs. When only another process did not start,
  the group still owns the project (Stop stops it) and the row shows the reason. Stop also ends what is left of a
  project whose main process ended (`ServiceManager::is_active`).
- Stored in start order (decided): servers others need (databases, cache, search, object storage),
  then web servers, then sites and projects (`groups::rank`), within a kind the user's order (rows
  move only within their kind). Versions pinned per server (None = default, else newest installed:
  the same `version_to_start` the server page's Start uses through `pick_version`); WSL servers have
  none to pick. A row's Start / Stop / Restart (`group_member_action`) uses the pinned version; sites
  have none (their server's row).
  A server's own Restart uses its new default version, unless a group pinned the running one; a restart
  Essenv does itself (site saved, password changed: `restart_same`) always keeps the running version.
- Several groups run at once. `AppState.runs` (in memory: everything ends with Essenv): the running
  groups and which group started each member. Start group starts what does not run yet; a server
  running already is shared, unless the group pins another version (decided: refused for that
  member, "Nginx 1.27.0 is running (for group Shop), this group pins 1.29.0", the rest starts).
  Stop group (backwards) stops only what a group started (decided: never one started by hand) and
  no other running group needs (`to_stop`; a site makes its group need its server). Starting or
  stopping a server / project by hand (its page, the sidebar: `start_server`, `stop_server`,
  `start_site`, `stop_site`) forgets which group started it; a group row's Stop stops it even if
  shared. A start refused for a port held by a server another group started names that group.
  A web server serves all its sites while it runs, the other groups' too (noted on the page).
- Start / Stop are tasks; a member that fails keeps its reason (`AppState.group_errors`, on its row),
  the task then fails with `N of M did not start: ...`. `GroupFinished` (event) refreshes the page
  after a background run too (with Essenv, the tray), which also toasts. Group state: Running, Partly (started, a member
  not running), Stopped; the page computes it live from the servers / services queries.
- Start with Essenv: per group (`with_essenv`), `start_with_essenv` at the end of setup, one
  background run for all of them, unless `ESSENV_NO_STARTUP` is set. The e2e window always sets it;
  only `restartApp({ onlyGroup })` leaves it out and sets `ESSENV_STARTUP_ONLY=<group id>`, so only
  the test's group starts, never one of the user's.
- e2e group `groups` (test groups are named `e2e ...`, ids `e2e-*`, removed at the start of a run
  and in `finally`; the user's groups are never changed): new / rename / bad names and members, a
  site bringing Nginx; two groups sharing Meilisearch and Nginx (A also RustFS pinned, a PHP site
  and a Node project; B a Node project): Stop A keeps what B needs, Stop B stops the rest, a server
  started by hand stays, a member failing on a port the test holds, the page's tables; a version
  conflict (when a server has two versions installed); start with Essenv in a new window; plus the
  tray and `--startup` tests. Keep them before the job-object test (that one must stay last).

## Tray

- Tray (`tray.rs`): the mono logo (`icons/tray/tray-white.png`, `tray-black.png` for a light
  taskbar, `SystemUsesLightTheme`; rendered from `essenv-logo-mono.svg` with `npx tauri icon`).
  Closing the window hides it (only when the tray icon exists); Essenv and its servers keep
  running (its page is given up after a minute, see The window in the tray). Menu: Open, Quit (stops every server, `RunEvent::Exit`); a left click opens. Background
  runs of groups (`run_in_background`, one at a time, no task: the start with Essenv) set the
  tooltip to how they went. `tauri-plugin-single-instance` (first plugin): a second
  essenv.exe, debug or release, shows the running window and exits, so close Essenv before the e2e
  (the harness refuses to start otherwise). e2e (`groups`): WM_CLOSE hides the window (`IsWindowVisible`;
  `MainWindowHandle` then finds another window) with Essenv and Meilisearch still running, a
  second essenv.exe exits 0 and the window is back.

## The window in the tray

- `window.rs` owns the window: `start`, `open` (tray, second essenv.exe), `close`, `give_up`. Nothing else makes, shows or
  hides it. Its page (WebView2) takes about 165 MB, Essenv itself 6 MB, so a window that is closed for a minute (`KEEP_PAGE`)
  asks its page with the event `InTray`, and again every minute. The page (`lib/in-tray.ts`) answers with `give_up_page`
  unless it holds something only it knows; then the window is destroyed. No answer means it stays.
- **What a new page would not have must keep the page**: `useKeepsPage(when)` for unsaved input outside a form (php.ini
  options, .wslconfig, new passwords) and running or failed tasks. Open dialogs, unsaved editor text (`["draft", ...]`),
  running mutations and an unseen error toast are noticed by themselves. Searches and the open tab are not kept (decided).
- Opened again: a new window with the same page and sidebar (`#node,collapsed`, checked by `check_view`), size and place
  (`GetWindowPlacement`: also the normal size of a maximized window, and Windows moves a place that is on no screen any
  more), shown when its page has loaded.
- Tauri quits when the last window goes: refused in `ExitRequested` while the page is given up. Quit has an exit code.
- A window must be made on its own thread (on the window's thread it waits for itself), except in Tauri's setup.
- e2e (`groups`): `ESSENV_KEEP_PAGE` is that minute in seconds.

## Start with Windows

- Start with Windows (`autostart.rs`, a switch on the Groups page, off by default): the
  per-user Run key's `Essenv` value `"<exe>" --startup` (`command_line` / `exe_of`, unit-tested;
  a value that is not a quoted `essenv.exe` with `--startup` is not ours and never deleted).
  Off deletes it; start-up drops it when its exe is gone (`forget_if_removed`). A value for another
  essenv.exe (e.g. a debug build) shows as such; switching on points it at this exe. The window
  is made at the end of setup (`create: false` in tauri.conf.json), unless `--startup` (and the tray
  exists): then there is none, and no WebView2, until it is opened; a second essenv.exe started with
  `--startup` does not open it. e2e (`groups`): reads `autostart_status` only (never writes the Run key),
  restarts with `--startup` (no window: `FindWindow("Tauri Window", "Essenv")`), a second essenv.exe opens it.
