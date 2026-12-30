//! Which process listens on which TCP port (`netstat -ano`), so a server that cannot start on port 80
//! can say who has it, and the Stats tab can list a server's ports.


use serde::Serialize;
use specta::Type;

use crate::proc;


#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct PortOwner {
    pub port: u16,
    pub pid: u32,
    /// Executable name, e.g. `httpd.exe` (empty when Windows does not say, e.g. for System).
    pub process: String,
}

/// (port, pid) of every listening TCP socket, IPv4 and IPv6, without duplicates.
fn parse_listening(text: &str) -> Vec<(u16, u32)> {
    let mut out: Vec<(u16, u32)> = text
        .lines()
        .filter_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            // TCP  0.0.0.0:80  0.0.0.0:0  LISTENING  1234   (the state word is translated on
            // non-English Windows, so it is recognised by the foreign address ending in :0).
            if cols.len() != 5 || !cols[0].eq_ignore_ascii_case("TCP") || !cols[2].ends_with(":0") {
                return None;
            }
            let port = cols[1].rsplit(':').next()?.parse().ok()?;
            let pid = cols[4].parse().ok()?;
            Some((port, pid))
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

pub fn listening() -> Vec<(u16, u32)> {
    let out = proc::command("netstat").args(["-ano", "-p", "TCP"]).output();
    let v4 = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let out = proc::command("netstat").args(["-ano", "-p", "TCPv6"]).output();
    let v6 = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    parse_listening(&format!("{v4}\n{v6}"))
}

fn process_name(pid: u32) -> String {
    let Ok(mut sys) = sysinfo::System::new() else { return String::new() };
    let p = sysinfo::Pid::from_u32(pid);
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[p]), true);
    sys.process(p).map(|p| p.name().to_string_lossy().into_owned()).unwrap_or_default()
}

/// Who listens on `port`, if anyone.
pub fn owner(port: u16) -> Option<PortOwner> {
    let pid = listening().into_iter().find(|(p, _)| *p == port)?.1;
    Some(PortOwner { port, pid, process: process_name(pid) })
}

/// The ports these processes listen on.
pub fn ports_of(pids: &[u32]) -> Vec<u16> {
    let mut ports: Vec<u16> = listening().into_iter().filter(|(_, pid)| pids.contains(pid)).map(|(p, _)| p).collect();
    ports.dedup();
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_netstat_in_any_language() {
        let text = "
Active Connections

  Proto  Local Address          Foreign Address        State           PID
  TCP    0.0.0.0:80             0.0.0.0:0              LISTENING       4120
  TCP    127.0.0.1:9000         0.0.0.0:0              ABHÖREN         77
  TCP    127.0.0.1:50000        127.0.0.1:50001        ESTABLISHED     88
  TCP    [::]:80                [::]:0                 LISTENING       4120
  TCP    [::1]:5432             [::]:0                 LISTENING       912
  UDP    0.0.0.0:5353           *:*                                    1500
";
        assert_eq!(parse_listening(text), [(80, 4120), (5432, 912), (9000, 77)]);
    }

    #[test]
    fn finds_who_listens() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let o = owner(port).expect("our own listener");
        assert_eq!(o.pid, std::process::id());
        assert!(!o.process.is_empty());
        assert!(ports_of(&[std::process::id()]).contains(&port));
        drop(l);
        assert!(owner(port).is_none_or(|o| o.pid != std::process::id()));
    }
}
