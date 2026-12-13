use super::*;
use std::{
    ffi::c_void,
    io::{Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Command, Stdio},
    time::Instant,
};

type Handle = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct BasicLimits {
    process_user_time: i64,
    job_user_time: i64,
    flags: u32,
    minimum_working_set: usize,
    maximum_working_set: usize,
    active_processes: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}
#[repr(C)]
#[derive(Default)]
struct IoCounters {
    read_operations: u64,
    write_operations: u64,
    other_operations: u64,
    read_bytes: u64,
    write_bytes: u64,
    other_bytes: u64,
}
#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    basic: BasicLimits,
    io: IoCounters,
    process_memory: usize,
    job_memory: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(job: Handle, class: i32, info: *const c_void, size: u32) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn PeekNamedPipe(
        pipe: Handle,
        buffer: *mut c_void,
        size: u32,
        read: *mut u32,
        available: *mut u32,
        left: *mut u32,
    ) -> i32;
}

struct Job(Handle);
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Job {
    fn new(memory: usize) -> Result<Self, ExtensionError> {
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(ExtensionError::IsolationFailed);
        }
        let job = Self(handle);
        let mut limits = ExtendedLimits::default();
        limits.basic.flags = 0x2000 | 0x100 | 0x8; // KILL_ON_JOB_CLOSE | PROCESS_MEMORY | ACTIVE_PROCESS
        limits.basic.active_processes = 8;
        limits.process_memory = memory;
        let success = unsafe {
            SetInformationJobObject(
                handle,
                9,
                (&limits as *const ExtendedLimits).cast(),
                std::mem::size_of::<ExtendedLimits>() as u32,
            )
        };
        if success == 0 {
            return Err(ExtensionError::IsolationFailed);
        }
        Ok(job)
    }
}

fn drain<T: Read + AsRawHandle>(
    pipe: &mut T,
    output: &mut Vec<u8>,
    limit: usize,
) -> Result<(), ExtensionError> {
    loop {
        let mut available = 0u32;
        let result = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle().cast(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if result == 0 {
            return Ok(());
        } // EOF is normal once the owned process has exited.
        if available == 0 {
            return Ok(());
        }
        if available as usize > limit.saturating_sub(output.len()) {
            return Err(ExtensionError::OutputLimit);
        }
        let mut buffer = [0; 4096];
        let take = buffer.len().min(available as usize);
        let count = pipe
            .read(&mut buffer[..take])
            .map_err(|error| ExtensionError::Io(error.kind()))?;
        if count == 0 {
            return Ok(());
        }
        output.extend_from_slice(&buffer[..count]);
    }
}

pub(super) fn run(
    config: &PythonConfig,
    input: &str,
    cancellation: &Cancellation,
) -> Result<(Vec<u8>, usize), ExtensionError> {
    let job = Job::new(config.maximum_process_memory_bytes)?;
    let mut command = Command::new(&config.interpreter);
    command
        .args(["-I", "-S", "-B", "-u", "-c", include_str!("bridge.py")])
        .arg(&config.plugin)
        .env_clear()
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    // Keep only OS essentials, never cookies, tokens, proxy or Python path env.
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let mut child = command
        .spawn()
        .map_err(|error| ExtensionError::SpawnFailed(error.kind()))?;
    // Our bridge waits for stdin before importing a user plugin. Assignment
    // therefore precedes every plugin-controlled child process.
    if unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle().cast()) } == 0 {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ExtensionError::IsolationFailed);
    }
    let mut stdin = child
        .stdin
        .take()
        .ok_or(ExtensionError::Protocol("stdin unavailable"))?;
    if let Err(error) = stdin.write_all(input.as_bytes()) {
        drop(job);
        let _ = child.wait();
        return Err(ExtensionError::Io(error.kind()));
    }
    drop(stdin);
    let mut stdout = child
        .stdout
        .take()
        .ok_or(ExtensionError::Protocol("stdout unavailable"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or(ExtensionError::Protocol("stderr unavailable"))?;
    let mut output = Vec::new();
    let mut errors = Vec::new();
    let started = Instant::now();
    let outcome = loop {
        if cancellation.cancelled() {
            break Err(ExtensionError::Cancelled);
        }
        if started.elapsed() >= config.timeout {
            break Err(ExtensionError::Timeout);
        }
        if let Err(error) = drain(
            &mut stdout,
            &mut output,
            config.maximum_output_bytes.saturating_sub(errors.len()),
        ) {
            break Err(error);
        }
        if let Err(error) = drain(
            &mut stderr,
            &mut errors,
            config.maximum_output_bytes.saturating_sub(output.len()),
        ) {
            break Err(error);
        }
        if output.len().saturating_add(errors.len()) > config.maximum_output_bytes {
            break Err(ExtensionError::OutputLimit);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    break Err(ExtensionError::PluginFailed);
                }
                if let Err(error) = drain(
                    &mut stdout,
                    &mut output,
                    config.maximum_output_bytes.saturating_sub(errors.len()),
                ) {
                    break Err(error);
                }
                if let Err(error) = drain(
                    &mut stderr,
                    &mut errors,
                    config.maximum_output_bytes.saturating_sub(output.len()),
                ) {
                    break Err(error);
                }
                break Ok((output, errors.len()));
            }
            Ok(None) => {}
            Err(error) => break Err(ExtensionError::Io(error.kind())),
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    drop(job); // Kills any process still in the owned job, including descendants.
    let _ = child.wait();
    outcome
}
