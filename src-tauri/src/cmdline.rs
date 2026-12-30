//! Lines run by cmd.exe. A `.cmd` / `.bat` file with plain arguments needs none: `proc::command(file)`
//! quotes it correctly. This is for what needs a shell: `a && b`, and the commands users type.

use std::os::windows::process::CommandExt;
use std::process::Command;

use crate::proc;

/// `cmd /S /C "<line>"`. With `/S` cmd removes exactly these outer quotes. Plain `/C` also breaks a
/// line that starts with a quoted path and has more quotes (`"C:\My tools\x.cmd" "a b"`).
pub fn shell(line: &str) -> Command {
    let mut c = proc::command("cmd");
    c.args(["/S", "/C"]).raw_arg(format!("\"{line}\""));
    c
}

/// An argument for a `shell` line, quoted when cmd would split it or read a character in it
/// (`^` and `>` in a version range).
pub fn quote(arg: &str) -> String {
    if arg.is_empty() || arg.chars().any(|c| c.is_whitespace() || "^<>|&()".contains(c)) { format!("\"{arg}\"") } else { arg.to_string() }
}

/// A path as a PowerShell string (`'it''s'`).
pub fn powershell_quote(path: &std::path::Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "''"))
}

/// One line of several commands of the same program, each run only when the one before succeeded.
pub fn steps(program: &std::path::Path, steps: &[Vec<String>]) -> String {
    let run = |args: &Vec<String>| format!("\"{}\" {}", program.display(), args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
    steps.iter().map(run).collect::<Vec<_>>().join(" && ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_reads_a_path_with_an_apostrophe() {
        let path = std::path::Path::new(r"C:\Users\Sam O'Neil\a b.exe");
        let out = proc::command("powershell").args(["-NoProfile", "-Command", "Write-Output"]).arg(powershell_quote(path)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), path.to_string_lossy());
    }

    #[test]
    fn paths_with_spaces_and_several_steps_work() {
        let dir = std::env::temp_dir().join("essenv cmdline test");
        std::fs::create_dir_all(&dir).unwrap();
        let bat = dir.join("tool.cmd");
        std::fs::write(&bat, "@echo ran %*\r\n").unwrap();
        let out = |mut c: Command| {
            let o = c.output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).collect::<Vec<_>>()
        };
        let line = steps(&bat, &[vec!["install".into(), "one".into()], vec!["install".into(), "two".into(), "^1.2.0".into()]]);
        assert_eq!(out(shell(&line)), ["ran install one", "ran install two \"^1.2.0\""]);
        // What a user may type as a project's command.
        assert_eq!(out(shell(&format!("\"{}\" \"a b\"", bat.display()))), ["ran \"a b\""]);
        assert_eq!(out(shell("echo hello")), ["hello"]);
        // A batch file run directly (npm.cmd with --prefix <folder>).
        let mut direct = proc::command(&bat);
        direct.args(["list", "--prefix"]).arg(&dir);
        assert_eq!(out(direct), [format!("ran list --prefix \"{}\"", dir.display())]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
