# WSL page (Environment)

The WSL page: the PC's distributions and the WSL VM. Essenv's own distributions: `servers.md`.

- `wsl.rs`: distributions come from the Lxss registry key (same in every Windows language), running
  ones from `wsl -l --running -q`; call `wsl::wsl()` (sets `WSL_UTF8=1`, else wsl.exe writes UTF-16).
  Every distribution name from the UI goes through `wsl::find`. Start keeps a distribution up with a
  holder `wsl.exe` in the kill-on-close job (WSL stops idle ones after a few seconds). Remove needs the
  typed name; distributions of other apps (Docker Desktop, ...) are never removed, Essenv's own start
  with `Essenv-`. Essenv never uninstalls WSL itself.
- `.wslconfig` is read and written through `textfile.rs`: whatever encoding it is saved in, it keeps it, and
  a file that cannot be read is never replaced.
- Stats of the WSL VM: `Source::Named` (`vmmem` / `vmmemWSL`), measured from the kernel's process list
  (`servers::proclist`, NtQuerySystemInformation), because sysinfo cannot open protected processes.
  Watched only while the page is open.
- e2e: the distribution lifecycle imports a throwaway `e2e-alpine` (Alpine minirootfs, `--downloads`)
  and unregisters it; never start, stop or remove the user's distributions in tests.
