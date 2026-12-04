//! Layered gates for the frontend rewrite's defect-probe corpus.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use mora::flow::json::{self, JsonValue};
use mora::test_support::TempDir;

const MANIFEST_PATH: &str = "tests/fixtures/defect_probes/manifest.json";
const CLASSIFICATIONS: [&str; 4] = ["Contract", "Regression", "Characterization", "Known-defect"];
const EXPECTATIONS: [&str; 4] = ["success", "runtime_error", "compile_error", "deadlock"];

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
}

impl Guard {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "run" => Ok(Self::Run),
            "static" => Ok(Self::Static),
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
        if !matches!(command.as_str(), "run" | "check" | "fmt") {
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
        Ok(Self {
            id: required_string(object, "id")?,
            path: required_string(object, "path")?,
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
                    || self.guard != Guard::Static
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
            Guard::Static if self.static_contains.is_empty() => {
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

fn repo_path(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn read_stream<R: Read + Send + 'static>(
    mut stream: R,
) -> thread::JoinHandle<std::io::Result<String>> {
    thread::spawn(move || {
        let mut text = String::new();
        stream.read_to_string(&mut text)?;
        Ok(text)
    })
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
        _ => unreachable!("command validated during manifest load"),
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = read_stream(child.stdout.take().ok_or("missing stdout pipe")?);
    let stderr = read_stream(child.stderr.take().ok_or("missing stderr pipe")?);
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed().as_millis() as u64 >= entry.timeout_ms {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{}: timed out after {} ms", entry.id, entry.timeout_ms).into());
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout
        .join()
        .map_err(|_| format!("{}: stdout reader panicked", entry.id))??;
    let stderr = stderr
        .join()
        .map_err(|_| format!("{}: stderr reader panicked", entry.id))??;
    Ok(CommandOutput {
        exit_code: status.code(),
        stdout: stdout.replace("\r\n", "\n"),
        stderr: stderr.replace("\r\n", "\n"),
    })
}

fn diagnostic_code(output: &str) -> Option<&'static str> {
    if output.contains("Runtime error") {
        Some("runtime")
    } else if output.contains("parse error")
        || output.contains("Unexpected character")
        || output.contains("statement too long")
    {
        Some("parse")
    } else if output.contains("Type error") {
        Some("typeck")
    } else {
        None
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

fn assert_output_matches(entry: &ProbeEntry, output: &CommandOutput) {
    assert_eq!(
        output.exit_code, entry.exit_code,
        "{}: exit code mismatch\nstdout:\n{}\nstderr:\n{}",
        entry.id, output.stdout, output.stderr
    );
    let combined = format!("{}\n{}", output.stdout, output.stderr);
    assert_eq!(
        diagnostic_code(&combined),
        entry.diagnostic_code.as_deref(),
        "{}: diagnostic code mismatch\n{combined}",
        entry.id
    );
    if let Some(expected) = &entry.span {
        assert!(
            collect_spans(&combined).contains(expected),
            "{}: missing span {:?}\n{combined}",
            entry.id,
            expected
        );
    }
    if let Some(expected) = &entry.diagnostic_contains {
        assert!(
            combined.contains(expected),
            "{}: missing diagnostic {expected:?}\n{combined}",
            entry.id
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
    if entry.guard == Guard::Static {
        let source = std::fs::read_to_string(repo_path(&entry.path))?;
        for expected in &entry.static_contains {
            assert!(
                source.contains(expected),
                "{}: static probe is missing {expected:?}",
                entry.id
            );
        }
        let run_slow = std::env::var("MORA_RUN_SLOW_PROBES").as_deref() == Ok("1");
        if entry.expect.as_deref() == Some("deadlock") || !run_slow {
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
    let actual: BTreeSet<String> = std::fs::read_dir(repo_path("tests/fixtures/defect_probes"))
        .expect("read defect probe directory")
        .map(|entry| entry.expect("defect probe directory entry").path())
        .filter(|path| path.extension().and_then(|extension| extension.to_str()) == Some("mora"))
        .map(|path| {
            path.file_name()
                .expect("probe file name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let declared: BTreeSet<String> = manifest
        .probes
        .iter()
        .map(|entry| {
            Path::new(&entry.path)
                .file_name()
                .expect("manifest probe file name")
                .to_string_lossy()
                .into_owned()
        })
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
fn diagnostic_codes_and_spans_are_extracted() {
    assert_eq!(diagnostic_code("path: parse error"), Some("parse"));
    assert_eq!(diagnostic_code("Type error at line 5:27"), Some("typeck"));
    assert_eq!(
        diagnostic_code("Runtime error (VM): division by zero"),
        Some("runtime")
    );
    assert_eq!(diagnostic_code("No type errors found."), None);
    let output = "Unexpected character '$' at line 2, column 11\nType error at line 5:27";
    let spans = collect_spans(output);
    assert!(spans.contains(&ProbeSpan {
        line: 2,
        column: 11
    }));
    assert!(spans.contains(&ProbeSpan {
        line: 5,
        column: 27
    }));
}

#[test]
fn platform_gate_matches_current_target() {
    assert!(Platform::Any.supports());
    assert_eq!(Platform::Windows.supports(), cfg!(windows));
    assert_eq!(Platform::Linux.supports(), cfg!(target_os = "linux"));
    assert_eq!(Platform::MacOS.supports(), cfg!(target_os = "macos"));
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
