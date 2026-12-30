//! A Windows Job Object that ends Essenv's servers when Essenv itself ends, however it ends (closed,
//! crashed, killed in Task Manager). The job is set to kill its processes when its last handle closes,
//! and only Essenv holds that handle. Processes a server starts after being assigned join the job on
//! their own; the ones started before are assigned by PID after start-up.

use std::os::windows::io::AsRawHandle;
use std::process::Child;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

/// A kill-on-close job. Dropping it ends every process in it.
pub struct Job(HANDLE);

// The handle is only passed to thread-safe Win32 calls.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> Option<Self> {
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            // Dropped (closed) when the limit cannot be set.
            let job = Self(h);
            job.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE).then_some(job)
        }
    }

    fn limit(&self, flags: u32) -> bool {
        unsafe {
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = flags;
            SetInformationJobObject(
                self.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) != 0
        }
    }

    /// What is still in the job lives on when it closes.
    pub fn release(&self) {
        self.limit(0);
    }

    pub fn add(&self, child: &Child) -> bool {
        unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) != 0 }
    }

    /// Add a running process by PID (fails quietly for one that is gone or already in the job).
    pub fn add_pid(&self, pid: u32) -> bool {
        unsafe {
            let p = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if p.is_null() {
                return false;
            }
            let ok = AssignProcessToJobObject(self.0, p) != 0;
            CloseHandle(p);
            ok
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Essenv's job for its servers, made on first use and never closed (Windows closes it at exit).
pub fn servers() -> Option<&'static Job> {
    static JOB: OnceLock<Option<Job>> = OnceLock::new();
    JOB.get_or_init(|| made("servers")).as_ref()
}

/// The job for the projects. Its own, because a normal quit stops the projects and then lets go of
/// the rest (`release`): a project can have opened the user's browser, which must not close with Essenv.
pub fn projects() -> Option<&'static Job> {
    static JOB: OnceLock<Option<Job>> = OnceLock::new();
    JOB.get_or_init(|| made("projects")).as_ref()
}

fn made(what: &str) -> Option<Job> {
    let job = Job::new();
    if job.is_none() {
        tracing::warn!("could not create the job object: {what} will outlive a crashed Essenv");
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    #[test]
    fn a_released_job_leaves_its_processes_alone() {
        let job = Job::new().expect("job");
        let mut ping = crate::proc::command("ping").args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        assert!(job.add(&ping));
        job.release();
        drop(job);
        std::thread::sleep(Duration::from_millis(500));
        let alive = ping.try_wait().unwrap().is_none();
        let _ = ping.kill();
        assert!(alive, "ping ended with the released job");
    }

    #[test]
    fn closing_the_job_ends_a_process_that_was_never_woken_up() {
        let job = Job::new().expect("job");
        let mut ping = crate::proc::suspended("ping").arg("127.0.0.1").stdout(Stdio::null()).spawn().unwrap();
        assert!(job.add(&ping));
        drop(job);
        let start = Instant::now();
        while ping.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(5) {
                let _ = ping.kill();
                panic!("the suspended ping outlived the job");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn closing_the_job_ends_its_processes_and_their_children() {
        let job = Job::new().expect("job");
        // cmd starts ping after it joined the job, so ping is in the job too.
        let mut cmd = crate::proc::command("cmd").args(["/C", "ping -n 30 127.0.0.1 >NUL"]).stdout(Stdio::null()).spawn().unwrap();
        assert!(job.add(&cmd));
        std::thread::sleep(Duration::from_millis(500));
        let cmd_pid = cmd.id();
        let sys_pids = || {
            let mut sys = sysinfo::System::new().unwrap();
            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
            sys.processes().values().filter(|p| p.parent() == Some(sysinfo::Pid::from_u32(cmd_pid))).count()
        };
        assert!(sys_pids() >= 1, "ping did not start");
        drop(job);
        let start = Instant::now();
        // Windows ends them one after the other.
        while cmd.try_wait().unwrap().is_none() || sys_pids() > 0 {
            assert!(start.elapsed() < Duration::from_secs(5), "cmd or ping still runs after the job closed");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
