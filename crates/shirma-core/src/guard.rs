//! Keeps the program harmless to the computer: it stops when the battery runs low, does not start the model when
//! memory is short and never fills the disk. Only documented calls that need no administrator rights.
#![allow(unsafe_code)]

use std::io;
use std::path::Path;

/// Below this charge, and without a charger, work waits.
#[cfg(any(windows, test))]
const LOW: u8 = 20;
/// This much of the disk always stays free.
pub const RESERVE: u64 = 2 << 30;
/// What the model takes besides its file: about 500 MB were measured. Not a comfortable reserve on purpose: work is
/// refused only when it cannot fit.
const SPARE: u64 = 1 << 29;

/// Is the computer running out of battery? Unknown means no: a desktop computer has none.
pub fn battery_low() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        // SAFETY: the structure is plain numbers, and the pointer leads to live local data.
        let status = unsafe {
            let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
            if GetSystemPowerStatus(&raw mut status) == 0 {
                return false;
            }
            status
        };
        low(status.ACLineStatus, status.BatteryLifePercent)
    }
    #[cfg(not(windows))]
    false
}

/// The line is 0 without a charger, 1 with it, 255 unknown. The charge is 255 when unknown.
#[cfg(any(windows, test))]
fn low(line: u8, percent: u8) -> bool {
    line == 0 && percent < LOW
}

/// Does a model of this size fit into memory now? The graphics card inside the processor uses the same memory.
pub fn memory_for(model: u64) -> bool {
    free_memory().is_none_or(|free| free >= model.saturating_add(SPARE))
}

fn free_memory() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: the structure is plain numbers and tells its own size; the pointer leads to live local data.
        unsafe {
            let mut status: MEMORYSTATUSEX = std::mem::zeroed();
            status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&raw mut status) != 0).then_some(status.ullAvailPhys)
        }
    }
    #[cfg(not(windows))]
    {
        let all = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = all.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
        line.trim().trim_end_matches(" kB").parse::<u64>().ok()?.checked_mul(1024)
    }
}

/// Refuses to write so much into the folder that the reserve would be touched.
pub fn disk(folder: &Path, size: usize) -> io::Result<()> {
    if enough(free_disk(folder), size as u64) { Ok(()) } else { Err(io::ErrorKind::StorageFull.into()) }
}

/// An unknown free space does not stop the work: writing itself reports a full disk.
fn enough(free: Option<u64>, size: u64) -> bool {
    free.is_none_or(|free| free >= RESERVE.saturating_add(size))
}

fn free_disk(folder: &Path) -> Option<u64> {
    // The folder may not exist yet.
    let folder = folder.ancestors().find(|f| f.is_dir())?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let name: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0;
        // SAFETY: the name ends with a zero, `free` is live local data, and the other results may be left out.
        let done = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                name.as_ptr(),
                &raw mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (done != 0).then_some(free)
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
        // SAFETY: the name ends with a zero, and the structure is plain numbers in live local data.
        unsafe {
            let mut all: libc::statvfs = std::mem::zeroed();
            (libc::statvfs(name.as_ptr(), &raw mut all) == 0).then(|| all.f_bavail.saturating_mul(all.f_frsize))
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = folder;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_low_battery_without_a_charger_stops_the_work() {
        assert!(low(0, 19) && low(0, 0));
        assert!(!low(0, 20) && !low(1, 5), "enough, or charging");
        assert!(!low(0, 255) && !low(255, 5), "no battery, or unknown");
    }

    #[test]
    fn a_reserve_of_the_disk_is_never_touched() {
        assert!(enough(Some(RESERVE + 10), 10) && !enough(Some(RESERVE + 9), 10) && !enough(Some(0), 0));
        assert!(enough(None, 10));
        let here = std::env::temp_dir();
        assert!(free_disk(&here.join("no/such/folder")).is_some_and(|n| n > 0), "asked about the nearest folder");
        assert_eq!(disk(&here, usize::MAX).unwrap_err().kind(), io::ErrorKind::StorageFull);
    }

    #[test]
    fn a_model_that_does_not_fit_is_refused() {
        assert!(free_memory().is_some_and(|n| n > 0));
        assert!(!memory_for(u64::MAX) && !memory_for(1 << 50));
    }

    /// Nothing in the program may keep the computer awake, change its power settings, start with the system or stop
    /// other processes from outside.
    #[test]
    fn no_call_that_the_owner_has_forbidden() {
        fn walk(folder: &Path, seen: &mut usize) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if !path.ends_with("gen") {
                        walk(&path, seen);
                    }
                } else if path.extension().is_some_and(|e| e == "rs" || e == "js" || e == "toml" || e == "iss")
                    && !path.ends_with("guard.rs")
                {
                    let text = std::fs::read_to_string(&path).unwrap();
                    *seen += 1;
                    for bad in [
                        "SetThreadExecutionState",
                        "PowerCreateRequest",
                        "PowerSetActiveScheme",
                        "powercfg",
                        "NtSuspendProcess",
                        "SuspendThread",
                        "SIGSTOP",
                        r"CurrentVersion\Run",
                        "{userstartup}",
                    ] {
                        assert!(!text.contains(bad), "{bad} in {}", path.display());
                    }
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut seen = 0;
        walk(&root.join("crates"), &mut seen);
        walk(&root.join("packaging"), &mut seen);
        assert!(seen > 20);
    }
}
