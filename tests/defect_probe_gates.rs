//! Layered gates for the frontend rewrite's defect-probe corpus.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use mora::flow::json::{self, JsonValue};
use mora::test_support::TempDir;

const MANIFEST_PATH: &str = "tests/fixtures/defect_probes/manifest.json";
const PROBE_PREFIX: &str = "tests/fixtures/defect_probes/";
const CLASSIFICATIONS: [&str; 4] = ["Contract", "Regression", "Characterization", "Known-defect"];
const EXPECTATIONS: [&str; 4] = ["success", "runtime_error", "compile_error", "deadlock"];
const ADR_SUPERSEDED_PROBES: [&str; 11] = [
    "p1_union",
    "p8_indexassign",
    "p8b_indexassign",
    "p8c_legit_index",
    "p8d_dict_index",
    "p10_assign_drop",
    "p11_assign_drop_dict",
    "v3_15_task_decl",
    "v3_16_fn_decl",
    "v3_17_struct_field_write",
    "v3_31_dict_index_static_type",
];

type ProbeResult<T> = Result<T, Box<dyn Error>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Any,
    Windows,
    Linux,
    MacOS,
    Gpu,
}

impl Platform {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "any" => Ok(Self::Any),
            "windows" => Ok(Self::Windows),
            "linux" => Ok(Self::Linux),
            "macos" => Ok(Self::MacOS),
            "gpu" => Ok(Self::Gpu),
            _ => Err(format!("unknown platform {value:?}")),
        }
    }

    fn supports(self) -> bool {
        match self {
            Self::Any => true,
            Self::Windows => cfg!(windows),
            Self::Linux => cfg!(target_os = "linux"),
            Self::MacOS => cfg!(target_os = "macos"),
            Self::Gpu => std::env::var("MORA_ENABLE_GPU_PROBES").as_deref() == Ok("1"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Guard {
    Run,
    Static,
    StaticOnly,
}

impl Guard {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "run" => Ok(Self::Run),
            "static" => Ok(Self::Static),
            "static_only" => Ok(Self::StaticOnly),
            _ => Err(format!("unknown guard {value:?}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProbeSpan {
    line: usize,
    column: usize,
}

#[derive(Debug, Clone)]
struct ProbeEntry {
    id: String,
    path: String,
    classification: String,
    platform: Platform,
    guard: Guard,
    command: String,
    expect: Option<String>,
    exit_code: Option<i32>,
    diagnostic_code: Option<String>,
    span: Option<ProbeSpan>,
    diagnostic_contains: Option<String>,
    removal_condition: Option<String>,
    stdout_contains: Vec<String>,
    stderr_contains: Vec<String>,
    static_contains: Vec<String>,
    timeout_ms: u64,
}

#[derive(Debug)]
struct ProbeManifest {
    probes: Vec<ProbeEntry>,
}

impl ProbeManifest {
    fn load(path: &str) -> ProbeResult<Self> {
        let path = Path::new(path);
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
        };
        let source = std::fs::read_to_string(&resolved)?;
        let root = json::parse(&source)?;
        let object = root
            .as_object()
            .ok_or("probe manifest root must be an object")?;
        if object.get("schema_version").and_then(json_i64) != Some(1) {
            return Err("unsupported probe manifest schema".into());
        }
        let values = object
            .get("probes")
            .and_then(JsonValue::as_array)
            .ok_or("probe manifest must contain a probes array")?;
        let mut probes = Vec::with_capacity(values.len());
        for (index, value) in values.iter().enumerate() {
            let entry = ProbeEntry::parse(value)
                .map_err(|error| format!("probe entry {index}: {error}"))?;
            probes.push(entry);
        }
        let manifest = Self { probes };
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> ProbeResult<()> {
        let mut ids = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for entry in &self.probes {
            if !ids.insert(&entry.id) {
                return Err(format!("duplicate probe id {:?}", entry.id).into());
            }
            if !paths.insert(&entry.path) {
                return Err(format!("duplicate probe path {:?}", entry.path).into());
            }
            entry.validate()?;
        }
        Ok(())
    }
}

impl ProbeEntry {
    fn parse(value: &JsonValue) -> Result<Self, String> {
        let object = value.as_object().ok_or("entry must be an object")?;
        require_keys(
            object,
            &[
                "id",
                "path",
                "classification",
                "platform",
                "command",
                "expect",
                "exit_code",
                "diagnostic_code",
                "span",
            ],
        )?;
        let command = required_string(object, "command")?;
        if !matches!(command.as_str(), "run" | "check" | "fmt" | "fmt_run") {
            return Err(format!("unknown command {command:?}"));
        }
        let timeout_ms = match object.get("timeout_ms") {
            None => 5_000,
            Some(JsonValue::Null) => 5_000,
            Some(JsonValue::Number(value)) => {
                let raw =
                    json_i64(&JsonValue::Number(*value)).ok_or("timeout_ms must be an integer")?;
                if raw <= 0 {
                    return Err("timeout_ms must be positive".into());
                }
                raw as u64
            }
            Some(_) => return Err("timeout_ms must be an integer".into()),
        };
        let path = normalize_probe_path(&required_string(object, "path")?)?;
        Ok(Self {
            id: required_string(object, "id")?,
            path,
            classification: required_string(object, "classification")?,
            platform: Platform::parse(&required_string(object, "platform")?)?,
            guard: Guard::parse(match object.get("guard") {
                None => "run",
                Some(JsonValue::String_(value)) => value,
                Some(_) => return Err("field \"guard\" must be a string".into()),
            })?,
            command,
            expect: Some(required_string(object, "expect")?),
            exit_code: optional_i32(object, "exit_code")?,
            diagnostic_code: optional_string(object, "diagnostic_code")?,
            span: optional_span(object, "span")?,
            diagnostic_contains: optional_string(object, "diagnostic_contains")?,
            removal_condition: optional_string(object, "removal_condition")?,
            stdout_contains: string_array(object, "stdout_contains")?,
            stderr_contains: string_array(object, "stderr_contains")?,
            static_contains: string_array(object, "static_contains")?,
            timeout_ms,
        })
    }

    fn validate(&self) -> ProbeResult<()> {
        if !CLASSIFICATIONS.contains(&self.classification.as_str()) {
            return Err(format!(
                "{}: invalid classification {:?}",
                self.id, self.classification
            )
            .into());
        }
        if ADR_SUPERSEDED_PROBES.contains(&self.id.as_str()) {
            if !matches!(
                self.classification.as_str(),
                "Characterization" | "Known-defect"
            ) {
                return Err(format!(
                    "{}: ADR-superseded behavior must be Characterization or Known-defect",
                    self.id
                )
                .into());
            }
            if self
                .removal_condition
                .as_deref()
                .is_none_or(|condition| condition.trim().is_empty())
            {
                return Err(format!(
                    "{}: ADR-superseded probe must define removal_condition",
                    self.id
                )
                .into());
            }
        }
        let expected = self
            .expect
            .as_deref()
            .ok_or_else(|| format!("{}: missing expectation", self.id))?;
        if !EXPECTATIONS.contains(&expected) {
            return Err(format!("{}: invalid expectation {expected:?}", self.id).into());
        }
        match expected {
            "success" => {
                if self.exit_code != Some(0)
                    || self.diagnostic_code.is_some()
                    || self.span.is_some()
                {
                    return Err(format!(
                        "{}: success expects exit 0 and no diagnostic/span",
                        self.id
                    )
                    .into());
                }
            }
            "runtime_error" => {
                if self.exit_code != Some(1)
                    || self.diagnostic_code.as_deref() != Some("runtime")
                    || self.span.is_some()
                {
                    return Err(format!(
                        "{}: runtime_error expects exit 1 and runtime diagnostic",
                        self.id
                    )
                    .into());
                }
            }
            "compile_error" => {
                if self.exit_code != Some(2)
                    || !matches!(self.diagnostic_code.as_deref(), Some("parse" | "typeck"))
                    || self.span.is_none()
                {
                    return Err(format!(
                        "{}: compile_error expects exit 2, diagnostic code, and span",
                        self.id
                    )
                    .into());
                }
            }
            "deadlock" => {
                if self.exit_code.is_some()
                    || self.diagnostic_code.is_some()
                    || self.span.is_some()
                    || !matches!(self.guard, Guard::Static | Guard::StaticOnly)
                {
                    return Err(format!(
                        "{}: deadlock probes must be static and have no exit/diagnostic/span",
                        self.id
                    )
                    .into());
                }
            }
            _ => unreachable!("expectation validated above"),
        }
        match self.guard {
            Guard::Static | Guard::StaticOnly if self.static_contains.is_empty() => {
                return Err(format!("{}: static guard requires static_contains", self.id).into());
            }
            Guard::Run if !self.static_contains.is_empty() => {
                return Err(
                    format!("{}: run guard cannot declare static_contains", self.id).into(),
                );
            }
            _ => {}
        }
        Ok(())
    }
}

fn json_i64(value: &JsonValue) -> Option<i64> {
    let JsonValue::Number(number) = value else {
        return None;
    };
    if !number.is_finite()
        || number.fract() != 0.0
        || *number < i64::MIN as f64
        || *number >= 9_223_372_036_854_775_808.0
    {
        return None;
    }
    Some(*number as i64)
}

fn require_keys(object: &BTreeMap<String, JsonValue>, keys: &[&str]) -> Result<(), String> {
    for key in keys {
        if !object.contains_key(*key) {
            return Err(format!("missing field {key:?}"));
        }
    }
    Ok(())
}

fn required_string(object: &BTreeMap<String, JsonValue>, key: &str) -> Result<String, String> {
    let value = object
        .get(key)
        .ok_or_else(|| format!("missing field {key:?}"))?;
    let text = value
        .as_str()
        .ok_or_else(|| format!("field {key:?} must be a string"))?;
    if text.is_empty() {
        return Err(format!("field {key:?} must not be empty"));
    }
    Ok(text.to_string())
}

fn optional_string(
    object: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<String>, String> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String_(text)) if !text.is_empty() => Ok(Some(text.clone())),
        Some(JsonValue::String_(_)) => Err(format!("field {key:?} must not be empty")),
        Some(_) => Err(format!("field {key:?} must be a string or null")),
    }
}

fn optional_i32(object: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<i32>, String> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(value)) => json_i64(&JsonValue::Number(*value))
            .and_then(|value| i32::try_from(value).ok())
            .map(Some)
            .ok_or_else(|| format!("field {key:?} must be an i32 or null")),
        Some(_) => Err(format!("field {key:?} must be an integer or null")),
    }
}

fn optional_span(
    object: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<ProbeSpan>, String> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Object(span)) => {
            let line = span
                .get("line")
                .and_then(json_i64)
                .ok_or("span.line must be an integer")?;
            let column = span
                .get("column")
                .and_then(json_i64)
                .ok_or("span.column must be an integer")?;
            if line <= 0 || column <= 0 {
                return Err("span line and column must be positive".into());
            }
            Ok(Some(ProbeSpan {
                line: line as usize,
                column: column as usize,
            }))
        }
        Some(_) => Err(format!("field {key:?} must be an object or null")),
    }
}

fn string_array(object: &BTreeMap<String, JsonValue>, key: &str) -> Result<Vec<String>, String> {
    match object.get(key) {
        None => Ok(Vec::new()),
        Some(JsonValue::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| format!("{key:?} entries must be non-empty strings"))
            })
            .collect(),
        Some(_) => Err(format!("field {key:?} must be an array")),
    }
}

#[derive(Debug)]
struct CommandOutput {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
}

#[cfg(windows)]
mod windows_job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};

    use super::ProbeResult;

    type Handle = *mut c_void;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
    const THREAD_SUSPEND_RESUME: u32 = 0x0002;

    #[repr(C)]
    struct BasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    struct ExtendedLimitInformation {
        basic_limit_information: BasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[repr(C)]
    struct ThreadEntry32 {
        size: u32,
        usage: u32,
        thread_id: u32,
        owner_process_id: u32,
        base_priority: i32,
        delta_priority: i32,
        flags: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(
            job: Handle,
            info_class: i32,
            info: *mut c_void,
            info_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn TerminateJobObject(job: Handle, exit_code: u32) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
        fn Thread32First(snapshot: Handle, entry: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snapshot: Handle, entry: *mut ThreadEntry32) -> i32;
        fn OpenThread(desired_access: u32, inherit_handle: i32, thread_id: u32) -> Handle;
        fn ResumeThread(thread: Handle) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
        fn GetLastError() -> u32;
    }

    pub(super) struct JobObject(Handle);

    impl JobObject {
        pub(super) fn new() -> ProbeResult<Self> {
            // SAFETY: null attributes and name request an unnamed job object.
            let handle = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
            if handle.is_null() {
                // SAFETY: GetLastError only reads the current thread's error state.
                let code = unsafe { GetLastError() };
                return Err(format!("CreateJobObjectW failed with Win32 error {code}").into());
            }
            let job = Self(handle);
            // SAFETY: ExtendedLimitInformation is a plain Win32 POD structure.
            let mut info: ExtendedLimitInformation = unsafe { std::mem::zeroed() };
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: info is initialized, remains live for the call, and has the Win32 ABI layout.
            let assigned = unsafe {
                SetInformationJobObject(
                    job.0,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                    (&raw mut info).cast(),
                    std::mem::size_of::<ExtendedLimitInformation>() as u32,
                )
            };
            if assigned == 0 {
                // SAFETY: GetLastError only reads the current thread's error state.
                let code = unsafe { GetLastError() };
                return Err(
                    format!("SetInformationJobObject failed with Win32 error {code}").into(),
                );
            }
            Ok(job)
        }

        pub(super) fn spawn_suspended(&self, mut command: Command) -> ProbeResult<Child> {
            command.creation_flags(CREATE_SUSPENDED);
            Ok(command.spawn()?)
        }

        pub(super) fn assign(&self, child: &Child) -> ProbeResult<()> {
            // SAFETY: Child owns a live process handle for the duration of the call.
            let assigned = unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) };
            if assigned == 0 {
                // SAFETY: GetLastError only reads the current thread's error state.
                let code = unsafe { GetLastError() };
                return Err(
                    format!("AssignProcessToJobObject failed with Win32 error {code}").into(),
                );
            }
            Ok(())
        }

        pub(super) fn resume(&self, child: &Child) -> ProbeResult<()> {
            let thread = Self::open_primary_thread(child.id())?;
            // SAFETY: thread is a live thread handle owned by this call.
            let previous_suspend_count = unsafe { ResumeThread(thread) };
            let result = if previous_suspend_count == u32::MAX {
                // SAFETY: GetLastError only reads the current thread's error state.
                let code = unsafe { GetLastError() };
                Err(format!("ResumeThread failed with Win32 error {code}").into())
            } else if previous_suspend_count != 1 {
                Err(format!(
                    "suspended probe thread had unexpected suspend count {previous_suspend_count}"
                )
                .into())
            } else {
                Ok(())
            };
            // SAFETY: thread is a live handle and is closed exactly once.
            let _ = unsafe { CloseHandle(thread) };
            result
        }

        fn open_primary_thread(process_id: u32) -> ProbeResult<Handle> {
            // SAFETY: A thread snapshot is requested without caller-owned memory.
            let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
            if snapshot.is_null() || snapshot as isize == -1 {
                // SAFETY: GetLastError only reads the current thread's error state.
                let code = unsafe { GetLastError() };
                return Err(
                    format!("CreateToolhelp32Snapshot failed with Win32 error {code}").into(),
                );
            }
            // SAFETY: ThreadEntry32 is a plain Win32 POD structure.
            let mut entry: ThreadEntry32 = unsafe { std::mem::zeroed() };
            entry.size = std::mem::size_of::<ThreadEntry32>() as u32;
            // SAFETY: snapshot is live and entry is initialized for the full call.
            let mut found = unsafe { Thread32First(snapshot, &raw mut entry) };
            while found != 0 {
                if entry.owner_process_id == process_id {
                    // SAFETY: OpenThread only returns a handle; no caller-owned memory is accessed.
                    let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.thread_id) };
                    let error = if thread.is_null() {
                        // SAFETY: GetLastError only reads the current thread's error state.
                        Some(unsafe { GetLastError() })
                    } else {
                        None
                    };
                    // SAFETY: snapshot is a live handle and is closed exactly once.
                    let _ = unsafe { CloseHandle(snapshot) };
                    if let Some(code) = error {
                        return Err(format!("OpenThread failed with Win32 error {code}").into());
                    }
                    return Ok(thread);
                }
                // SAFETY: snapshot is live and entry retains its required size.
                found = unsafe { Thread32Next(snapshot, &raw mut entry) };
            }
            // SAFETY: snapshot is a live handle and is closed exactly once.
            let _ = unsafe { CloseHandle(snapshot) };
            Err(format!("could not find suspended primary thread for process {process_id}").into())
        }

        pub(super) fn terminate(&self) {
            // SAFETY: self.0 is a live job handle owned by this value.
            let _ = unsafe { TerminateJobObject(self.0, 1) };
        }
    }

    impl Drop for JobObject {
        fn drop(&mut self) {
            self.terminate();
            // SAFETY: self.0 is a live job handle and is closed exactly once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(windows)]
use windows_job::JobObject as WindowsJob;

struct RunningChild {
    child: Child,
    #[cfg(windows)]
    job: WindowsJob,
}

impl RunningChild {
    #[cfg(windows)]
    fn spawn(command: Command) -> ProbeResult<Self> {
        let mut child = Self::spawn_suspended(command)?;
        child.resume()?;
        Ok(child)
    }

    #[cfg(not(windows))]
    fn spawn(mut command: Command) -> ProbeResult<Self> {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let child = command.spawn()?;
        Ok(Self { child })
    }

    #[cfg(windows)]
    fn spawn_suspended(mut command: Command) -> ProbeResult<Self> {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let job = WindowsJob::new()?;
        let mut child = job.spawn_suspended(command)?;
        if let Err(error) = job.assign(&child) {
            // The child has never run, so it cannot have created descendants.
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(Self { child, job })
    }

    #[cfg(windows)]
    fn resume(&mut self) -> ProbeResult<()> {
        self.job.resume(&self.child)
    }

    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }
}

impl Drop for RunningChild {
    fn drop(&mut self) {
        #[cfg(unix)]
        terminate_process_tree(&mut self.child);
        #[cfg(windows)]
        terminate_process_tree(&mut self.child, &self.job);
    }
}

#[cfg(unix)]
unsafe extern "C" {
    fn killpg(process_group: std::ffi::c_int, signal: std::ffi::c_int) -> std::ffi::c_int;
}

#[cfg(unix)]
fn terminate_process_tree(child: &mut Child) {
    let process_group = child.id() as i32;
    if process_group > 0 {
        // SAFETY: the child was placed in this process group and SIGKILL is 9 on supported Unix targets.
        unsafe {
            killpg(process_group, 9);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(windows)]
fn terminate_process_tree(child: &mut Child, job: &WindowsJob) {
    job.terminate();
    let _ = child.kill();
    let _ = child.wait();
}

fn repo_path(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn normalize_probe_path(path: &str) -> Result<String, String> {
    let replaced = path.replace('\\', "/");
    let mut parts = Vec::new();
    for part in replaced.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(format!(
                    "probe path must not escape the repository: {path:?}"
                ));
            }
            _ => parts.push(part),
        }
    }
    let normalized = parts.join("/");
    if !normalized.starts_with(PROBE_PREFIX) {
        return Err(format!(
            "probe path must start with {PROBE_PREFIX:?}: {path:?}"
        ));
    }
    if !normalized.ends_with(".mora") {
        return Err(format!("probe path must name a .mora fixture: {path:?}"));
    }
    Ok(normalized)
}

fn read_stream<R: Read + Send + 'static>(mut stream: R) -> Receiver<std::io::Result<String>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        let result = stream.read_to_string(&mut text).map(|_| text);
        let _ = sender.send(result);
    });
    receiver
}

fn poll_stream(
    receiver: &Receiver<std::io::Result<String>>,
    output: &mut Option<String>,
    id: &str,
    name: &str,
) -> ProbeResult<()> {
    if output.is_some() {
        return Ok(());
    }
    match receiver.try_recv() {
        Ok(Ok(text)) => *output = Some(text),
        Ok(Err(error)) => return Err(format!("{id}: {name} reader failed: {error}").into()),
        Err(TryRecvError::Disconnected) => {
            return Err(format!("{id}: {name} reader disconnected").into());
        }
        Err(TryRecvError::Empty) => {}
    }
    Ok(())
}

fn execute(entry: &ProbeEntry) -> ProbeResult<CommandOutput> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mora"));
    command.current_dir(env!("CARGO_MANIFEST_DIR"));
    match entry.command.as_str() {
        "run" => {
            command.arg("run").arg(&entry.path);
        }
        "check" => {
            command.arg("--check").arg(&entry.path);
        }
        "fmt" => {
            command.args(["fmt", "--stdout"]).arg(&entry.path);
        }
        "fmt_run" => return execute_format_then_run(entry),
        _ => unreachable!("command validated during manifest load"),
    }
    execute_command(command, &entry.id, entry.timeout_ms)
}

/// Formats the probe with `mora fmt --stdout`, then executes both the original
/// and the formatted program and requires identical stdout and exit status.
///
/// The returned output is the formatted program's run, so the manifest's
/// `exit_code` / `stdout_contains` assertions still describe real observable
/// behavior rather than a shape-only formatting result.
fn execute_format_then_run(entry: &ProbeEntry) -> ProbeResult<CommandOutput> {
    let mut format_command = Command::new(env!("CARGO_BIN_EXE_mora"));
    format_command.current_dir(env!("CARGO_MANIFEST_DIR"));
    format_command.args(["fmt", "--stdout"]).arg(&entry.path);
    let formatted = execute_command(format_command, &entry.id, entry.timeout_ms)?;
    if formatted.exit_code != Some(0) {
        return Err(format!(
            "{}: fmt --stdout must succeed before the parity run\nstdout:\n{}\nstderr:\n{}",
            entry.id, formatted.stdout, formatted.stderr
        )
        .into());
    }

    let directory = TempDir::new("defect_probe_fmt_run_");
    let formatted_path = directory.file("formatted.mora");
    std::fs::write(&formatted_path, &formatted.stdout)
        .map_err(|error| format!("{}: write formatted fixture: {error}", entry.id))?;

    let original = run_source(Path::new(&entry.path), &entry.id, entry.timeout_ms)?;
    let reformatted = run_source(&formatted_path, &entry.id, entry.timeout_ms)?;
    assert_format_run_parity(&entry.id, &original, &reformatted)?;
    Ok(reformatted)
}

fn run_source(path: &Path, id: &str, timeout_ms: u64) -> ProbeResult<CommandOutput> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mora"));
    command.current_dir(env!("CARGO_MANIFEST_DIR"));
    command.arg("run").arg(path);
    execute_command(command, id, timeout_ms)
}

fn assert_format_run_parity(
    id: &str,
    original: &CommandOutput,
    formatted: &CommandOutput,
) -> ProbeResult<()> {
    if original.exit_code != formatted.exit_code {
        return Err(format!(
            "{id}: formatting changed the exit status\noriginal: {:?}\nformatted: {:?}\n\
             original stdout:\n{}\nformatted stdout:\n{}",
            original.exit_code, formatted.exit_code, original.stdout, formatted.stdout
        )
        .into());
    }
    if original.stdout != formatted.stdout {
        return Err(format!(
            "{id}: formatting changed stdout\noriginal:\n{}\nformatted:\n{}",
            original.stdout, formatted.stdout
        )
        .into());
    }
    Ok(())
}

fn execute_command(command: Command, id: &str, timeout_ms: u64) -> ProbeResult<CommandOutput> {
    let started = Instant::now();
    let mut process = RunningChild::spawn(command)?;
    let stdout_receiver = read_stream(process.child.stdout.take().ok_or("missing stdout pipe")?);
    let stderr_receiver = read_stream(process.child.stderr.take().ok_or("missing stderr pipe")?);
    let mut status = None;
    let mut stdout = None;
    let mut stderr = None;
    loop {
        if status.is_none() {
            status = process.try_wait()?;
        }
        poll_stream(&stdout_receiver, &mut stdout, id, "stdout")?;
        poll_stream(&stderr_receiver, &mut stderr, id, "stderr")?;
        if let (Some(status), Some(stdout), Some(stderr)) =
            (status, stdout.as_mut(), stderr.as_mut())
        {
            return Ok(CommandOutput {
                exit_code: status.code(),
                stdout: std::mem::take(stdout).replace("\r\n", "\n"),
                stderr: std::mem::take(stderr).replace("\r\n", "\n"),
            });
        }
        if started.elapsed() >= Duration::from_millis(timeout_ms) {
            return Err(format!("{id}: timed out after {timeout_ms} ms").into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiagnosticRecord {
    code: &'static str,
    span: Option<ProbeSpan>,
    message: String,
}

fn parse_diagnostic_records(output: &str) -> Vec<DiagnosticRecord> {
    let mut records = Vec::new();
    let mut in_parse_error = false;
    let mut parse_message = String::new();
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            push_parse_records(&mut records, &parse_message);
            parse_message.clear();
            in_parse_error = false;
            continue;
        }
        if line.starts_with("Runtime error") {
            push_parse_records(&mut records, &parse_message);
            parse_message.clear();
            in_parse_error = false;
            records.push(DiagnosticRecord {
                code: "runtime",
                span: None,
                message: line.to_string(),
            });
            continue;
        }
        if line.starts_with("Type error at line ") {
            push_parse_records(&mut records, &parse_message);
            parse_message.clear();
            in_parse_error = false;
            let message = line.split_once(": ").map_or(line, |(_, message)| message);
            records.push(DiagnosticRecord {
                code: "typeck",
                span: collect_spans(line).into_iter().next(),
                message: message.to_string(),
            });
            continue;
        }
        if line.ends_with(": parse error") {
            push_parse_records(&mut records, &parse_message);
            parse_message.clear();
            in_parse_error = true;
            continue;
        }
        if in_parse_error {
            if !parse_message.is_empty() {
                parse_message.push('\n');
            }
            parse_message.push_str(line);
        }
    }
    push_parse_records(&mut records, &parse_message);
    records
}

fn push_parse_records(records: &mut Vec<DiagnosticRecord>, message: &str) {
    for message in message.split("; ") {
        let message = message.trim();
        if message.is_empty() {
            continue;
        }
        records.push(DiagnosticRecord {
            code: "parse",
            span: collect_spans(message).into_iter().next(),
            message: message.to_string(),
        });
    }
}

fn collect_spans(output: &str) -> Vec<ProbeSpan> {
    let bytes = output.as_bytes();
    let mut spans = Vec::new();
    let mut index = 0usize;
    while index + 5 <= bytes.len() {
        if &bytes[index..index + 5] != b"line " {
            index += 1;
            continue;
        }
        let mut cursor = index + 5;
        let line = parse_digits(bytes, &mut cursor);
        let Some(line) = line else {
            index += 1;
            continue;
        };
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let column = if cursor < bytes.len() && bytes[cursor] == b':' {
            cursor += 1;
            parse_digits(bytes, &mut cursor)
        } else if cursor + 8 <= bytes.len() && &bytes[cursor..cursor + 8] == b", column" {
            cursor += 8;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            parse_digits(bytes, &mut cursor)
        } else {
            None
        };
        if let Some(column) = column {
            spans.push(ProbeSpan { line, column });
        }
        index = cursor.max(index + 1);
    }
    spans
}

fn parse_digits(bytes: &[u8], cursor: &mut usize) -> Option<usize> {
    let start = *cursor;
    let mut value = 0usize;
    while *cursor < bytes.len() && bytes[*cursor].is_ascii_digit() {
        value = value
            .checked_mul(10)?
            .checked_add((bytes[*cursor] - b'0') as usize)?;
        *cursor += 1;
    }
    (*cursor > start).then_some(value)
}

fn diagnostic_record_matches(entry: &ProbeEntry, record: &DiagnosticRecord) -> bool {
    entry
        .diagnostic_code
        .as_deref()
        .is_none_or(|code| record.code == code)
        && entry
            .span
            .as_ref()
            .is_none_or(|span| record.span.as_ref() == Some(span))
        && entry
            .diagnostic_contains
            .as_ref()
            .is_none_or(|message| record.message.contains(message))
}

fn assert_output_matches(entry: &ProbeEntry, output: &CommandOutput) {
    assert_eq!(
        output.exit_code, entry.exit_code,
        "{}: exit code mismatch\nstdout:\n{}\nstderr:\n{}",
        entry.id, output.stdout, output.stderr
    );
    let records = parse_diagnostic_records(&output.stderr);
    if let Some(expected) = &entry.diagnostic_code {
        assert!(
            records.iter().any(|record| record.code == expected),
            "{}: missing diagnostic category {expected:?}\nstderr:\n{}",
            entry.id,
            output.stderr
        );
    } else {
        assert!(
            records.is_empty(),
            "{}: unexpected diagnostic record\nstderr:\n{}",
            entry.id,
            output.stderr
        );
    }
    if entry.span.is_some() || entry.diagnostic_contains.is_some() {
        assert!(
            records
                .iter()
                .any(|record| diagnostic_record_matches(entry, record)),
            "{}: no single stderr diagnostic record matches category, span, and message\nstderr:\n{}",
            entry.id,
            output.stderr
        );
    }
    for expected in &entry.stdout_contains {
        assert!(
            output.stdout.contains(expected),
            "{}: missing stdout {expected:?}\n{}",
            entry.id,
            output.stdout
        );
    }
    for expected in &entry.stderr_contains {
        assert!(
            output.stderr.contains(expected),
            "{}: missing stderr {expected:?}\n{}",
            entry.id,
            output.stderr
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeOutcome {
    Executed,
    StaticGuard,
    PlatformSkipped,
}

fn evaluate(entry: &ProbeEntry) -> ProbeResult<ProbeOutcome> {
    if !entry.platform.supports() {
        return Ok(ProbeOutcome::PlatformSkipped);
    }
    if matches!(entry.guard, Guard::Static | Guard::StaticOnly) {
        let source = std::fs::read_to_string(repo_path(&entry.path))?;
        for expected in &entry.static_contains {
            assert!(
                source.contains(expected),
                "{}: static probe is missing {expected:?}",
                entry.id
            );
        }
        let run_slow = std::env::var("MORA_RUN_SLOW_PROBES").as_deref() == Ok("1");
        if entry.guard == Guard::StaticOnly
            || entry.expect.as_deref() == Some("deadlock")
            || !run_slow
        {
            return Ok(ProbeOutcome::StaticGuard);
        }
    }
    let output = execute(entry)?;
    assert_output_matches(entry, &output);
    Ok(ProbeOutcome::Executed)
}

#[derive(Debug, Default)]
struct GateCounts {
    checked: usize,
    matched: usize,
    executed: usize,
    static_guarded: usize,
    platform_skipped: usize,
}

fn run_subset(label: &str, predicate: impl Fn(&ProbeEntry) -> bool) -> GateCounts {
    let manifest = ProbeManifest::load(MANIFEST_PATH).expect("load probe manifest");
    let mut counts = GateCounts::default();
    for entry in manifest.probes.iter().filter(|entry| predicate(entry)) {
        counts.checked += 1;
        let outcome = evaluate(entry).unwrap_or_else(|error| panic!("{}: {error}", entry.id));
        match outcome {
            ProbeOutcome::Executed => {
                counts.executed += 1;
                counts.matched += 1;
            }
            ProbeOutcome::StaticGuard => {
                counts.static_guarded += 1;
                counts.matched += 1;
            }
            ProbeOutcome::PlatformSkipped => counts.platform_skipped += 1,
        }
    }
    assert_eq!(counts.matched + counts.platform_skipped, counts.checked);
    eprintln!(
        "{label}: {}/{} matched ({} executed, {} static, {} platform-skipped)",
        counts.matched,
        counts.checked,
        counts.executed,
        counts.static_guarded,
        counts.platform_skipped
    );
    counts
}

#[test]
fn probe_manifest_has_exactly_seventy_classified_entries() {
    let manifest = ProbeManifest::load(MANIFEST_PATH).unwrap();
    assert_eq!(manifest.probes.len(), 70);
    assert!(manifest.probes.iter().all(|p| !p.classification.is_empty()));
    assert!(manifest.probes.iter().all(|p| p.expect.is_some()));
}

#[test]
fn manifest_covers_exactly_the_fixture_files() {
    let manifest = ProbeManifest::load(MANIFEST_PATH).expect("load probe manifest");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let actual: BTreeSet<String> = std::fs::read_dir(repo_path("tests/fixtures/defect_probes"))
        .expect("read defect probe directory")
        .map(|entry| entry.expect("defect probe directory entry").path())
        .filter(|path| path.extension().and_then(|extension| extension.to_str()) == Some("mora"))
        .map(|path| {
            path.strip_prefix(root)
                .unwrap_or_else(|_| panic!("probe path outside repository: {}", path.display()))
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    let declared: BTreeSet<String> = manifest
        .probes
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    assert_eq!(declared, actual);
    assert_eq!(manifest.probes.len(), actual.len());
}

#[test]
fn manifest_rejects_missing_required_fields() {
    let directory = TempDir::new("defect_probe_manifest_");
    let path = directory.path().join("manifest.json");
    std::fs::write(&path, r#"{"schema_version":1,"probes":[{}]}"#).expect("write invalid manifest");
    let error = ProbeManifest::load(path.to_str().expect("manifest path"))
        .expect_err("invalid manifest must be rejected");
    assert!(error.to_string().contains("missing field"), "{error}");
}

#[test]
fn manifest_rejects_fractional_numeric_fields() {
    let directory = TempDir::new("defect_probe_manifest_fraction_");
    let path = directory.path().join("manifest.json");
    std::fs::write(
        &path,
        r#"{"schema_version":1,"probes":[{"id":"fraction","path":"tests/fixtures/defect_probes/p3_fmt.mora","classification":"Contract","platform":"any","command":"run","expect":"success","exit_code":0.5,"diagnostic_code":null,"span":null}]}"#,
    )
    .expect("write invalid manifest");
    let error = ProbeManifest::load(path.to_str().expect("manifest path"))
        .expect_err("fractional exit code must be rejected");
    assert!(error.to_string().contains("i32"), "{error}");
}

#[test]
fn diagnostic_records_keep_category_span_and_message_together() {
    let output = "path: parse error\nUnexpected character '$' at line 2, column 11\n\nType error at line 5:27: Type mismatch: expected int, got string at line 5, column 27\n\nRuntime error (VM): division by zero\n";
    let records = parse_diagnostic_records(output);
    assert!(records.iter().any(|record| {
        record.code == "parse"
            && record.span
                == Some(ProbeSpan {
                    line: 2,
                    column: 11,
                })
            && record.message.contains("Unexpected character '$'")
    }));
    assert!(records.iter().any(|record| {
        record.code == "typeck"
            && record.span
                == Some(ProbeSpan {
                    line: 5,
                    column: 27,
                })
            && record.message.contains("Type mismatch")
    }));
    assert!(records.iter().any(|record| {
        record.code == "runtime"
            && record.span.is_none()
            && record.message.contains("division by zero")
    }));
    assert!(parse_diagnostic_records("No type errors found.").is_empty());
}

#[test]
fn manifest_rejects_non_repository_relative_probe_paths() {
    for invalid in [
        "p3_fmt.mora",
        "tests/fixtures/other/p3_fmt.mora",
        "../tests/fixtures/defect_probes/p3_fmt.mora",
    ] {
        let directory = TempDir::new("defect_probe_manifest_path_");
        let path = directory.path().join("manifest.json");
        let source = format!(
            r#"{{"schema_version":1,"probes":[{{"id":"bad-path","path":"{invalid}","classification":"Contract","platform":"any","command":"run","expect":"success","exit_code":0,"diagnostic_code":null,"span":null}}]}}"#
        );
        std::fs::write(&path, source).expect("write invalid manifest");
        let error = ProbeManifest::load(path.to_str().expect("manifest path"))
            .expect_err("non-repository-relative probe path must be rejected");
        assert!(error.to_string().contains("path"), "{error}");
    }
}

#[test]
fn diagnostic_matching_requires_single_stderr_record() {
    let entry = ProbeEntry {
        id: "diagnostic-record".to_string(),
        path: "tests/fixtures/defect_probes/p3_fmt.mora".to_string(),
        classification: "Contract".to_string(),
        platform: Platform::Any,
        guard: Guard::Run,
        command: "check".to_string(),
        expect: Some("compile_error".to_string()),
        exit_code: Some(2),
        diagnostic_code: Some("parse".to_string()),
        span: Some(ProbeSpan { line: 9, column: 4 }),
        diagnostic_contains: Some("Unexpected character '$'".to_string()),
        removal_condition: None,
        stdout_contains: Vec::new(),
        stderr_contains: Vec::new(),
        static_contains: Vec::new(),
        timeout_ms: 5_000,
    };
    let output = CommandOutput {
        exit_code: Some(2),
        stdout: "Type error at line 9:4: Unexpected character '$' at line 9, column 4\n"
            .to_string(),
        stderr: "path: parse error\nUnexpected character '#' at line 2, column 11\n".to_string(),
    };
    let result = std::panic::catch_unwind(|| assert_output_matches(&entry, &output));
    assert!(
        result.is_err(),
        "diagnostic category, span, and message must come from one stderr record"
    );
}

#[test]
fn adr_superseded_probes_are_not_contracts() {
    let source = std::fs::read_to_string(repo_path(MANIFEST_PATH)).expect("read probe manifest");
    let root = json::parse(&source).expect("parse probe manifest");
    let probes = root
        .get("probes")
        .and_then(JsonValue::as_array)
        .expect("manifest probes array");
    for id in [
        "p1_union",
        "p8_indexassign",
        "p8b_indexassign",
        "p8c_legit_index",
        "p8d_dict_index",
        "p10_assign_drop",
        "p11_assign_drop_dict",
        "v3_15_task_decl",
        "v3_16_fn_decl",
        "v3_17_struct_field_write",
        "v3_31_dict_index_static_type",
    ] {
        let probe = probes
            .iter()
            .find(|probe| probe.get("id").and_then(JsonValue::as_str) == Some(id))
            .unwrap_or_else(|| panic!("missing probe {id}"));
        let classification = probe
            .get("classification")
            .and_then(JsonValue::as_str)
            .unwrap_or_else(|| panic!("{id}: missing classification"));
        assert!(
            matches!(classification, "Characterization" | "Known-defect"),
            "{id}: ADR-superseded behavior must not be Contract, got {classification}"
        );
        let removal = probe
            .get("removal_condition")
            .and_then(JsonValue::as_str)
            .unwrap_or_else(|| panic!("{id}: missing removal condition"));
        assert!(!removal.trim().is_empty(), "{id}: empty removal condition");
    }
}

#[test]
fn v3_08_is_static_only() {
    let source = std::fs::read_to_string(repo_path(MANIFEST_PATH)).expect("read probe manifest");
    let root = json::parse(&source).expect("parse probe manifest");
    let probes = root
        .get("probes")
        .and_then(JsonValue::as_array)
        .expect("manifest probes array");
    let probe = probes
        .iter()
        .find(|probe| probe.get("id").and_then(JsonValue::as_str) == Some("v3_08_deep_recursion"))
        .expect("missing v3_08 probe");
    assert_eq!(
        probe.get("guard").and_then(JsonValue::as_str),
        Some("static_only"),
        "v3_08 must not retain an opt-in execution path without measured timeout evidence"
    );
}

#[test]
fn platform_gate_matches_current_target() {
    assert!(Platform::Any.supports());
    assert_eq!(Platform::Windows.supports(), cfg!(windows));
    assert_eq!(Platform::Linux.supports(), cfg!(target_os = "linux"));
    assert_eq!(Platform::MacOS.supports(), cfg!(target_os = "macos"));
}

#[test]
fn format_then_run_parity_rejects_stdout_and_exit_drift() {
    let original = CommandOutput {
        exit_code: Some(0),
        stdout: "fmt-run-parity\n2\n".to_string(),
        stderr: String::new(),
    };
    let matching = CommandOutput {
        exit_code: Some(0),
        stdout: "fmt-run-parity\n2\n".to_string(),
        stderr: String::new(),
    };
    assert!(
        assert_format_run_parity("v3_45_fmt_output_roundtrip", &original, &matching).is_ok(),
        "identical stdout and exit status must satisfy the parity guard"
    );

    let stdout_drift = CommandOutput {
        exit_code: Some(0),
        stdout: "fmt-run-parity\n3\n".to_string(),
        stderr: String::new(),
    };
    let error = assert_format_run_parity("v3_45_fmt_output_roundtrip", &original, &stdout_drift)
        .expect_err("stdout drift must fail the parity guard");
    assert!(error.to_string().contains("stdout"), "{error}");

    let exit_drift = CommandOutput {
        exit_code: Some(2),
        stdout: "fmt-run-parity\n2\n".to_string(),
        stderr: String::new(),
    };
    let error = assert_format_run_parity("v3_45_fmt_output_roundtrip", &original, &exit_drift)
        .expect_err("exit status drift must fail the parity guard");
    assert!(error.to_string().contains("exit status"), "{error}");
}

#[test]
fn manifest_rejects_unknown_probe_commands() {
    let directory = TempDir::new("defect_probe_manifest_command_");
    let path = directory.path().join("manifest.json");
    std::fs::write(
        &path,
        r#"{"schema_version":1,"probes":[{"id":"bad-command","path":"tests/fixtures/defect_probes/p3_fmt.mora","classification":"Contract","platform":"any","command":"fmt-then-run","expect":"success","exit_code":0,"diagnostic_code":null,"span":null}]}"#,
    )
    .expect("write invalid manifest");
    let error = ProbeManifest::load(path.to_str().expect("manifest path"))
        .expect_err("unknown probe command must be rejected");
    assert!(error.to_string().contains("unknown command"), "{error}");
}

#[test]
#[ignore = "subprocess helper for the descendant-pipe timeout regression"]
fn descendant_pipe_helper() {
    let Ok(mode) = std::env::var("MORA_PROBE_HELPER_MODE") else {
        return;
    };
    match mode.as_str() {
        "parent" => {
            let output = std::env::var("MORA_PROBE_HELPER_OUTPUT")
                .expect("helper output path must be provided");
            let child = Command::new(std::env::current_exe().expect("current test executable"))
                .args([
                    "--exact",
                    "descendant_pipe_helper",
                    "--ignored",
                    "--nocapture",
                ])
                .env("MORA_PROBE_HELPER_MODE", "descendant")
                .env("MORA_PROBE_HELPER_OUTPUT", output)
                .stdin(Stdio::null())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("spawn descendant helper");
            drop(child);
        }
        "windows-parent" => {
            let output = std::env::var("MORA_PROBE_HELPER_OUTPUT")
                .expect("helper output path must be provided");
            let pid_output = std::env::var("MORA_PROBE_HELPER_PID_OUTPUT")
                .expect("helper pid output path must be provided");
            let child = Command::new(std::env::current_exe().expect("current test executable"))
                .args([
                    "--exact",
                    "descendant_pipe_helper",
                    "--ignored",
                    "--nocapture",
                ])
                .env("MORA_PROBE_HELPER_MODE", "windows-descendant")
                .env("MORA_PROBE_HELPER_OUTPUT", output)
                .env("MORA_PROBE_HELPER_PID_OUTPUT", pid_output)
                .stdin(Stdio::null())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("spawn Windows descendant helper");
            drop(child);
        }
        "descendant" | "windows-descendant" => {
            let output = std::env::var("MORA_PROBE_HELPER_OUTPUT")
                .expect("helper output path must be provided");
            if mode == "windows-descendant" {
                let pid_output = std::env::var("MORA_PROBE_HELPER_PID_OUTPUT")
                    .expect("helper pid output path must be provided");
                std::fs::write(pid_output, std::process::id().to_string())
                    .expect("write helper pid output");
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(output)
                .expect("open helper output");
            while Instant::now() < deadline {
                file.write_all(b"x").expect("write helper output");
                thread::sleep(Duration::from_millis(10));
            }
        }
        _ => panic!("unknown helper mode {mode:?}"),
    }
}

#[cfg(windows)]
mod windows_process_wait {
    use std::ffi::c_void;

    type Handle = *mut c_void;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> Handle;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    pub(super) struct ProcessHandle(Handle);

    impl ProcessHandle {
        pub(super) fn open(process_id: u32) -> Self {
            // SAFETY: OpenProcess only returns a handle; no caller-owned memory is accessed.
            let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, process_id) };
            assert!(
                !handle.is_null(),
                "OpenProcess failed for descendant {process_id}: {}",
                std::io::Error::last_os_error()
            );
            Self(handle)
        }

        pub(super) fn assert_running(&self) {
            // SAFETY: self.0 is a live process handle owned by this value.
            let result = unsafe { WaitForSingleObject(self.0, 0) };
            assert_eq!(result, WAIT_TIMEOUT, "descendant must be running");
        }

        pub(super) fn assert_exited(&self) {
            // SAFETY: self.0 is a live process handle owned by this value.
            let result = unsafe { WaitForSingleObject(self.0, 2_000) };
            assert_eq!(result, WAIT_OBJECT_0, "descendant must be terminated");
        }
    }

    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            // SAFETY: self.0 is a live process handle and is closed exactly once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_job_descendant_is_assigned_before_resume_and_terminated() {
    use windows_process_wait::ProcessHandle;

    let directory = TempDir::new("defect_probe_windows_job_");
    let output = directory.path().join("descendant-writes");
    let pid_output = directory.path().join("descendant-pid");
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--exact",
            "descendant_pipe_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("MORA_PROBE_HELPER_MODE", "windows-parent")
        .env("MORA_PROBE_HELPER_OUTPUT", &output)
        .env("MORA_PROBE_HELPER_PID_OUTPUT", &pid_output);
    let mut process = RunningChild::spawn_suspended(command)
        .expect("create suspended probe child in Windows job");

    thread::sleep(Duration::from_millis(150));
    assert!(
        !output.exists(),
        "suspended child must not start its descendant before job assignment"
    );

    process.resume().expect("resume assigned probe child");
    let deadline = Instant::now() + Duration::from_secs(5);
    let process_id = loop {
        if let Ok(pid) = std::fs::read_to_string(&pid_output)
            && let Ok(pid) = pid.trim().parse()
        {
            break pid;
        }
        assert!(
            Instant::now() < deadline,
            "descendant did not start after the assigned child resumed"
        );
        thread::sleep(Duration::from_millis(10));
    };
    let descendant = ProcessHandle::open(process_id);
    descendant.assert_running();

    let deadline = Instant::now() + Duration::from_secs(5);
    let first_length = loop {
        let length = std::fs::metadata(&output)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        if length > 0 {
            break length;
        }
        assert!(
            Instant::now() < deadline,
            "descendant did not write output before cleanup"
        );
        thread::sleep(Duration::from_millis(10));
    };
    thread::sleep(Duration::from_millis(100));
    let second_length = std::fs::metadata(&output)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    assert!(
        second_length > first_length,
        "descendant must still be running immediately before cleanup"
    );

    drop(process);
    descendant.assert_exited();
}

#[test]
fn timeout_covers_descendant_pipe_drain() {
    let directory = TempDir::new("defect_probe_descendant_timeout_");
    let output = directory.path().join("descendant-writes");
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--exact",
            "descendant_pipe_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("MORA_PROBE_HELPER_MODE", "parent")
        .env("MORA_PROBE_HELPER_OUTPUT", &output);
    let (sender, receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let result = execute_command(command, "descendant-pipe-timeout", 1_000)
            .map_err(|error| error.to_string());
        let _ = sender.send(result);
    });
    let started = Instant::now();
    let result = receiver
        .recv_timeout(Duration::from_secs(4))
        .expect("probe execution must not hang while draining descendant pipes");
    let error = result.expect_err("descendant-held pipes must time out");
    assert!(error.contains("timed out after 1000 ms"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(4));

    thread::sleep(Duration::from_millis(50));
    let first = std::fs::metadata(&output)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    thread::sleep(Duration::from_millis(150));
    let second = std::fs::metadata(&output)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    assert_eq!(first, second, "timed-out descendant must be terminated");
}

#[test]
fn contract_and_regression_probes_match_declared_expectations() {
    let counts = run_subset("contract/regression", |entry| {
        matches!(entry.classification.as_str(), "Contract" | "Regression")
    });
    assert!(counts.checked > 0);
}

#[test]
fn characterization_probes_match_declared_expectations() {
    let counts = run_subset("characterization", |entry| {
        entry.classification == "Characterization"
    });
    assert!(counts.checked > 0);
}

#[test]
fn known_defect_probes_match_declared_expectations() {
    let counts = run_subset("known-defect", |entry| {
        entry.classification == "Known-defect"
    });
    assert!(counts.checked > 0);
}
