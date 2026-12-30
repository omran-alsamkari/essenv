# Settings

The Settings page (`views/settings`, `commands/settings.rs`), the theme and the crash log.

- Sections: General (theme, start with Windows), Data folder (its size per folder, Open), Logs (Open, the
  last crash). A setting of one module belongs on that module's page, not here.
- Theme (`lib/theme.ts`): one store for the sidebar's button, this page and the toasts. "Same as Windows"
  is the state without a stored choice (the first launch) and follows Windows while Essenv runs.
- Start with Windows: `components/autostart-switch.tsx`, also on the Groups page (decided there: the groups
  that start with Essenv are next to it). Rules in `groups.md`.
- Folder sizes (`data_folders`): each folder of the data folder on its own thread, with `servers::db::dir_size`
  (the size comes with the folder listing; asking per file is many times slower). Kept for 5 minutes.
  A new folder in the data folder gets a line in `FOLDERS` of the view.
- Crash log (`logging::log_crashes`): a panic hook writes `logs\last-crash.txt` and the log. The next start
  says so once (a toast, `useCrashNotice`; seen crashes in localStorage), the page shows it until Dismiss.
  A kill or a crash inside a native library writes nothing.
- e2e (group `pages`): the page's sizes, the theme (put back afterwards), a made-up crash file (a real one is
  kept and put back). It never switches "Start with Windows".
