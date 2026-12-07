//! Windows: the child starts inside an AppContainer with no capability (no network, no access to
//! the user's files or most of the registry), in a job object (one process, a memory limit, no
//! clipboard or other windows, ends with the parent), with only its two pipes inherited, no
//! environment and no right to start processes. Windows starts an AppContainer only with a
//! registered profile: the first run creates it for the current user, and it stays.

use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Write};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Isolation::{CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName};
use windows_sys::Win32::Security::{FreeSid, PSID, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;

pub const MEANS: &str = "AppContainer without capabilities, job object, no child processes";
const NO_CHILD_PROCESSES: u32 = 1;

/// The parent did it all before the child ran.
pub fn restrict(_memory: usize) -> Result<(), String> {
    Ok(())
}

pub struct Process {
    process: OwnedHandle,
    /// Closing it ends everything in the job.
    _job: OwnedHandle,
}

impl Process {
    pub fn end(&mut self) {
        unsafe {
            TerminateProcess(self.process.as_raw_handle(), 1);
            WaitForSingleObject(self.process.as_raw_handle(), 2000);
        }
    }
}

fn failed(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

/// A pipe whose end for the child is inheritable: `(read, write)`.
fn pipe(child_reads: bool) -> Result<(OwnedHandle, OwnedHandle), String> {
    let (mut read, mut write): (HANDLE, HANDLE) = (null_mut(), null_mut());
    let attributes =
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: null_mut(), bInheritHandle: 0 };
    unsafe {
        if CreatePipe(&mut read, &mut write, &attributes, 0) == 0 {
            return Err(failed("pipe"));
        }
        let pair = (OwnedHandle::from_raw_handle(read), OwnedHandle::from_raw_handle(write));
        let theirs = if child_reads { read } else { write };
        if SetHandleInformation(theirs, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) == 0 {
            return Err(failed("pipe"));
        }
        Ok(pair)
    }
}

fn job(memory: usize) -> Result<OwnedHandle, String> {
    unsafe {
        let handle = CreateJobObjectW(null(), null());
        if handle.is_null() {
            return Err(failed("job object"));
        }
        let job = OwnedHandle::from_raw_handle(handle);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.ProcessMemoryLimit = memory;
        let mut ui: JOBOBJECT_BASIC_UI_RESTRICTIONS = zeroed();
        ui.UIRestrictionsClass = JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD;
        let set = |class, data: *const c_void, size: usize| SetInformationJobObject(handle, class, data, size as u32) != 0;
        if !set(JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
            || !set(JobObjectBasicUIRestrictions, (&raw const ui).cast(), size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>())
        {
            return Err(failed("job object limits"));
        }
        Ok(job)
    }
}

/// The attributes of a new process; the values must live as long as this.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> Result<Attributes, String> {
        let mut size = 0usize;
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        let mut list = Attributes(vec![0usize; size.div_ceil(size_of::<usize>())]);
        if unsafe { InitializeProcThreadAttributeList(list.pointer(), count, 0, &mut size) } == 0 {
            return Err(failed("process attributes"));
        }
        Ok(list)
    }

    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    fn set<T>(&mut self, attribute: u32, value: &T, size: usize) -> Result<(), String> {
        let value = (value as *const T).cast::<c_void>();
        let ok = unsafe { UpdateProcThreadAttribute(self.pointer(), 0, attribute as usize, value, size, null_mut(), null()) };
        if ok == 0 {
            return Err(failed("process attribute"));
        }
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.pointer()) }
    }
}

/// The AppContainer's identity, its profile created if it is not there yet. One program at a time:
/// two that register the same profile at once can leave it half made.
fn identity() -> Result<PSID, String> {
    let lock = wide(r"Local\gorilla-web.script-sandbox.profile".as_ref());
    let lock = unsafe { CreateMutexW(null(), 0, lock.as_ptr()) };
    if lock.is_null() {
        return Err(failed("profile lock"));
    }
    let lock = unsafe { OwnedHandle::from_raw_handle(lock) };
    // An owner that ended without releasing passes the lock on.
    if !matches!(unsafe { WaitForSingleObject(lock.as_raw_handle(), 10_000) }, WAIT_OBJECT_0 | WAIT_ABANDONED) {
        return Err("another program is still registering the AppContainer profile".into());
    }
    let sid = register();
    unsafe { ReleaseMutex(lock.as_raw_handle()) };
    sid
}

fn register() -> Result<PSID, String> {
    let name = wide("gorilla-web.script-sandbox".as_ref());
    let description = wide("gorilla-web: page scripts".as_ref());
    let mut sid = null_mut();
    unsafe {
        if CreateAppContainerProfile(name.as_ptr(), description.as_ptr(), description.as_ptr(), null(), 0, &mut sid) >= 0 {
            return Ok(sid);
        }
        // It already exists.
        if DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) >= 0 {
            return Ok(sid);
        }
    }
    Err("no AppContainer identity".into())
}

pub fn spawn(program: &Path, verb: &str, memory: usize) -> Result<(Process, Box<dyn Write + Send>, Box<dyn Read + Send>), String> {
    let (their_input, our_input) = pipe(true)?;
    let (our_output, their_output) = pipe(false)?;
    let job = job(memory)?;

    let sid = identity()?;
    let capabilities = SECURITY_CAPABILITIES { AppContainerSid: sid, Capabilities: null_mut(), CapabilityCount: 0, Reserved: 0 };
    let handles: [HANDLE; 2] = [their_input.as_raw_handle(), their_output.as_raw_handle()];
    let child_policy = NO_CHILD_PROCESSES;

    let created = (|| {
        let mut attributes = Attributes::new(3)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities, size_of::<SECURITY_CAPABILITIES>())?;
        attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles, size_of::<[HANDLE; 2]>())?;
        attributes.set(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &child_policy, size_of::<u32>())?;

        let application = wide(program.as_os_str());
        let mut command: Vec<u16> = "\"".encode_utf16().chain(program.as_os_str().encode_wide()).collect();
        command.extend(format!("\" {verb}").encode_utf16().chain(Some(0)));
        // Only what Windows itself needs: the parent's variables may hold secrets.
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        // Starting an AppContainer needs LOCALAPPDATA to name its folder; the block is sorted.
        let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| root.clone());
        let environment: Vec<u16> = format!("LOCALAPPDATA={local}\0SystemRoot={root}\0\0").encode_utf16().collect();

        unsafe {
            let mut start: STARTUPINFOEXW = zeroed();
            start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            start.StartupInfo.hStdInput = their_input.as_raw_handle();
            start.StartupInfo.hStdOutput = their_output.as_raw_handle();
            start.lpAttributeList = attributes.pointer();
            let mut made: PROCESS_INFORMATION = zeroed();
            let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | DETACHED_PROCESS | CREATE_UNICODE_ENVIRONMENT;
            // The current directory is one the child may enter.
            let directory = wide(root.as_ref());
            let mut tries = 0;
            while CreateProcessW(
                application.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                1,
                flags,
                environment.as_ptr().cast(),
                directory.as_ptr(),
                (&raw const start).cast(),
                &mut made,
            ) == 0
            {
                let error = std::io::Error::last_os_error();
                // "Not found": the profile is not complete. It is registered again.
                if error.raw_os_error() != Some(2) || tries == 30 {
                    return Err(format!("start: {error}"));
                }
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
                FreeSid(identity()?);
            }
            let mut process = Process { process: OwnedHandle::from_raw_handle(made.hProcess), _job: job };
            let thread = OwnedHandle::from_raw_handle(made.hThread);
            // Suspended until it is in the job.
            if AssignProcessToJobObject(process._job.as_raw_handle(), made.hProcess) == 0
                || ResumeThread(thread.as_raw_handle()) == u32::MAX
            {
                let why = failed("job");
                process.end();
                return Err(why);
            }
            Ok(process)
        }
    })();
    unsafe { FreeSid(sid) };
    let process = created?;
    Ok((process, Box::new(File::from(our_input)), Box::new(File::from(our_output))))
}
