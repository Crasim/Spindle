//! Stop commands launched by a CLI together with the helper, including on timeout.
use anyhow::{Context, Result};
use tokio::process::Child;

#[cfg(unix)]
pub(super) struct ProcessTree(i32);

#[cfg(unix)]
impl ProcessTree {
    pub fn attach(child: &Child) -> Result<Self> {
        Ok(Self(
            child.id().context("Missing CLI process ID")?.try_into()?,
        ))
    }
}

#[cfg(unix)]
impl Drop for ProcessTree {
    fn drop(&mut self) {
        // The child was started as its own process group, before receiving any assignment.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }
}

#[cfg(windows)]
pub(super) struct ProcessTree {
    _job: std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
impl ProcessTree {
    pub fn attach(child: &Child) -> Result<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::*;
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error()).context("Create CLI job");
        }
        let job = unsafe { OwnedHandle::from_raw_handle(handle) };
        let mut limits = unsafe { std::mem::zeroed::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        };
        if set == 0 {
            return Err(std::io::Error::last_os_error()).context("Configure CLI job");
        }
        let child = child.raw_handle().context("Missing CLI process handle")?;
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child) } == 0 {
            return Err(std::io::Error::last_os_error()).context("Attach helper to CLI job");
        }
        Ok(Self { _job: job })
    }
}
