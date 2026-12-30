# essenv.json

A file in a project's folder, meant for git, that says what the project needs.

- `project_file.rs` reads, checks and writes the file and knows nothing of this PC; `project_setup.rs` goes between the file
  and `config.json` (pure: what is installed or can be downloaded is passed in); `commands/project_file.rs` is thin. The UI is
  `components/project-file.tsx`.
- **The file may come from a stranger's repository.** Nothing in it is used before the user confirmed exactly that text (the UI
  sends back the text it showed). Refused: full paths and `..`, a link that leads out of the project, invisible characters, a key twice,
  a domain for the hosts file that is not a local name (`local_domain`), more than 64 KB, a newer `"essenv"` number.
- `config.json` is what Essenv runs. The file is only read for the review, and only written by "Save essenv.json", which shows it first.
- Setting up (`apply`): the same checks as the review again, then the downloads, then project, site and group in ONE save of the
  config. A Cancel or an error before that save changes nothing (a finished download stays: it is an installed version). Nothing is started.
- `project_setup::next` gives the whole next config. It keeps the project, site and group there are (by folder), never takes anything
  out of a group, keeps a version that still fits, and gives a port another project has a free number (it stays the next time).
- Languages with their own page (Rust) must be installed first. A server in WSL that is not installed is left out, with a note; then the
  file does not count as seen, so the review is offered again.
- Never in the file: passwords, keys, full paths. A new field of a project must be added to `KEYS` / `PROCESS_KEYS` / `SITE_KEYS`,
  `parse`, `write` and `changes`, else it is lost or its change is not shown.
- Versions are short (`8.5`: the newest 8.5.x). Saving keeps how the file writes a version while it still fits, the order of its keys,
  its line ends and the keys this Essenv does not know.
- A server the file needs but this PC does not have stays in the file when saving.
- `Config.seen_files` holds a digest of the file each project was last saved to, set up from, or kept as it is against. A file with
  another digest that would change something shows "essenv.json changed" on the project's row (`project_files`, read when the page
  opens, when something changed and when the window gets the focus). It never changes the project by itself.
