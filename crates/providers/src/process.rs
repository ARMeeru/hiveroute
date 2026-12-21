//! Child process I/O with reader threads and process-tree termination on drop.

use crate::ProviderError;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

#[derive(Debug)]
pub enum Incoming {
    Message(Value),
    Malformed(String),
    Closed(String),
}

const STDERR_TAIL_LINES: usize = 40;

/// Process-tree guard. On Windows uses a Job Object with KILL_ON_JOB_CLOSE so grandchildren
/// are terminated too; on Unix it sends the process group a signal.
pub struct ProcessTreeGuard {
    pid: u32,
    #[cfg(windows)]
    job: Option<windows_sys::Win32::Foundation::HANDLE>,
}

// The Job handle is owned exclusively by the guard.
#[cfg(windows)]
unsafe impl Send for ProcessTreeGuard {}

impl ProcessTreeGuard {
    pub fn new(pid: u32) -> Self {
        #[cfg(windows)]
        {
            let job = unsafe { create_kill_on_close_job() };
            Self { pid, job }
        }
        #[cfg(not(windows))]
        {
            Self { pid }
        }
    }

    #[cfg(windows)]
    pub fn assign(&mut self, child: &Child) -> bool {
        use std::os::windows::io::AsRawHandle;
        let Some(job) = self.job else { return false };
        let ok = unsafe {
            windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(
                job,
                child.as_raw_handle() as _,
            )
        };
        ok != 0
    }

    #[cfg(not(windows))]
    pub fn assign(&mut self, _child: &Child) -> bool {
        false
    }

    pub fn terminate(&mut self) {
        #[cfg(windows)]
        {
            if let Some(job) = self.job.take() {
                unsafe {
                    windows_sys::Win32::System::JobObjects::TerminateJobObject(job, 1);
                    windows_sys::Win32::Foundation::CloseHandle(job);
                }
            }
            // Fallback / belt-and-braces: taskkill the tree.
            let _ = Command::new("taskkill")
                .args(["/PID", &self.pid.to_string(), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(not(windows))]
        {
            let _ = Command::new("kill")
                .args(["-TERM", &format!("-{}", self.pid)])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

impl Drop for ProcessTreeGuard {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(windows)]
unsafe fn create_kill_on_close_job() -> Option<windows_sys::Win32::Foundation::HANDLE> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
    if job.is_null() {
        return None;
    }
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let ok = SetInformationJobObject(
        job,
        JobObjectExtendedLimitInformation,
        &info as *const _ as *const c_void,
        std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
    );
    if ok == 0 {
        windows_sys::Win32::Foundation::CloseHandle(job);
        return None;
    }
    Some(job)
}

/// A running provider process with line-delimited JSON channels.
pub struct ProcessIo {
    pub child: Child,
    pub rx: mpsc::Receiver<Incoming>,
    pub stderr_tail: Arc<Mutex<VecDeque<String>>>,
    guard: ProcessTreeGuard,
    reader: Option<JoinHandle<()>>,
    stderr_reader: Option<JoinHandle<()>>,
    closed: Arc<AtomicBool>,
}

impl ProcessIo {
    pub fn spawn(command: Command) -> Result<Self, ProviderError> {
        Self::spawn_with_stdin(command, Stdio::piped())
    }

    /// These CLIs receive the prompt via argv and may wait for EOF before replying.
    pub fn spawn_one_shot(command: Command) -> Result<Self, ProviderError> {
        Self::spawn_with_stdin(command, Stdio::null())
    }

    fn spawn_with_stdin(mut command: Command, stdin: Stdio) -> Result<Self, ProviderError> {
        command
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| {
            ProviderError::Spawn(format!("{}: {e}", command.get_program().to_string_lossy()))
        })?;
        let pid = child.id();
        let mut guard = ProcessTreeGuard::new(pid);
        let assigned = guard.assign(&child);
        if !assigned {
            // Not fatal: terminate() still runs taskkill fallback.
        }
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ProviderError::Spawn("stdout pipe unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| ProviderError::Spawn("stderr pipe unavailable".into()))?;

        let (tx, rx) = mpsc::channel::<Incoming>();
        let closed = Arc::new(AtomicBool::new(false));
        let closed_reader = closed.clone();
        let reader = thread::Builder::new()
            .name(format!("hive-provider-{pid}-stdout"))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut buf = String::new();
                loop {
                    buf.clear();
                    match reader.read_line(&mut buf) {
                        Ok(0) => {
                            let _ = tx.send(Incoming::Closed("stdout EOF".into()));
                            break;
                        }
                        Ok(_) => {
                            let line = buf.trim_end_matches(['\r', '\n']);
                            if line.trim().is_empty() {
                                continue;
                            }
                            match serde_json::from_str::<Value>(line) {
                                Ok(v) => {
                                    if tx.send(Incoming::Message(v)).is_err() {
                                        break;
                                    }
                                }
                                Err(e) => {
                                    let preview: String = line.chars().take(80).collect();
                                    if tx
                                        .send(Incoming::Malformed(format!(
                                            "malformed JSON from provider ({e}): {preview}"
                                        )))
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            if !closed_reader.load(Ordering::SeqCst) {
                                let _ =
                                    tx.send(Incoming::Closed(format!("stdout read error: {e}")));
                            }
                            break;
                        }
                    }
                }
                closed_reader.store(true, Ordering::SeqCst);
            })
            .map_err(|e| ProviderError::Spawn(format!("failed to start reader thread: {e}")))?;

        let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
        let tail_writer = stderr_tail.clone();
        let stderr_reader = thread::Builder::new()
            .name(format!("hive-provider-{pid}-stderr"))
            .spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(mut q) = tail_writer.lock() {
                        if q.len() >= STDERR_TAIL_LINES {
                            q.pop_front();
                        }
                        q.push_back(line);
                    }
                }
            })
            .ok();

        Ok(Self {
            child,
            rx,
            stderr_tail,
            guard,
            reader: Some(reader),
            stderr_reader,
            closed,
        })
    }

    pub fn write_json(&mut self, value: &Value) -> Result<(), ProviderError> {
        let line = serde_json::to_string(value)
            .map_err(|e| ProviderError::Protocol(format!("failed to serialize request: {e}")))?;
        // Check for an already-exited child to produce a clear error.
        if let Ok(Some(status)) = self.child.try_wait() {
            return Err(ProviderError::ProcessExited(format!(
                "process exited with {status}; stderr: {}",
                self.stderr_summary()
            )));
        }
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or_else(|| ProviderError::Io("provider stdin closed".into()))?;
        stdin
            .write_all(line.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|e| ProviderError::Io(format!("failed to write to provider stdin: {e}")))
    }

    pub fn stderr_summary(&self) -> String {
        match self.stderr_tail.lock() {
            Ok(q) if !q.is_empty() => q.iter().cloned().collect::<Vec<_>>().join(" | "),
            _ => "no stderr output".into(),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

impl Drop for ProcessIo {
    fn drop(&mut self) {
        // Kill the whole tree first, then reap the direct child.
        self.guard.terminate();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.reader.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stderr_reader.take() {
            let _ = h.join();
        }
    }
}
