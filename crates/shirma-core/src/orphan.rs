//! The model must not outlive the program: otherwise it keeps taking up memory after a crash.
#![allow(unsafe_code)]

use std::process::{Child, Command};

/// Before launch. On Linux the kernel itself ends the model when the thread that started it is gone.
pub fn prepare(cmd: &mut Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let parent = std::process::id();
        // SAFETY: only prctl and getppid are called between fork and exec, and both are allowed there.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // The program could have gone before the call above.
                if u32::try_from(libc::getppid()) != Ok(parent) {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No black console window.
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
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

#[cfg(windows)]
impl Drop for Leash {
    fn drop(&mut self) {
        // SAFETY: the handle was created in attach and is closed once.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job as windows_sys::Win32::Foundation::HANDLE);
        }
    }
}
