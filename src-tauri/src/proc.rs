//! The one place that starts programs. Essenv has no console of its own, so Windows opens a window
//! for every console program that is not started the right way: `command` is that way. Everywhere
//! else `Command` is only a type (a test below keeps it so).

use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// A program that works for Essenv (a tool, a server, a project), without a window. For a line that
/// needs a shell use `cmdline::shell`.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

/// A program with a window of its own (MongoDB Compass, Explorer).
pub fn visible(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

/// Run a console program in a new terminal window, for the user to type in (`psql`, `wsl`).
pub fn in_terminal(c: &mut Command) -> &mut Command {
    c.creation_flags(CREATE_NEW_CONSOLE)
}

/// `command` that never gets to run: it starts suspended and nothing wakes it up.
#[cfg(test)]
pub fn suspended(program: impl AsRef<OsStr>) -> Command {
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    c
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    fn rust_files(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                rust_files(&path, found);
            } else if path.extension().is_some_and(|x| x == "rs") {
                found.push(path);
            }
        }
    }

    /// The lines of code outside `allowed` that contain one of `words`.
    fn uses(words: &[&str], allowed: &str) -> Vec<String> {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        assert!(files.len() > 40, "only {} files found", files.len());
        let mut found = Vec::new();
        for file in files.iter().filter(|f| !f.ends_with("proc.rs") && !f.ends_with(allowed)) {
            for (n, line) in std::fs::read_to_string(file).unwrap().lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                if words.iter().any(|w| code.contains(w)) {
                    found.push(format!("{}:{}: {}", file.strip_prefix(&src).unwrap().display(), n + 1, line.trim()));
                }
            }
        }
        found
    }

    #[test]
    fn programs_are_only_started_through_here() {
        let wrong = uses(&["Command::new(", "creation_flags("], "proc.rs");
        assert!(wrong.is_empty(), "use proc::command (or proc::visible / proc::in_terminal):\n{}", wrong.join("\n"));
    }

    #[test]
    fn http_clients_are_only_made_in_runtime() {
        let wrong = uses(&["Client::builder(", "blocking::Client::new(", "blocking::get("], "runtime.rs");
        assert!(wrong.is_empty(), "use runtime::http (the internet) or runtime::local_http (a server on this PC):\n{}", wrong.join("\n"));
    }

    #[test]
    fn a_program_runs_and_gives_its_output() {
        let out = super::command("cmd").args(["/C", "echo hello"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
    }
}
