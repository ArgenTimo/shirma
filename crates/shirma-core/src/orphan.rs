//! The model process: it must not outlive the program, otherwise it keeps taking up memory after a crash.
#![allow(unsafe_code)]

use crate::speed::Speed;
use std::process::{Child, Command};

/// Before launch. The model yields to everything else, so the computer stays usable. On Linux the kernel itself ends the model when the thread that started it is gone.
pub fn prepare(cmd: &mut Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let parent = std::process::id();
        // SAFETY: only prctl, getppid and setpriority are called between fork and exec, and all are allowed there.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // The program could have gone before the call above.
                if u32::try_from(libc::getppid()) != Ok(parent) {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                // Not essential: the model works without it too.
                libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};
        // No black console window.
        cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = cmd;
}

/// Keeps the model while the program is alive.
pub struct Leash {
    #[cfg(windows)]
    job: isize,
}

/// After launch. On Windows the job object closes with the program and takes the model with it.
pub fn attach(child: &Child) -> std::io::Result<Leash> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        // SAFETY: the pointers lead to live local data of the right size; the process handle
        // belongs to child and is valid.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let leash = Leash { job: job as isize };
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
            let info = std::ptr::from_ref(&info).cast();
            if SetInformationJobObject(job, JobObjectExtendedLimitInformation, info, size) == 0
                || AssignProcessToJobObject(job, child.as_raw_handle().cast()) == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(leash)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = child;
        Ok(Leash {})
    }
}

/// The calling thread yields to the window and to other programs. For the thread that reads documents.
pub fn step_back() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // SAFETY: the handle means the calling thread itself and needs no closing.
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
    // SAFETY: a plain system call. On Linux 0 is the calling thread, and the threads it starts inherit the value.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 5);
    }
}

/// Tells Windows how to run the model: at the cool speed on slower, thriftier clocks and cores (EcoQoS).
pub fn calm(child: &Child, speed: Speed) {
    #[cfg(windows)]
    economy(std::os::windows::io::AsRawHandle::as_raw_handle(child).cast(), speed);
    #[cfg(not(windows))]
    let _ = (child, speed);
}

/// The same for this process: it reads scans itself.
pub fn calm_self(speed: Speed) {
    // SAFETY: the function has no conditions; its result is a constant that needs no closing.
    #[cfg(windows)]
    economy(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() }, speed);
    #[cfg(not(windows))]
    let _ = speed;
}

#[cfg(windows)]
fn economy(process: windows_sys::Win32::Foundation::HANDLE, speed: Speed) {
    use windows_sys::Win32::System::Threading::{
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
    };
    let bit = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        // Balanced leaves the decision to Windows. Fast says no, or a hidden window could slow the work down.
        ControlMask: if speed == Speed::Balanced { 0 } else { bit },
        StateMask: if speed == Speed::Cool { bit } else { 0 },
    };
    let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    // SAFETY: the pointer leads to live local data of the given size. Older Windows refuses, and that is fine.
    unsafe {
        SetProcessInformation(process, ProcessPowerThrottling, std::ptr::from_ref(&state).cast(), size);
    }
}

#[cfg(windows)]
impl Drop for Leash {
    fn drop(&mut self) {
        // SAFETY: the handle was created in attach and is closed once.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job as windows_sys::Win32::Foundation::HANDLE);
        }
    }
}
