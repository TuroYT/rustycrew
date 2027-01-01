//! The only calls to the Windows API made by hand. Each is wrapped so that nothing outside
//! of this file can misuse it: handles are owned, and pointers never leave a function.

#![allow(unsafe_code)]

use std::{
    ffi::OsString,
    fs::File,
    io,
    mem::{size_of, zeroed},
    os::windows::{
        ffi::OsStringExt,
        io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
    time::{Duration, SystemTime},
};
use windows_sys::{
    Win32::{
        Foundation::{
            FILETIME, HANDLE, HANDLE_FLAG_INHERIT, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
            SetHandleInformation, WAIT_OBJECT_0,
        },
        Security::{
            ACL,
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1, SE_FILE_OBJECT, SetSecurityInfo,
            },
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
            PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        System::{
            Console::{
                ATTACH_PARENT_PROCESS, AttachConsole, CTRL_BREAK_EVENT, FreeConsole,
                GenerateConsoleCtrlEvent, GetStdHandle, STD_ERROR_HANDLE, SetConsoleCtrlHandler,
                SetStdHandle,
            },
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
                JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
                QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
            },
            Power::{PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest},
            SystemServices::POWER_REQUEST_CONTEXT_VERSION,
            Threading::{
                CreateEventW, EVENT_MODIFY_STATE, GetCurrentProcess, GetProcessTimes, INFINITE,
                OpenEventW, OpenProcess, OpenProcessToken, POWER_REQUEST_CONTEXT_SIMPLE_STRING,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_SUSPEND_RESUME,
                PROCESS_TERMINATE, REASON_CONTEXT, REASON_CONTEXT_0, SetEvent, WaitForSingleObject,
            },
        },
        UI::{
            Shell::SetCurrentProcessExplicitAppUserModelID,
            WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
        },
    },
    core::PWSTR,
};

// Not in the public headers, and the only call that starts a suspended process knowing no
// more than its handle: the standard library closes the one of the thread. Debuggers and
// psutil have relied on it since Windows XP.
windows_link::link!("ntdll.dll" "system" fn NtResumeProcess(process: HANDLE) -> i32);

fn check(result: i32) -> io::Result<()> {
    match result {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// SAFETY: `handle` must be a new handle that nobody else closes, or the null pointer or
/// -1 of a call that has just failed.
unsafe fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the caller hands over a valid handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Puts this process in a job of its own that caps what it commits. The job is never
/// closed: it goes with the process.
pub fn limit_own_memory(bytes: usize) -> io::Result<()> {
    let job = Job::new()?;
    // SAFETY: the structure is plain numbers, for which zero is valid.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.ProcessMemoryLimit = bytes;
    // SAFETY: the pointer and the size describe `limits`, which outlives the call.
    check(unsafe {
        SetInformationJobObject(
            job.raw(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    })?;
    // SAFETY: the pseudo handle of the current process is always valid.
    check(unsafe { AssignProcessToJobObject(job.raw(), GetCurrentProcess()) })?;
    std::mem::forget(job);
    Ok(())
}

/// Processes that end together. Everything they start belongs to it as well, and closing
/// the last handle kills them all: Windows does so when this program ends in any way.
#[derive(Debug)]
pub struct Job(OwnedHandle);

impl Job {
    pub fn new() -> io::Result<Self> {
        // SAFETY: both arguments may be null; the new handle has no other owner.
        let job = Self(unsafe { own(CreateJobObjectW(null(), null()))? });
        // SAFETY: the structure is plain numbers, for which zero is valid.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the pointer and the size describe `limits`, which outlives the call.
        check(unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        })?;
        Ok(job)
    }

    fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    pub fn assign(&self, process: BorrowedHandle<'_>) -> io::Result<()> {
        // SAFETY: both handles are open during the call.
        check(unsafe { AssignProcessToJobObject(self.raw(), process.as_raw_handle()) })
    }

    pub fn holds(&self, process: BorrowedHandle<'_>) -> io::Result<bool> {
        let mut inside = 0;
        // SAFETY: both handles are open, and `inside` outlives the call.
        check(unsafe { IsProcessInJob(process.as_raw_handle(), self.raw(), &raw mut inside) })?;
        Ok(inside != 0)
    }

    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: the handle is open.
        check(unsafe { TerminateJobObject(self.raw(), 1) })
    }

    /// How many of its processes still run.
    pub fn running(&self) -> io::Result<u32> {
        // SAFETY: the structure is plain numbers, for which zero is valid.
        let mut counts: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        // SAFETY: the pointer and the size describe `counts`; the last argument may be null.
        check(unsafe {
            QueryInformationJobObject(
                self.raw(),
                JobObjectBasicAccountingInformation,
                (&raw mut counts).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            )
        })?;
        Ok(counts.ActiveProcesses)
    }
}

impl Drop for Job {
    /// Closing it would end its processes as well, but as if they had succeeded.
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

/// Lets a process created with `CREATE_SUSPENDED` begin.
pub fn resume(process: BorrowedHandle<'_>) -> io::Result<()> {
    // SAFETY: the handle is open.
    match unsafe { NtResumeProcess(process.as_raw_handle()) } {
        0.. => Ok(()),
        status => Err(io::Error::other(format!(
            "it could not be started (status {status:#x})"
        ))),
    }
}

/// Something that a program waits for and another, with the same user, makes happen.
pub struct Event(OwnedHandle);

impl Event {
    /// Each `set` ends one `wait`.
    pub fn create(name: &str) -> io::Result<Self> {
        let name = wide(name);
        // SAFETY: the name ends with a zero and outlives the call, and the rights may be
        // null; the new handle has no other owner.
        let event = unsafe { own(CreateEventW(null(), 0, 0, name.as_ptr())) };
        event.map(Self)
    }

    pub fn open(name: &str) -> io::Result<Self> {
        let name = wide(name);
        // SAFETY: the name ends with a zero and outlives the call; the new handle has no
        // other owner.
        let event = unsafe { own(OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr())) };
        event.map(Self)
    }

    pub fn set(&self) -> io::Result<()> {
        // SAFETY: the handle is open.
        check(unsafe { SetEvent(self.0.as_raw_handle()) })
    }

    pub fn wait(&self) -> io::Result<()> {
        // SAFETY: the handle stays open during the call.
        match unsafe { WaitForSingleObject(self.0.as_raw_handle(), INFINITE) } {
            WAIT_OBJECT_0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

/// A process to put in a job.
pub fn open_process(pid: u32) -> io::Result<OwnedHandle> {
    let access = PROCESS_SET_QUOTA
        | PROCESS_TERMINATE
        | PROCESS_SUSPEND_RESUME
        | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: any number is accepted; the new handle has no other owner.
    unsafe { own(OpenProcess(access, 0, pid)) }
}

/// Whether programs started from now on get this handle too.
pub fn set_inherited(handle: BorrowedHandle<'_>, inherited: bool) -> io::Result<()> {
    let flag = if inherited { HANDLE_FLAG_INHERIT } else { 0 };
    // SAFETY: the handle is open; the rest are numbers.
    check(unsafe { SetHandleInformation(handle.as_raw_handle(), HANDLE_FLAG_INHERIT, flag) })
}

/// When a process began.
pub fn started(process: BorrowedHandle<'_>) -> io::Result<SystemTime> {
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: the handle is open, and the four times outlive the call.
    check(unsafe { GetProcessTimes(process.as_raw_handle(), created, exited, kernel, user) })?;
    let ticks = u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime);
    // Windows counts tenths of microseconds since 1601.
    const UNTIL_1970: Duration = Duration::from_secs(11_644_473_600);
    let since = Duration::from_micros(ticks / 10).saturating_sub(UNTIL_1970);
    Ok(SystemTime::UNIX_EPOCH + since)
}

/// Ctrl+Break for the process group `pid` leads. It must share the console of this program.
pub fn send_break(pid: u32) -> io::Result<()> {
    // SAFETY: takes numbers only.
    check(unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) })
}

pub fn accept_ctrl_c() {
    // SAFETY: without a function, this only changes how Ctrl+C is inherited.
    let changed = check(unsafe { SetConsoleCtrlHandler(None, 0) });
    if let Err(error) = changed {
        tracing::debug!("cannot turn Ctrl+C on: {error}");
    }
}

/// Joins the console of the process `pid`, or of the one that started this program.
pub fn attach_console(pid: Option<u32>) -> io::Result<()> {
    // SAFETY: takes a number only.
    check(unsafe { AttachConsole(pid.unwrap_or(ATTACH_PARENT_PROCESS)) })
}

pub fn leave_console() {
    // SAFETY: takes nothing. It fails when there is no console, which is what is wanted.
    unsafe { FreeConsole() };
}

/// Whether what this program writes to its error output goes anywhere.
pub fn has_error_output() -> bool {
    // SAFETY: takes a number only, and the handle it returns is not kept.
    let handle = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    !handle.is_null() && handle != INVALID_HANDLE_VALUE
}

/// Runs `write` while the error output is `file`.
pub fn with_error_output(file: &File, write: impl FnOnce()) -> io::Result<()> {
    // SAFETY: the file stays open until the output is taken away from it below.
    check(unsafe { SetStdHandle(STD_ERROR_HANDLE, file.as_raw_handle()) })?;
    write();
    take_error_output();
    Ok(())
}

/// Leaves this program without error output.
pub fn take_error_output() {
    // SAFETY: the handle may be null, and nothing keeps the one it had.
    unsafe { SetStdHandle(STD_ERROR_HANDLE, null_mut()) };
}

/// Keeps the system from sleeping by itself until the handle is closed, which Windows does
/// when this process ends.
pub fn stay_awake(reason: &str) -> io::Result<OwnedHandle> {
    let mut reason = wide(reason);
    let context = REASON_CONTEXT {
        Version: POWER_REQUEST_CONTEXT_VERSION,
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 {
            SimpleReasonString: reason.as_mut_ptr(),
        },
    };
    // SAFETY: the context and its text outlive the call, which copies them.
    let request = unsafe { PowerCreateRequest(&context) };
    if request == INVALID_HANDLE_VALUE || request.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle was just made and nobody else has it. Closing it ends the request.
    let request = unsafe { OwnedHandle::from_raw_handle(request) };
    // SAFETY: the handle is open.
    check(unsafe { PowerSetRequest(request.as_raw_handle(), PowerRequestSystemRequired) })?;
    Ok(request)
}

/// The name under which Windows groups the windows of this program and its notifications,
/// the same as in its entry of the Start menu.
pub fn set_app_id(id: &str) -> io::Result<()> {
    let id = wide(id);
    // SAFETY: the text ends with a zero and outlives the call.
    match unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) } {
        0.. => Ok(()),
        status => Err(io::Error::from_raw_os_error(status)),
    }
}

pub fn give_focus_away() {
    // SAFETY: takes a number only. Without that right there is nothing to give.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// The file name of its program, e.g. `cargo.exe`.
    pub name: String,
}

/// Every process of the machine, in the order Windows keeps them.
pub fn processes() -> io::Result<Vec<Process>> {
    // SAFETY: takes numbers only; the new handle has no other owner.
    let snapshot = unsafe { own(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0))? };
    // SAFETY: the structure is plain numbers, for which zero is valid.
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut found = Vec::new();
    // SAFETY: the snapshot is open, and `entry` has its size set.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &raw mut entry) };
    while more != 0 {
        let name = &entry.szExeFile;
        let end = name.iter().position(|unit| *unit == 0);
        found.push(Process {
            pid: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            name: String::from_utf16_lossy(&name[..end.unwrap_or(name.len())]),
        });
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &raw mut entry) };
    }
    Ok(found)
}

/// Memory that Windows allocated for us.
struct Local(HLOCAL);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: made with `LocalAlloc` by the call that returned it, and freed once.
        unsafe { LocalFree(self.0) };
    }
}

/// The identifier of the user this program runs as, like `S-1-5-21-…`.
fn user() -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: the pseudo handle needs no closing; `token` outlives the call.
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) })?;
    // SAFETY: the call has just opened it for us.
    let token = unsafe { own(token)? };
    // Aligned for the structure at its start. An identifier has at most 68 bytes.
    let mut buffer = [0_u64; 32];
    let mut length = 0;
    // SAFETY: the pointer and the size describe `buffer`.
    check(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &raw mut length,
        )
    })?;
    // SAFETY: the call has written a `TOKEN_USER` there, which points inside `buffer`.
    let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text: PWSTR = null_mut();
    // SAFETY: `sid` is valid as long as `buffer` is.
    check(unsafe { ConvertSidToStringSidW(sid, &raw mut text) })?;
    let _free = Local(text.cast());
    // SAFETY: the call has made a string that ends with a zero, not freed before the end.
    Ok(unsafe { from_wide(text) }.to_string_lossy().into_owned())
}

/// SAFETY: `text` must point to a string that ends with a zero.
unsafe fn from_wide(text: PWSTR) -> OsString {
    // SAFETY: every unit up to the zero belongs to the string.
    let length = (0..)
        .take_while(|at| unsafe { *text.add(*at) } != 0)
        .count();
    // SAFETY: as above.
    OsString::from_wide(unsafe { std::slice::from_raw_parts(text, length) })
}

/// The text as Windows takes it, with a zero at its end.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Only the user, and the system itself, may use `file` from now on, whatever its folder
/// allows. The handle needs the right to change this. What is inside a folder follows.
pub fn make_private(file: &File, is_folder: bool) -> io::Result<()> {
    let inherited = if is_folder { "OICI" } else { "" };
    let user = user()?;
    let rules = wide(&format!(
        "D:P(A;{inherited};FA;;;{user})(A;{inherited};FA;;;SY)"
    ));
    let mut descriptor = null_mut();
    // SAFETY: `rules` ends with a zero; the last argument may be null.
    check(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rules.as_ptr(),
            SDDL_REVISION_1,
            &raw mut descriptor,
            null_mut(),
        )
    })?;
    let _free = Local(descriptor);
    let (mut present, mut defaulted) = (0, 0);
    let mut list: *mut ACL = null_mut();
    // SAFETY: the descriptor is valid until the end of this function, and `list` points in it.
    check(unsafe {
        GetSecurityDescriptorDacl(
            descriptor,
            &raw mut present,
            &raw mut list,
            &raw mut defaulted,
        )
    })?;
    // SAFETY: the handle is open and `list` still valid. Null leaves the owner as it is.
    let code = unsafe {
        SetSecurityInfo(
            file.as_handle().as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            list,
            null(),
        )
    };
    match code {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code.cast_signed())),
    }
}
