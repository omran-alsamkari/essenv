//! The Windows process list from `NtQuerySystemInformation`: name, working set, CPU time and start
//! time of every process without opening it. sysinfo opens each process, which fails for protected
//! ones such as `vmmem` / `vmmemWSL` (the WSL virtual machine), so their stats come from here.

/// One process, as the kernel lists it.
#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    /// Working set in bytes (what Task Manager shows as memory).
    pub working_set: u64,
    /// User + kernel time, in 100 ns units.
    pub cpu_time: u64,
    /// Start time, unix milliseconds.
    pub created_ms: f64,
}

const SYSTEM_PROCESS_INFORMATION: u32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
/// 100 ns intervals between 1601-01-01 and 1970-01-01.
const EPOCH_DIFF: u64 = 116_444_736_000_000_000;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, info: *mut core::ffi::c_void, len: u32, ret: *mut u32) -> i32;
}

// Offsets in SYSTEM_PROCESS_INFORMATION on 64-bit Windows.
const NEXT: usize = 0;
const CREATE_TIME: usize = 32;
const USER_TIME: usize = 40;
const KERNEL_TIME: usize = 48;
const NAME_LEN: usize = 56;
const NAME_PTR: usize = 64;
const PID: usize = 80;
const WORKING_SET: usize = 144;

/// Every process now (empty if Windows refuses).
pub fn list() -> Vec<ProcInfo> {
    let mut buf: Vec<u64> = vec![0; 64 * 1024];
    loop {
        let bytes = (buf.len() * 8) as u32;
        let mut needed = 0u32;
        // SAFETY: the buffer is `bytes` long and 8-byte aligned; Windows writes at most that much.
        let status = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buf.as_mut_ptr().cast(), bytes, &mut needed) };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            buf = vec![0; (needed as usize).max(bytes as usize * 2) / 8 + 1024];
            continue;
        }
        if status < 0 {
            return Vec::new();
        }
        break;
    }
    let base = buf.as_ptr().cast::<u8>();
    let total = buf.len() * 8;
    let mut out = Vec::new();
    let mut at = 0usize;
    loop {
        if at + WORKING_SET + 8 > total {
            break;
        }
        // SAFETY: every read is inside the buffer (checked above); entries are 8-byte aligned.
        unsafe {
            let p = base.add(at);
            let read_u64 = |off: usize| p.add(off).cast::<u64>().read_unaligned();
            let next = p.add(NEXT).cast::<u32>().read_unaligned() as usize;
            let name_len = p.add(NAME_LEN).cast::<u16>().read_unaligned() as usize / 2;
            let name_ptr = p.add(NAME_PTR).cast::<*const u16>().read_unaligned();
            let name = if name_ptr.is_null() || name_len == 0 {
                String::new()
            } else {
                String::from_utf16_lossy(std::slice::from_raw_parts(name_ptr, name_len))
            };
            let created = read_u64(CREATE_TIME);
            out.push(ProcInfo {
                pid: read_u64(PID) as u32,
                name,
                working_set: read_u64(WORKING_SET),
                cpu_time: read_u64(USER_TIME) + read_u64(KERNEL_TIME),
                created_ms: created.saturating_sub(EPOCH_DIFF) as f64 / 10_000.0,
            });
            if next == 0 {
                break;
            }
            at += next;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_this_process_with_memory_cpu_and_start_time() {
        let me = std::process::id();
        let list = list();
        let p = list.iter().find(|p| p.pid == me).expect("this process is listed");
        let exe = std::env::current_exe().unwrap();
        assert!(p.name.eq_ignore_ascii_case(&exe.file_name().unwrap().to_string_lossy()), "{}", p.name);
        assert!(p.working_set > 1024 * 1024, "{}", p.working_set);
        let now = super::super::stats::now_ms();
        assert!(p.created_ms > now - 3_600_000.0 && p.created_ms <= now, "{} vs {now}", p.created_ms);
        assert!(list.len() > 20);
    }
}

