//! v0.112.0: `file.*` builtin & `CheckedPath` async-reactor I/O engine.
//! Paths are validated via `FsContext`; blocking ops return cooperative `AwaitFuture` futures on `run_blocking_io`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::error::{MoraError, MoraResult};
use crate::runtime::CoreRuntime;
use crate::runtime::fs::CheckedPath;
use crate::runtime::value::{Value, bytes::Bytes};

pub type FileFuture = Pin<Box<dyn Future<Output = MoraResult<Value>> + Send>>;

pub enum FileMethodResult {
    Ready(Value),
    Await(FileFuture),
}

fn ready(value: Value) -> MoraResult<FileMethodResult> {
    Ok(FileMethodResult::Ready(value))
}

fn fs_io<T, F, M>(core: &CoreRuntime, op: F, map: M) -> MoraResult<FileMethodResult>
where
    T: Send + 'static,
    F: FnOnce() -> MoraResult<T> + Send + 'static,
    M: FnOnce(T) -> Value + Send + 'static,
{
    let reactor = Arc::clone(core.reactor());
    let ctx = core.session.task_context.clone();
    Ok(FileMethodResult::Await(Box::pin(async move {
        let value = reactor.run_blocking_io(ctx.as_ref(), op).await?;
        Ok(map(value))
    })))
}

macro_rules! fs_map {
    ($name:ident, $ty:ty, $map:expr) => {
        fn $name<F>(core: &CoreRuntime, op: F) -> MoraResult<FileMethodResult>
        where
            F: FnOnce() -> MoraResult<$ty> + Send + 'static,
        {
            fs_io(core, op, $map)
        }
    };
}
fs_map!(fs_unit, (), |_| Value::Nil);
fs_map!(fs_string, String, Value::String);
fs_map!(fs_bytes, Vec<u8>, |b| Value::Bytes(Bytes::from_vec(b)));
fs_map!(fs_list, Vec<String>, |n| Value::List(
    n.into_iter().map(Value::String).collect()
));

fn fs_bool<F>(core: &CoreRuntime, op: F) -> MoraResult<FileMethodResult>
where
    F: FnOnce() -> bool + Send + 'static,
{
    fs_io(core, move || Ok(op()), Value::Bool)
}

fn expect_str_arg(args: &[Value], idx: usize, op: &str, name: &str) -> MoraResult<String> {
    match args.get(idx) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(MoraError::Runtime(format!("{op}: {name} must be a string"))),
        None => Err(MoraError::Runtime(format!("{op}: missing argument {name}"))),
    }
}

fn expect_nonneg_u64_arg(args: &[Value], idx: usize, op: &str, name: &str) -> MoraResult<u64> {
    match args.get(idx) {
        Some(Value::Int(n)) if *n >= 0 => Ok(*n as u64),
        Some(Value::Int(n)) => Err(MoraError::Runtime(format!(
            "{op}: {name} must be non-negative, got {n}"
        ))),
        Some(_) => Err(MoraError::Runtime(format!("{op}: {name} must be an int"))),
        None => Err(MoraError::Runtime(format!("{op}: missing argument {name}"))),
    }
}

fn resolve_path_arg(
    core: &CoreRuntime,
    args: &[Value],
    idx: usize,
    op: &str,
    name: &str,
) -> MoraResult<(String, CheckedPath)> {
    match args.get(idx) {
        Some(Value::String(raw)) => {
            let checked = core.fs_context().resolve_path(raw, op)?;
            Ok((raw.clone(), checked))
        }
        Some(Value::External(obj)) => {
            if let Some(cp) = obj.as_any().downcast_ref::<CheckedPath>() {
                let valid = core.fs_context().validate_checked_path(cp, op)?;
                Ok((valid.display_string(), valid))
            } else {
                Err(MoraError::Runtime(format!(
                    "{op}: {name} must be a string or checked_path, got {}",
                    obj.type_name()
                )))
            }
        }
        Some(_) => Err(MoraError::Runtime(format!(
            "{op}: {name} must be a string or checked_path"
        ))),
        None => Err(MoraError::Runtime(format!("{op}: missing argument {name}"))),
    }
}

pub(crate) fn call_file_method_on_checked(
    core: &mut CoreRuntime,
    checked_in: &CheckedPath,
    method: &str,
    rest_args: &[Value],
) -> MoraResult<FileMethodResult> {
    let op = format!("file.{method}");
    let checked = core.fs_context().validate_checked_path(checked_in, &op)?;
    let raw = checked.display_string();

    match method {
        "read_text" => fs_string(core, move || {
            std::fs::read_to_string(checked.as_path())
                .map_err(|e| MoraError::Io(format!("{op}: cannot read '{raw}': {e}")))
        }),
        "write_text" => {
            let content = expect_str_arg(rest_args, 0, &op, "content")?;
            fs_unit(core, move || {
                let target = checked.as_path();
                if let Some(parent) = target.parent()
                    && !parent.as_os_str().is_empty()
                    && !parent.exists()
                {
                    return Err(MoraError::Runtime(format!(
                        "{op}: parent directory does not exist: {}",
                        parent.display()
                    )));
                }
                std::fs::write(target, &content)
                    .map_err(|e| MoraError::Io(format!("{op}: cannot write '{raw}': {e}")))
            })
        }
        "append_text" => {
            let content = expect_str_arg(rest_args, 0, &op, "content")?;
            fs_unit(core, move || {
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(checked.as_path())
                    .map_err(|e| MoraError::Io(format!("{op}: cannot open '{raw}': {e}")))?;
                f.write_all(content.as_bytes())
                    .map_err(|e| MoraError::Io(format!("{op}: cannot write '{raw}': {e}")))?;
                Ok(())
            })
        }
        "read_bytes" => fs_bytes(core, move || {
            std::fs::read(checked.as_path())
                .map_err(|e| MoraError::Io(format!("{op}: cannot read '{raw}': {e}")))
        }),
        "read_bytes_range" => {
            let offset = expect_nonneg_u64_arg(rest_args, 0, &op, "offset")?;
            let length = expect_nonneg_u64_arg(rest_args, 1, &op, "len")? as usize;
            fs_bytes(core, move || {
                use std::io::{Read, Seek, SeekFrom};
                let mut f = std::fs::File::open(checked.as_path())
                    .map_err(|e| MoraError::Io(format!("{op}: cannot open '{raw}': {e}")))?;
                let file_len = f
                    .metadata()
                    .map_err(|e| MoraError::Io(format!("{op}: cannot stat '{raw}': {e}")))?
                    .len();
                let end = offset
                    .checked_add(length as u64)
                    .ok_or_else(|| MoraError::Io(format!("{op}: offset + len overflow")))?;
                if end > file_len {
                    return Err(MoraError::Io(format!(
                        "{op}: requested range [{offset}..{end}) exceeds file size {file_len} for '{raw}'"
                    )));
                }
                if length == 0 {
                    return Ok(Vec::new());
                }
                f.seek(SeekFrom::Start(offset))
                    .map_err(|e| MoraError::Io(format!("{op}: seek failed on '{raw}': {e}")))?;
                let mut buf = vec![0u8; length];
                f.read_exact(&mut buf)
                    .map_err(|e| MoraError::Io(format!("{op}: read failed on '{raw}': {e}")))?;
                Ok(buf)
            })
        }
        "write_bytes" => {
            let Some(Value::Bytes(data)) = rest_args.first() else {
                return Err(MoraError::Runtime(format!("{op}: data must be bytes")));
            };
            let bytes = data.as_slice().to_vec();
            fs_unit(core, move || {
                let target = checked.as_path();
                if let Some(parent) = target.parent()
                    && !parent.as_os_str().is_empty()
                    && !parent.exists()
                {
                    return Err(MoraError::Runtime(format!(
                        "{op}: parent directory does not exist: {}",
                        parent.display()
                    )));
                }
                std::fs::write(target, &bytes)
                    .map_err(|e| MoraError::Io(format!("{op}: cannot write '{raw}': {e}")))
            })
        }
        "exists" => fs_bool(core, move || checked.as_path().exists()),
        "is_file" => fs_bool(core, move || checked.as_path().is_file()),
        "is_dir" => fs_bool(core, move || checked.as_path().is_dir()),
        "size" => fs_io(
            core,
            move || {
                let meta = std::fs::metadata(checked.as_path())
                    .map_err(|e| MoraError::Io(format!("{op}: cannot stat '{raw}': {e}")))?;
                Ok(meta.len() as f64)
            },
            Value::Float,
        ),
        "list" => fs_list(core, move || {
            let entries = std::fs::read_dir(checked.as_path())
                .map_err(|e| MoraError::Io(format!("{op}: cannot read dir '{raw}': {e}")))?;
            let mut names: Vec<String> = Vec::new();
            for entry in entries {
                let entry = entry.map_err(|e| MoraError::Io(format!("{op}: {e}")))?;
                names.push(entry.file_name().to_string_lossy().to_string());
            }
            names.sort();
            Ok(names)
        }),
        "mkdir" => fs_unit(core, move || {
            std::fs::create_dir(checked.as_path())
                .map_err(|e| MoraError::Io(format!("{op}: cannot create '{raw}': {e}")))
        }),
        "mkdir_all" => fs_unit(core, move || {
            std::fs::create_dir_all(checked.as_path())
                .map_err(|e| MoraError::Io(format!("{op}: cannot create '{raw}': {e}")))
        }),
        "remove" => fs_unit(core, move || {
            let p = checked.as_path();
            if p.is_dir() {
                std::fs::remove_dir(p)
                    .map_err(|e| MoraError::Io(format!("{op}: cannot remove dir '{raw}': {e}")))
            } else {
                std::fs::remove_file(p)
                    .map_err(|e| MoraError::Io(format!("{op}: cannot remove file '{raw}': {e}")))
            }
        }),
        "remove_all" => fs_unit(core, move || {
            std::fs::remove_dir_all(checked.as_path())
                .map_err(|e| MoraError::Io(format!("{op}: cannot remove '{raw}': {e}")))
        }),
        "touch" => fs_unit(core, move || {
            let p = checked.as_path();
            if !p.exists() {
                if let Some(parent) = p.parent()
                    && !parent.as_os_str().is_empty()
                    && !parent.exists()
                {
                    return Err(MoraError::Runtime(format!(
                        "{op}: parent directory does not exist: {}",
                        parent.display()
                    )));
                }
                std::fs::write(p, "")
                    .map_err(|e| MoraError::Io(format!("{op}: cannot create '{raw}': {e}")))?;
            }
            Ok(())
        }),
        _ => Err(MoraError::Runtime(format!(
            "checked_path has no method: {method}"
        ))),
    }
}

pub(crate) fn call_checked_path_io_method(
    core: &mut CoreRuntime,
    checked: &CheckedPath,
    method: &str,
    args: &[Value],
) -> MoraResult<Option<FileMethodResult>> {
    const IO_METHODS: [&str; 16] = [
        "exists",
        "is_file",
        "is_dir",
        "size",
        "list",
        "read_text",
        "write_text",
        "append_text",
        "read_bytes",
        "read_bytes_range",
        "write_bytes",
        "mkdir",
        "mkdir_all",
        "remove",
        "remove_all",
        "touch",
    ];
    if IO_METHODS.contains(&method) {
        return call_file_method_on_checked(core, checked, method, args).map(Some);
    }
    Ok(None)
}

pub fn call_file_method(
    core: &mut CoreRuntime,
    method: &str,
    args: &[Value],
) -> MoraResult<FileMethodResult> {
    let op = format!("file.{method}");

    match method {
        "check_path" => {
            let (_, checked) = resolve_path_arg(core, args, 0, &op, "path")?;
            ready(Value::External(Arc::new(checked)))
        }
        "is_confined" => ready(Value::Bool(core.fs_context().is_confined())),
        "env" => {
            let key = expect_str_arg(args, 0, &op, "key")?;
            match core.fs_context().env_var(&key, &op)? {
                Some(v) => ready(Value::String(v)),
                None => ready(Value::Nil),
            }
        }
        "os_name" => ready(Value::String(std::env::consts::OS.to_string())),
        "arch" => ready(Value::String(std::env::consts::ARCH.to_string())),
        "read_text" | "write_text" | "append_text" | "read_bytes" | "read_bytes_range"
        | "write_bytes" | "exists" | "is_file" | "is_dir" | "size" | "list" | "mkdir"
        | "mkdir_all" | "remove" | "remove_all" | "touch" => {
            let (_, checked) = resolve_path_arg(core, args, 0, &op, "path")?;
            call_file_method_on_checked(core, &checked, method, &args[1..])
        }
        "rename" => {
            let (from, checked_from) =
                resolve_path_arg(core, args, 0, "file.rename (from)", "from")?;
            let (to, checked_to) = resolve_path_arg(core, args, 1, "file.rename (to)", "to")?;
            fs_unit(core, move || {
                std::fs::rename(checked_from.as_path(), checked_to.as_path()).map_err(|e| {
                    MoraError::Io(format!(
                        "file.rename: cannot rename '{from}' -> '{to}': {e}"
                    ))
                })
            })
        }
        "copy" => {
            let (from, checked_from) = resolve_path_arg(core, args, 0, "file.copy (from)", "from")?;
            let (to, checked_to) = resolve_path_arg(core, args, 1, "file.copy (to)", "to")?;
            fs_unit(core, move || {
                std::fs::copy(checked_from.as_path(), checked_to.as_path()).map_err(|e| {
                    MoraError::Io(format!("file.copy: cannot copy '{from}' -> '{to}': {e}"))
                })?;
                Ok(())
            })
        }
        "cwd" => ready(Value::String(
            core.fs_context().cwd().to_string_lossy().to_string(),
        )),
        "chdir" => {
            let (raw, _) = resolve_path_arg(core, args, 0, &op, "path")?;
            core.fs_context_mut().chdir(&raw, &op)?;
            ready(Value::Nil)
        }
        "home_dir" => ready(Value::String(core.fs_context().home_dir(&op)?)),
        "join" => {
            let mut pb = std::path::PathBuf::new();
            for arg in args {
                match arg {
                    Value::String(s) => {
                        if s.contains('\0') {
                            return Err(MoraError::Runtime(
                                "file.join: invalid NUL byte in path".to_string(),
                            ));
                        }
                        pb.push(s);
                    }
                    Value::External(obj) => {
                        if let Some(cp) = obj.as_any().downcast_ref::<CheckedPath>() {
                            pb.push(cp.as_path());
                        } else {
                            return Err(MoraError::Runtime(
                                "file.join: all arguments must be strings or checked_path"
                                    .to_string(),
                            ));
                        }
                    }
                    _ => {
                        return Err(MoraError::Runtime(
                            "file.join: all arguments must be strings or checked_path".to_string(),
                        ));
                    }
                }
            }
            ready(Value::String(pb.to_string_lossy().to_string()))
        }
        "abs" => {
            let (_, checked) = resolve_path_arg(core, args, 0, &op, "path")?;
            ready(Value::String(checked.display_string()))
        }
        "basename" => {
            let path = expect_str_arg(args, 0, &op, "path")?;
            let p = std::path::Path::new(&path);
            let name = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            ready(Value::String(name))
        }
        "dirname" => {
            let path = expect_str_arg(args, 0, &op, "path")?;
            let p = std::path::Path::new(&path);
            let parent = p
                .parent()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            ready(Value::String(parent))
        }
        "extname" => {
            let path = expect_str_arg(args, 0, &op, "path")?;
            let p = std::path::Path::new(&path);
            let ext = p
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default();
            ready(Value::String(ext))
        }
        _ => Err(MoraError::Runtime(format!("file.{method}: unknown method"))),
    }
}
