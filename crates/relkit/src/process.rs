//! Child processes relkit runs: bounded in time, ended as a whole tree, and never left
//! running behind relkit.
//!
//! On Windows a child starts suspended, is put in a job object whose processes die when
//! its last handle closes, and only then runs, so nothing it starts escapes the job. It
//! shares relkit's console, because a console of its own costs one more process, its
//! console host, for every command. It leads its own process group, where Windows turns
//! Ctrl-C off, so a Ctrl-C reaches relkit rather than the child; only a child that stands
//! in for relkit takes it too. Where relkit has no console, a child gets a windowless one
//! rather than a window. Ending a run terminates the job and waits until each process that
//! was in it is gone, which is also when its working directory is released.
//! On Unix a child leads its own process group. Ending a run sends the group SIGTERM,
//! allows five seconds, then sends SIGKILL, and `killpg(group, 0)` confirms the group is
//! gone. A run ends when its leader exits, when its time runs out or when it is cancelled;
//! a run that had to be forced, or whose tree cannot be confirmed gone, is reported as an
//! unconfirmed cleanup, never as a result.
//!
//! Both output streams are read on threads of their own, so a child that fills one while
//! relkit waits on the other cannot stall, and each stream is either kept or passed on to
//! relkit's own output as it arrives.

use std::io::{self, Read, Write};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use process_wrap::std::{ChildWrapper, CommandWrap};

/// How long a tree gets to end after it is asked to, and how long relkit then waits for
/// its output to close.
pub const GRACE: Duration = Duration::from_secs(5);

const CLEANUP_UNCONFIRMED: &str = "owned command cleanup is unconfirmed; retain its state lock";

/// A request to stop that every running command watches.
#[derive(Debug, Default)]
pub struct Cancel(AtomicBool);

impl Cancel {
    pub const fn new() -> Cancel {
        Cancel(AtomicBool::new(false))
    }

    pub fn request(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn requested(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

static INTERRUPTS: Cancel = Cancel::new();

/// The process-wide request Ctrl-C and termination signals set. The first call installs
/// the handler; a process that already has one keeps it.
pub fn interrupts() -> &'static Cancel {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let _ = ctrlc::set_handler(|| INTERRUPTS.request());
    });
    &INTERRUPTS
}

/// Where one of a child's output streams goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sink {
    /// Kept and returned in [`Finished`].
    Capture,
    /// Written to relkit's standard output as it arrives.
    Stdout,
    /// Written to relkit's standard error as it arrives.
    Stderr,
}

/// How to run one command.
#[derive(Debug)]
pub struct Options<'a> {
    pub timeout: Duration,
    /// Bytes for the child's standard input; without them the input is empty and closed.
    pub stdin: Option<Vec<u8>>,
    pub stdout: Sink,
    pub stderr: Sink,
    pub cancel: &'a Cancel,
}

impl<'a> Options<'a> {
    /// Both streams kept, no input.
    pub fn capture(timeout: Duration, cancel: &'a Cancel) -> Options<'a> {
        Options {
            timeout,
            stdin: None,
            stdout: Sink::Capture,
            stderr: Sink::Capture,
            cancel,
        }
    }
}

/// A command whose leader exited and whose tree is confirmed gone.
#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    /// The kept standard output; empty when it was passed on.
    pub stdout: Vec<u8>,
    /// The kept standard error; empty when it was passed on.
    pub stderr: Vec<u8>,
}

impl Finished {
    /// The exit status as the reference reports it: the exit code, read as unsigned on
    /// Windows, or minus the signal that ended the process on Unix.
    pub fn returncode(&self) -> i64 {
        returncode(&self.status)
    }

    pub fn success(&self) -> bool {
        self.status.success()
    }
}

/// Why a command produced no [`Finished`].
#[derive(Debug)]
pub enum RunError {
    /// The command could not be started.
    Spawn(io::Error),
    /// Its time ran out; its tree was ended.
    TimedOut,
    /// It was cancelled; its tree was ended.
    Interrupted,
    /// Reading or waiting on it failed; its tree was ended.
    Io(io::Error),
    /// Its tree could not be confirmed gone.
    CleanupUnconfirmed(String),
}

/// Start `command` contained as the module says, its program running.
fn start(command: Command) -> io::Result<Box<dyn ChildWrapper>> {
    started(command, platform::contain)
}

/// Start `command` contained as the module says, its program running, except that a
/// Ctrl-C at relkit's console reaches it: for a child that stands in for relkit itself,
/// such as a pinned build.
#[cfg(windows)]
pub(crate) fn start_taking_ctrl_c(command: Command) -> io::Result<Box<dyn ChildWrapper>> {
    started(command, platform::contain_taking_ctrl_c)
}

fn started(command: Command, contain: fn(&mut CommandWrap)) -> io::Result<Box<dyn ChildWrapper>> {
    // A Ctrl-C that ended relkit between a child's start and its containment would leave
    // that child behind, on Windows suspended for good. Handled, it ends neither.
    interrupts();
    let mut wrapped = CommandWrap::from(command);
    contain(&mut wrapped);
    let mut child = spawn(&mut wrapped)?;
    // A child that cannot be resumed is ended when it is dropped here.
    platform::resume(&mut child)?;
    Ok(child)
}

/// Start `wrapped`, again for a moment while its program is busy. On Linux a program
/// that a file handle has open for writing does not start (`ETXTBSY`); an engine written
/// just before it runs stays so while a process another thread is starting still holds
/// that handle, until the process starts its own program. Waits grow from 5 ms, about
/// 1.3 s in all.
fn spawn(wrapped: &mut CommandWrap) -> io::Result<Box<dyn ChildWrapper>> {
    let mut wait = Duration::from_millis(5);
    for _ in 0..8 {
        match wrapped.spawn() {
            Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy => {
                thread::sleep(wait);
                wait *= 2;
            }
            started => return started,
        }
    }
    wrapped.spawn()
}

/// Run `command` to its end as `options` say. Standard input, output and error are
/// relkit's to set: whatever `command` set for them is replaced.
pub fn run(mut command: Command, options: Options) -> Result<Finished, RunError> {
    #[cfg(test)]
    if let Some(end) = stand_in::next(&command) {
        return end;
    }
    #[cfg(test)]
    RUNS.set(RUNS.get() + 1);
    command
        .stdin(if options.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = start(command).map_err(RunError::Spawn)?;
    let deadline = Instant::now() + options.timeout;
    let input = child.stdin().take().zip(options.stdin);
    let writer = input.map(|(mut pipe, bytes)| {
        // A child that exits without reading its input closes the pipe: not an error.
        thread::spawn(move || drop(pipe.write_all(&bytes)))
    });
    let (sender, receiver) = mpsc::channel();
    let readers = [
        child.stdout().take().map(Stream::Out),
        child.stderr().take().map(Stream::Err),
    ]
    .into_iter()
    .flatten()
    .map(|stream| {
        let sender = sender.clone();
        let sink = match stream {
            Stream::Out(_) => options.stdout,
            Stream::Err(_) => options.stderr,
        };
        thread::spawn(move || {
            let is_out = matches!(stream, Stream::Out(_));
            let _ = sender.send((is_out, pump(stream, sink)));
        })
    })
    .count();
    drop(sender);

    let watched = watch(&mut child, deadline, options.cancel);
    let was_running = !matches!(watched, Ok(Watched::Exited));
    let stopped = platform::stop(&mut child, was_running);
    // The tree is gone, so its pipes have closed unless something outside it holds them.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut read_error = None;
    let closes_by = Instant::now() + GRACE;
    for _ in 0..readers {
        let remaining = closes_by.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining) {
            Ok((true, Ok(bytes))) => stdout = bytes,
            Ok((false, Ok(bytes))) => stderr = bytes,
            Ok((_, Err(error))) => read_error = Some(error),
            Err(_) => {
                return Err(RunError::CleanupUnconfirmed(format!(
                    "{CLEANUP_UNCONFIRMED}: its output stayed open after its processes ended"
                )));
            }
        }
    }
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    stopped?;
    match watched {
        Err(error) => Err(RunError::Io(error)),
        Ok(Watched::TimedOut) => Err(RunError::TimedOut),
        Ok(Watched::Interrupted) => Err(RunError::Interrupted),
        Ok(Watched::Exited) => match read_error {
            Some(error) => Err(RunError::Io(error)),
            None => {
                let status = leader(&mut child).wait().map_err(RunError::Io)?;
                Ok(Finished {
                    status,
                    stdout,
                    stderr,
                })
            }
        },
    }
}

#[cfg(test)]
thread_local! {
    /// How many commands [`run`] has started on this thread: a process costs tens of
    /// milliseconds on Windows, so some tests hold their number.
    pub static RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Ends a unit test gives to commands instead of running them, for what no portable
/// command does on demand: outlast a timeout of minutes, or leave a process that cannot
/// be confirmed gone. They hold for commands started on the test's own thread.
#[cfg(test)]
pub mod stand_in {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::Path;
    use std::process::{Command, ExitStatus};

    use super::{Finished, RunError};

    type End = Result<Finished, RunError>;

    struct Expected {
        program: String,
        argument: String,
        ends: VecDeque<End>,
    }

    thread_local! {
        static EXPECTED: RefCell<Option<Expected>> = const { RefCell::new(None) };
    }

    /// The ends given to a test's commands; dropped, it fails the test when a command that
    /// should have taken one never ran.
    #[must_use]
    pub struct Ends(());

    /// End the next commands that run `program`, named without its extension, with
    /// `argument` among their arguments as `ends` say, in that order.
    pub fn ends(program: &str, argument: &str, ends: impl IntoIterator<Item = End>) -> Ends {
        EXPECTED.set(Some(Expected {
            program: program.to_owned(),
            argument: argument.to_owned(),
            ends: ends.into_iter().collect(),
        }));
        Ends(())
    }

    /// A command that exits 0 having written `stdout`.
    pub fn succeeds(stdout: &str) -> End {
        Ok(Finished {
            status: ExitStatus::default(),
            stdout: stdout.as_bytes().to_vec(),
            stderr: Vec::new(),
        })
    }

    pub(super) fn next(command: &Command) -> Option<End> {
        EXPECTED.with_borrow_mut(|expected| {
            let expected = expected.as_mut()?;
            let named = Path::new(command.get_program()).file_stem()? == expected.program.as_str();
            let given = command
                .get_args()
                .any(|argument| argument == expected.argument.as_str());
            if named && given {
                expected.ends.pop_front()
            } else {
                None
            }
        })
    }

    impl Drop for Ends {
        fn drop(&mut self) {
            let left = EXPECTED.take().map_or(0, |expected| expected.ends.len());
            if !std::thread::panicking() {
                assert_eq!(left, 0, "commands with a given end that never ran");
            }
        }
    }
}

enum Stream {
    Out(ChildStdout),
    Err(ChildStderr),
}

/// Read `stream` to its end, keeping it or passing each piece on as `sink` says.
fn pump(stream: Stream, sink: Sink) -> io::Result<Vec<u8>> {
    let mut reader: Box<dyn Read> = match stream {
        Stream::Out(pipe) => Box::new(pipe),
        Stream::Err(pipe) => Box::new(pipe),
    };
    let mut kept = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => return Ok(kept),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let piece = &buffer[..count];
        // A closed stdout or stderr of relkit's is its reader's choice: keep draining.
        match sink {
            Sink::Capture => kept.extend_from_slice(piece),
            Sink::Stdout => {
                let mut out = io::stdout().lock();
                let _ = out.write_all(piece).and_then(|()| out.flush());
            }
            Sink::Stderr => {
                let mut out = io::stderr().lock();
                let _ = out.write_all(piece).and_then(|()| out.flush());
            }
        }
    }
}

enum Watched {
    Exited,
    TimedOut,
    Interrupted,
}

/// Wait until the leader exits, the deadline passes or a stop is requested.
fn watch(
    child: &mut Box<dyn ChildWrapper>,
    deadline: Instant,
    cancel: &Cancel,
) -> io::Result<Watched> {
    // Short commands end within a millisecond or two; long ones are looked at every 20,
    // which is also how soon a stop request is seen. Where a pause can end at the
    // leader's exit, it does.
    let mut pause = Duration::from_millis(1);
    loop {
        if let Some(status) = leader(child).try_wait()? {
            if platform::ended_by_console_event(&status) && requested_soon(cancel) {
                return Ok(Watched::Interrupted);
            }
            return Ok(Watched::Exited);
        }
        if cancel.requested() {
            return Ok(Watched::Interrupted);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(Watched::TimedOut);
        }
        platform::pause(child, pause.min(deadline - now));
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

/// Whether a stop is requested within a second: a console event that ended a child was
/// sent to relkit as well, and relkit may take it a moment later.
fn requested_soon(cancel: &Cancel) -> bool {
    let until = Instant::now() + Duration::from_secs(1);
    while !cancel.requested() && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    cancel.requested()
}

/// The native process at the root of the tree.
pub(crate) fn leader(child: &mut Box<dyn ChildWrapper>) -> &mut Child {
    // SAFETY: only `Child`'s own wait and kill, and on Windows the read of its main
    // thread's handle, are called through this reference. Its wait caches the exit status
    // inside `Child`, and every wrapper's wait reads it back from there, so no wrapper's
    // state is bypassed.
    unsafe { child.as_mut().try_inner_child_mut() }.expect("relkit spawns native processes only")
}

fn returncode(status: &ExitStatus) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return -i64::from(signal);
        }
        i64::from(status.code().unwrap_or(-1))
    }
    #[cfg(windows)]
    {
        // Windows exit codes are unsigned: 0xC000013A, not a negative number.
        i64::from(status.code().unwrap_or(-1) as u32)
    }
}

#[cfg(windows)]
mod platform {
    use std::any::Any;
    use std::io;
    use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::ChildExt;
    use std::process::ExitStatus;
    use std::time::{Duration, Instant};

    use process_wrap::std::{
        ChildWrapper, CommandWrap, CreationFlags, JobObject, JobObjectChild, JobObjectHandle,
        KillOnDrop,
    };
    use windows::Win32::Foundation::{
        ERROR_INVALID_PARAMETER, HANDLE, STATUS_CONTROL_C_EXIT, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Console::GetConsoleCP;
    use windows::Win32::System::JobObjects::{
        IsProcessInJob, JobObjectBasicProcessIdList, QueryInformationJobObject,
    };
    use windows::Win32::System::Threading::{
        CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenProcess,
        PROCESS_CREATION_FLAGS, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        ResumeThread, WaitForSingleObject,
    };
    use windows::core::BOOL;

    use super::{CLEANUP_UNCONFIRMED, GRACE, RunError, leader};

    /// The child starts suspended and stays so after it is put in the job: an explicit
    /// suspension is left to the caller, so the job wrapper does not resume the child by
    /// walking every thread on the machine, which takes tens of milliseconds. [`resume`]
    /// resumes its one thread by the handle its start returned.
    pub fn contain(command: &mut CommandWrap) {
        contain_with(command, CREATE_NEW_PROCESS_GROUP);
    }

    /// As [`contain`], in this process's group, so that a Ctrl-C reaches the child.
    pub fn contain_taking_ctrl_c(command: &mut CommandWrap) {
        contain_with(command, PROCESS_CREATION_FLAGS(0));
    }

    /// Whether this process has a console, one without a window included: what an editor
    /// or an agent starts usually has such a one, and a child sharing it opens no window.
    fn has_console() -> bool {
        // SAFETY: plain call; it answers 0 only without a console.
        unsafe { GetConsoleCP() != 0 }
    }

    /// Whether `status` is how a console event, such as Ctrl-Break or the closing of the
    /// console, ends a process that does not handle it. Those reach every process at the
    /// console, whatever its group.
    pub fn ended_by_console_event(status: &ExitStatus) -> bool {
        status.code() == Some(STATUS_CONTROL_C_EXIT.0)
    }

    fn contain_with(command: &mut CommandWrap, group: PROCESS_CREATION_FLAGS) {
        let console = if has_console() {
            PROCESS_CREATION_FLAGS(0)
        } else {
            CREATE_NO_WINDOW
        };
        command.wrap(CreationFlags((console | group | CREATE_SUSPENDED).0));
        command.wrap(JobObject);
        command.wrap(KillOnDrop);
    }

    /// Let the started child run, now that it is in its job.
    pub fn resume(child: &mut Box<dyn ChildWrapper>) -> io::Result<()> {
        let thread = HANDLE(leader(child).main_thread_handle().as_raw_handle());
        // SAFETY: the handle is the child's main thread's, open while `child` is.
        match unsafe { ResumeThread(thread) } {
            1 => Ok(()),
            u32::MAX => Err(io::Error::last_os_error()),
            count => Err(io::Error::other(format!(
                "the started command's thread had a suspend count of {count}, not 1"
            ))),
        }
    }

    /// Wait up to `pause` for the leader to exit. A sleep of the same length would keep a
    /// command that ends just after a look waiting for the next one, at worst about as
    /// long again as it ran.
    pub fn pause(child: &mut Box<dyn ChildWrapper>, pause: Duration) {
        let milliseconds = u32::try_from(pause.as_nanos().div_ceil(1_000_000)).unwrap_or(u32::MAX);
        // SAFETY: the handle is open while `child` is. A failed wait only ends the pause
        // early; the caller looks at the leader again either way.
        unsafe { WaitForSingleObject(HANDLE(leader(child).as_raw_handle()), milliseconds) };
    }

    fn unconfirmed(_: impl std::fmt::Debug) -> RunError {
        RunError::CleanupUnconfirmed(CLEANUP_UNCONFIRMED.into())
    }

    /// Terminate the job and wait until every process that was in it is gone.
    pub fn stop(child: &mut Box<dyn ChildWrapper>, _was_running: bool) -> Result<(), RunError> {
        let deadline = Instant::now() + GRACE;
        let job = job_of(child.as_ref()).ok_or_else(|| unconfirmed("no job"))?;
        // The job's process count can reach zero before a process's teardown releases its
        // working directory, so each member is held open and waited on itself. Handles
        // are taken before termination removes the members from the job.
        let members = members(&job).map_err(unconfirmed)?;
        job.terminate(1).map_err(unconfirmed)?;
        for member in &members {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let milliseconds = u32::try_from(remaining.as_millis()).unwrap_or(u32::MAX);
            // SAFETY: the handle is open and owned by `member` for this call.
            let waited =
                unsafe { WaitForSingleObject(HANDLE(member.as_raw_handle()), milliseconds) };
            if waited != WAIT_OBJECT_0 {
                return Err(unconfirmed(waited));
            }
        }
        let native = leader(child);
        if native.try_wait().map_err(unconfirmed)?.is_none() {
            native.kill().map_err(unconfirmed)?;
        }
        loop {
            if native.try_wait().map_err(unconfirmed)?.is_some() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(unconfirmed("leader"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn job_of(child: &dyn ChildWrapper) -> Option<JobObjectHandle> {
        let mut current = child;
        loop {
            if let Some(job) = (current as &dyn Any).downcast_ref::<JobObjectChild>() {
                return Some(job.job_handle().clone());
            }
            let next = current.inner();
            if std::ptr::addr_eq(current, next) {
                return None;
            }
            current = next;
        }
    }

    #[repr(C)]
    struct ProcessIdList {
        assigned: u32,
        listed: u32,
        ids: [usize; 1024],
    }

    /// A waitable handle to each process in `job` now.
    fn members(job: &JobObjectHandle) -> windows::core::Result<Vec<OwnedHandle>> {
        let mut list = Box::new(ProcessIdList {
            assigned: 0,
            listed: 0,
            ids: [0; 1024],
        });
        let job_handle = HANDLE(job.as_handle().as_raw_handle());
        // SAFETY: `list` is a writable buffer of the size given, laid out as the
        // JOBOBJECT_BASIC_PROCESS_ID_LIST the call fills.
        unsafe {
            QueryInformationJobObject(
                Some(job_handle),
                JobObjectBasicProcessIdList,
                std::ptr::from_mut(list.as_mut()).cast(),
                std::mem::size_of::<ProcessIdList>() as u32,
                None,
            )?;
        }
        let mut handles = Vec::new();
        for &id in &list.ids[..list.listed as usize] {
            // SAFETY: plain call; a returned handle is owned below.
            let opened = unsafe {
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    id as u32,
                )
            };
            let handle = match opened {
                Ok(handle) => handle,
                // The process exited before its handle could be opened.
                Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => continue,
                Err(error) => return Err(error),
            };
            // SAFETY: `handle` was just opened and is owned by nothing else.
            let owned = unsafe { OwnedHandle::from_raw_handle(handle.0) };
            let mut member = BOOL(0);
            // SAFETY: both handles are open; `member` is writable.
            unsafe { IsProcessInJob(handle, Some(job_handle), &mut member)? };
            // A reused process id must never make relkit wait on an unrelated process.
            if member.as_bool() {
                handles.push(owned);
            }
        }
        Ok(handles)
    }
}

#[cfg(unix)]
mod platform {
    use std::process::ExitStatus;
    use std::time::{Duration, Instant};

    use process_wrap::std::{ChildWrapper, CommandWrap, ProcessGroup};

    use super::{CLEANUP_UNCONFIRMED, GRACE, RunError, leader, returncode};

    pub fn contain(command: &mut CommandWrap) {
        command.wrap(ProcessGroup::leader());
    }

    /// A Unix child runs from its start.
    pub fn resume(_: &mut Box<dyn ChildWrapper>) -> std::io::Result<()> {
        Ok(())
    }

    pub fn pause(_: &mut Box<dyn ChildWrapper>, pause: Duration) {
        std::thread::sleep(pause);
    }

    /// A Unix child leads its own group, which no terminal signal reaches.
    pub fn ended_by_console_event(_: &ExitStatus) -> bool {
        false
    }

    fn signal(group: libc::pid_t, signal: libc::c_int) -> bool {
        // SAFETY: killpg takes plain integers and touches no memory of ours.
        unsafe { libc::killpg(group, signal) == 0 }
    }

    /// Whether the group may still have a member: only ESRCH confirms it is gone. EPERM,
    /// which Darwin also answers for a group of zombies, stays unconfirmed.
    fn alive(group: libc::pid_t) -> bool {
        signal(group, 0) || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }

    /// An exit that confirms a cooperative stop: success, relkit's interrupted code 3,
    /// a developer tool's 130, or the SIGINT or SIGTERM it was sent.
    fn cancellation_confirmed(code: i64) -> bool {
        [
            0,
            3,
            130,
            -i64::from(libc::SIGINT),
            -i64::from(libc::SIGTERM),
        ]
        .contains(&code)
    }

    fn unconfirmed(_: impl std::fmt::Debug) -> RunError {
        RunError::CleanupUnconfirmed(CLEANUP_UNCONFIRMED.into())
    }

    /// End the group: SIGTERM, five seconds, SIGKILL, then confirm it is gone.
    pub fn stop(child: &mut Box<dyn ChildWrapper>, was_running: bool) -> Result<(), RunError> {
        let group = libc::pid_t::try_from(child.id()).map_err(unconfirmed)?;
        let mut forced = false;
        signal(group, libc::SIGTERM);
        let deadline = Instant::now() + GRACE;
        loop {
            // Reap the leader, so its zombie is not mistaken for the rest of the group.
            leader(child).try_wait().map_err(unconfirmed)?;
            if !alive(group) {
                break;
            }
            if Instant::now() >= deadline {
                forced = true;
                signal(group, libc::SIGKILL);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let native = leader(child);
        if native.try_wait().map_err(unconfirmed)?.is_none() {
            native.kill().map_err(unconfirmed)?;
            forced = true;
        }
        let deadline = Instant::now() + GRACE;
        let status = loop {
            if let Some(status) = native.try_wait().map_err(unconfirmed)? {
                break status;
            }
            if Instant::now() >= deadline {
                return Err(unconfirmed("leader"));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        while alive(group) {
            if Instant::now() >= deadline {
                return Err(unconfirmed("group"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // SIGKILL cannot acknowledge a nested runner's own cleanup, and an abnormal exit
        // after being asked to stop cannot confirm it either.
        if forced || (was_running && !cancellation_confirmed(returncode(&status))) {
            return Err(RunError::CleanupUnconfirmed(
                "owned command cleanup is unconfirmed after forced or abnormal termination; \
                 retain its state lock"
                    .into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! The children here are this test executable itself, started in a helper role:
    //! that runs the same way on every platform and needs no shell.

    use super::*;

    const ROLE: &str = "RELKIT_PROCESS_TEST_ROLE";
    const HELPER: &str = "process::tests::helper_role";
    /// What a helper prints once it runs, on a line the test harness has begun.
    const ANNOUNCED: &str = "helper-is-running";
    /// How soon an ended tree must be gone. A process that survives keeps running for the
    /// 60 seconds its helper sleeps, so half of that still tells the two apart. The extra
    /// margin covers a machine busy with other test runs, where 10 seconds was once
    /// exceeded.
    const TREE_ENDED_WITHIN: Duration = Duration::from_secs(30);

    fn helper(role: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().expect("test executable"));
        command
            .args(["--exact", HELPER, "--nocapture", "--test-threads=1"])
            .env(ROLE, role);
        command
    }

    /// Not a test: the behaviour of a child the tests below start. Without the role
    /// variable it does nothing.
    #[test]
    fn helper_role() {
        let Ok(role) = std::env::var(ROLE) else {
            return;
        };
        match role.as_str() {
            "streams" => {
                // More than a pipe buffer on each stream, error first.
                let block = "e".repeat(1024);
                for _ in 0..512 {
                    eprintln!("{block}");
                }
                println!("out-marker");
                eprintln!("err-marker");
                std::process::exit(7);
            }
            "echo-input" => {
                let mut input = Vec::new();
                std::io::stdin().read_to_end(&mut input).expect("input");
                println!("input={}", String::from_utf8_lossy(&input));
                std::process::exit(0);
            }
            "sleep" => {
                thread::sleep(Duration::from_secs(60));
                std::process::exit(0);
            }
            "sleep-with-grandchild" => {
                // The grandchild inherits the output pipes: only ending the whole tree
                // closes them before it would exit by itself.
                let _grandchild = helper("sleep").spawn().expect("grandchild");
                thread::sleep(Duration::from_secs(60));
                std::process::exit(0);
            }
            "announce-with-grandchild" => {
                let _grandchild = helper("sleep").spawn().expect("grandchild");
                println!("{ANNOUNCED}");
                thread::sleep(Duration::from_secs(60));
                std::process::exit(0);
            }
            "exit-leaving-grandchild" => {
                let _grandchild = helper("sleep").spawn().expect("grandchild");
                std::process::exit(0);
            }
            #[cfg(windows)]
            "report-console" => {
                let mut attached = [0; 64];
                // SAFETY: plain calls that read this process's console; the first fills
                // the list it is given.
                let (count, window) = unsafe {
                    use windows::Win32::System::Console::{
                        GetConsoleProcessList, GetConsoleWindow,
                    };
                    (GetConsoleProcessList(&mut attached), GetConsoleWindow())
                };
                println!("attached={count} window={}", !window.is_invalid());
                std::process::exit(0);
            }
            #[cfg(windows)]
            "run-a-reporter" => {
                let finished = run(
                    helper("report-console"),
                    Options::capture(Duration::from_secs(60), &Cancel::new()),
                )
                .expect("finished");
                print!("{}", String::from_utf8_lossy(&finished.stdout));
                std::process::exit(0);
            }
            #[cfg(windows)]
            "sleep-a-moment" => {
                thread::sleep(Duration::from_secs(2));
                std::process::exit(0);
            }
            #[cfg(windows)]
            "run-under-ctrl-c" => {
                send(windows::Win32::System::Console::CTRL_C_EVENT);
                // Not the request the event sets, so the child runs on if it may.
                let finished = run(
                    helper("sleep-a-moment"),
                    Options::capture(Duration::from_secs(60), &Cancel::new()),
                )
                .expect("finished");
                assert!(INTERRUPTS.requested(), "no Ctrl-C came");
                println!("child ended {:#x}", finished.returncode());
                std::process::exit(0);
            }
            #[cfg(windows)]
            "run-under-ctrl-break" => {
                send(windows::Win32::System::Console::CTRL_BREAK_EVENT);
                let outcome = run(
                    helper("sleep"),
                    Options::capture(Duration::from_secs(60), interrupts()),
                );
                println!("outcome {outcome:?}");
                std::process::exit(0);
            }
            #[cfg(unix)]
            "ignore-term" => {
                // SAFETY: setting a signal disposition before any thread of ours runs.
                unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
                let _grandchild = helper("sleep").spawn().expect("grandchild");
                thread::sleep(Duration::from_secs(60));
                std::process::exit(0);
            }
            other => panic!("unknown role {other}"),
        }
    }

    /// Send `event` to every process at this one's console shortly. What started this
    /// process may have turned Ctrl-C off for it.
    #[cfg(windows)]
    fn send(event: u32) {
        use windows::Win32::System::Console::{GenerateConsoleCtrlEvent, SetConsoleCtrlHandler};
        // SAFETY: plain call on this process's own console.
        unsafe { SetConsoleCtrlHandler(None, false) }.expect("Ctrl-C on");
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(700));
            // SAFETY: as above.
            unsafe { GenerateConsoleCtrlEvent(event, 0) }.expect("sent");
        });
    }

    /// What `role` prints when it is started with `flags`, as relkit is by a hook, an
    /// editor or a service.
    #[cfg(windows)]
    fn printed_by(role: &str, flags: u32) -> String {
        use std::os::windows::process::CommandExt;
        let output = helper(role).creation_flags(flags).output().expect("ran");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[cfg(windows)]
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    #[cfg(windows)]
    const DETACHED_PROCESS: u32 = 0x0000_0008;

    /// A command joins the console relkit has, though that one has no window, instead of
    /// starting a console host of its own; without a console it still opens no window.
    #[cfg(windows)]
    #[test]
    fn a_command_shares_the_console_and_never_opens_a_window() {
        let shared = printed_by("run-a-reporter", CREATE_NO_WINDOW);
        assert!(shared.contains("attached=2 window=false"), "{shared}");
        let own = printed_by("run-a-reporter", DETACHED_PROCESS);
        assert!(own.contains("attached=1 window=false"), "{own}");
    }

    /// Ctrl-C at the shared console is relkit's to answer, from its first command on: the
    /// command runs on, and relkit is there to end it.
    #[cfg(windows)]
    #[test]
    fn a_ctrl_c_reaches_relkit_and_not_its_command() {
        let printed = printed_by("run-under-ctrl-c", CREATE_NO_WINDOW);
        assert!(printed.contains("child ended 0x0"), "{printed}");
    }

    /// Ctrl-Break ends the command itself, possibly before relkit takes the event: the
    /// run is interrupted all the same, not a command that failed.
    #[cfg(windows)]
    #[test]
    fn a_ctrl_break_that_ends_the_command_interrupts_the_run() {
        let printed = printed_by("run-under-ctrl-break", CREATE_NO_WINDOW);
        assert!(printed.contains("outcome Err(Interrupted)"), "{printed}");
    }

    #[test]
    fn both_streams_are_kept_apart_and_the_exit_code_is_returned() {
        let cancel = Cancel::new();
        let finished = run(
            helper("streams"),
            Options::capture(Duration::from_secs(60), &cancel),
        )
        .expect("finished");
        assert_eq!(finished.returncode(), 7);
        let stdout = String::from_utf8_lossy(&finished.stdout);
        let stderr = String::from_utf8_lossy(&finished.stderr);
        assert!(stdout.contains("out-marker"), "{stdout}");
        assert!(!stdout.contains("err-marker"));
        assert!(stderr.ends_with("err-marker\n") || stderr.ends_with("err-marker\r\n"));
        assert!(stderr.len() > 512 * 1024, "{}", stderr.len());
    }

    #[test]
    fn input_reaches_the_child_and_is_closed() {
        let cancel = Cancel::new();
        let mut options = Options::capture(Duration::from_secs(60), &cancel);
        options.stdin = Some(b"abc".to_vec());
        let finished = run(helper("echo-input"), options).expect("finished");
        assert!(finished.success());
        assert!(String::from_utf8_lossy(&finished.stdout).contains("input=abc"));
    }

    #[test]
    fn a_timeout_ends_the_whole_tree() {
        let cancel = Cancel::new();
        let started = Instant::now();
        let outcome = run(
            helper("sleep-with-grandchild"),
            Options::capture(Duration::from_millis(500), &cancel),
        );
        assert!(matches!(outcome, Err(RunError::TimedOut)), "{outcome:?}");
        // A surviving grandchild would hold the output open for its 60 seconds.
        assert!(
            started.elapsed() < TREE_ENDED_WITHIN,
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_cancel_ends_the_whole_tree() {
        let cancel = std::sync::Arc::new(Cancel::new());
        let requester = {
            let cancel = cancel.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(300));
                cancel.request();
            })
        };
        let started = Instant::now();
        let outcome = run(
            helper("sleep-with-grandchild"),
            Options::capture(Duration::from_secs(60), &cancel),
        );
        requester.join().expect("requester");
        assert!(matches!(outcome, Err(RunError::Interrupted)), "{outcome:?}");
        assert!(
            started.elapsed() < TREE_ENDED_WITHIN,
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_grandchild_left_behind_by_a_finished_leader_is_ended() {
        let cancel = Cancel::new();
        let started = Instant::now();
        let finished = run(
            helper("exit-leaving-grandchild"),
            Options::capture(Duration::from_secs(60), &cancel),
        )
        .expect("finished");
        assert!(finished.success());
        assert!(
            started.elapsed() < TREE_ENDED_WITHIN,
            "{:?}",
            started.elapsed()
        );
    }

    /// Each way a contained child starts on Windows: as a command relkit runs, and as a
    /// pinned build relkit hands an invocation to.
    #[cfg(windows)]
    type Start = fn(Command) -> io::Result<Box<dyn ChildWrapper>>;
    #[cfg(windows)]
    const STARTS: [(&str, Start); 2] = [
        ("a command", start),
        ("a build taking Ctrl-C", start_taking_ctrl_c),
    ];

    /// Start `role` contained by `start`, with its standard output piped back, and a
    /// channel that gets `true` when the helper announces itself and `false` when its
    /// output closes. A start that leaves the job wrapper to resume the child fails here:
    /// its thread is then running already, not suspended once.
    #[cfg(windows)]
    fn launched(role: &str, start: Start) -> (Box<dyn ChildWrapper>, mpsc::Receiver<bool>) {
        use std::io::BufRead;
        let mut command = helper(role);
        command.stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = start(command).expect("started");
        let stdout = child.stdout().take().expect("stdout");
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            for line in io::BufReader::new(stdout).lines() {
                if line.is_ok_and(|line| line.contains(ANNOUNCED)) {
                    let _ = sender.send(true);
                }
            }
            let _ = sender.send(false);
        });
        (child, receiver)
    }

    /// The child is in its job and runs: a child left suspended never announces itself,
    /// and ending the job ends the grandchild that holds the output open.
    #[cfg(windows)]
    #[test]
    fn a_started_child_runs_inside_its_job_with_what_it_starts() {
        use std::os::windows::io::{AsHandle, AsRawHandle};
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::IsProcessInJob;
        use windows::core::BOOL;
        for (what, start) in STARTS {
            let (mut child, lines) = launched("announce-with-grandchild", start);
            let job = platform::job_of(child.as_ref()).expect("job");
            let mut member = BOOL(0);
            // SAFETY: both handles are open while `child` and `job` are; `member` is
            // writable.
            unsafe {
                IsProcessInJob(
                    HANDLE(leader(&mut child).as_raw_handle()),
                    Some(HANDLE(job.as_handle().as_raw_handle())),
                    &mut member,
                )
            }
            .expect("job membership");
            assert!(member.as_bool(), "{what}: the child is outside its job");
            assert_eq!(
                lines.recv_timeout(TREE_ENDED_WITHIN),
                Ok(true),
                "{what}: the child never ran"
            );
            platform::stop(&mut child, true).expect("stopped");
            assert_eq!(lines.recv_timeout(TREE_ENDED_WITHIN), Ok(false), "{what}");
        }
    }

    /// A child dropped without being stopped, as on a panic inside a run, takes its whole
    /// tree with it: the grandchild holding the output open is gone too.
    #[cfg(windows)]
    #[test]
    fn dropping_a_started_child_ends_its_whole_tree() {
        for (what, start) in STARTS {
            let (child, lines) = launched("announce-with-grandchild", start);
            assert_eq!(lines.recv_timeout(TREE_ENDED_WITHIN), Ok(true), "{what}");
            drop(child);
            assert_eq!(lines.recv_timeout(TREE_ENDED_WITHIN), Ok(false), "{what}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_group_that_ignores_sigterm_is_killed_and_reported_unconfirmed() {
        let cancel = Cancel::new();
        let started = Instant::now();
        let outcome = run(
            helper("ignore-term"),
            Options::capture(Duration::from_millis(500), &cancel),
        );
        match outcome {
            Err(RunError::CleanupUnconfirmed(message)) => {
                assert!(
                    message.contains("forced or abnormal termination"),
                    "{message}"
                );
            }
            other => panic!("expected an unconfirmed cleanup, got {other:?}"),
        }
        let elapsed = started.elapsed();
        assert!(elapsed >= GRACE && elapsed < GRACE * 3, "{elapsed:?}");
    }

    #[test]
    fn a_missing_program_is_a_spawn_error() {
        let cancel = Cancel::new();
        let outcome = run(
            Command::new("relkit-no-such-program-anywhere"),
            Options::capture(Duration::from_secs(5), &cancel),
        );
        assert!(matches!(outcome, Err(RunError::Spawn(_))), "{outcome:?}");
    }

    /// Linux refuses to start a program that a file handle still has open for writing
    /// (`ETXTBSY`): an engine written just before it runs is in that state while a process
    /// another thread is starting still holds the handle. The run starts it once the
    /// handle is gone. A shell script, because the test executable is too large to copy.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_still_open_for_writing_starts_once_it_is_closed() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("busy");
        let mut file = std::fs::File::create(&path).expect("create");
        file.write_all(b"#!/bin/sh\necho started\n").expect("write");
        file.set_permissions(std::fs::Permissions::from_mode(0o755))
            .expect("mode");
        let closer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            drop(file);
        });
        let cancel = Cancel::new();
        let outcome = run(
            Command::new(&path),
            Options::capture(Duration::from_secs(10), &cancel),
        );
        closer.join().expect("closer");
        assert_eq!(outcome.expect("started").stdout, b"started\n");
    }
}
