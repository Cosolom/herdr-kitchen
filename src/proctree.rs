//! A child process that can be killed with everything it started.
//!
//! Windows: the child runs in a job object of its own, joined before its first instruction, so
//! every process it starts is in it, and all of them end at once. `taskkill /T` is no substitute:
//! it follows parent ids, so it misses a process whose parent has exited (Git bash makes them),
//! and it ends the tree one by one from the leaves, so a script whose command was just killed
//! goes on to its next one. Unix: the child leads its own process group.

use std::io;
use std::process::{Child, Command};

pub struct Tree {
    pub child: Child,
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
}

#[cfg(unix)]
impl Tree {
    /// Start `cmd` as the leader of its own process group.
    pub fn spawn(cmd: &mut Command) -> io::Result<Tree> {
        use std::os::unix::process::CommandExt;
        Ok(Tree {
            child: cmd.process_group(0).spawn()?,
        })
    }

    /// Kill the child and everything it started. It still has to be waited for.
    pub fn kill(&mut self) {
        // POSIX `kill -s KILL -- -<pgid>` through sh: /bin/kill differs between Linux and BSD.
        let _ = Command::new("sh")
            .args(["-c", &format!("kill -s KILL -- -{}", self.child.id())])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = self.child.kill();
    }
}

#[cfg(windows)]
#[link(name = "ntdll")]
unsafe extern "system" {
    /// Resumes every thread of a process; `std` gives no handle to the first one.
    fn NtResumeProcess(process: std::os::windows::io::RawHandle) -> i32;
}

#[cfg(windows)]
impl Tree {
    /// Start `cmd`, with no console window, in a job object of its own. The job does not end its
    /// processes when kitchen exits: only [`Tree::kill`] does.
    pub fn spawn(cmd: &mut Command) -> io::Result<Tree> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

        // SAFETY: no attributes and no name are allowed; the returned handle is checked.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a valid handle that nothing else owns.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        // Suspended: it can start nothing before it is in the job.
        let mut child = cmd
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()?;
        // SAFETY: both handles are open for as long as `job` and `child` live.
        let started = unsafe {
            if AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) == 0 {
                Err(io::Error::last_os_error())
            } else if NtResumeProcess(child.as_raw_handle()) < 0 {
                Err(io::Error::other("the process could not be resumed"))
            } else {
                Ok(())
            }
        };
        if let Err(e) = started {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(Tree { child, job })
    }

    /// Kill the child and everything it started. It still has to be waited for.
    pub fn kill(&mut self) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: the job handle is open.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
        let _ = self.child.kill();
    }
}
