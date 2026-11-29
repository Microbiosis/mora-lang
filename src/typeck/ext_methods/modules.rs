//! 模块命名空间方法表：`json` / `file` / `math` / `stats` / `linalg` / `exec` / `random`。
//!
//! 规则来源：
//! - `crate::typeck::methods` 的模块方法组表 `MATH_METHODS` / `JSON_METHODS` /
//!   `FILE_METHODS` / `EXEC_METHODS` / `STATS_METHODS` / `LINALG_METHODS`（经
//!   `module_groups` → `module_method_signature` 查表；返回类型与元数逐条核对自
//!   `runtime::builtins` 的 `call_*_method` 实现）；
//! - `random` 不在上述模块表里：它走 `Type::RandomModule` + ambient effect，
//!   返回类型来自 `crate::typeck::solver` 的 `seed_ambient_effect_signatures`
//!   （`random_random` → float、`random_rand_int` → int、`random_rand_choice` → any 等）。
//!
//! 返回类型是**实参无法静态确定时**的签名投影：`hm` 的 `try_infer_module_tensor_method`
//! 会在实参是张量/标量时进一步精化（`linalg.matmul` 对张量实参返回张量、
//! `math.abs` 保持实参数值类型、`file.read_binary` 把长度从符号 `_` 精化为类型变量），
//! 该精化分支优先于本表。
//!
//! 模块名与方法名都区分大小写；未知模块或未知方法返回 `None`。

use super::{byte_tensor, dict_of, list_of};
use crate::common::types::Type;

/// 已覆盖的模块名，顺序即 [`super::known_modules`] 的返回顺序。
pub(super) const KNOWN_MODULES: &[&str] =
    &["json", "file", "math", "stats", "linalg", "exec", "random"];

/// 按模块名与方法名求返回类型；未知组合返回 `None`。
pub(super) fn method_type(module: &str, method: &str) -> Option<Type> {
    match module {
        "json" => json_method_type(method),
        "file" => file_method_type(method),
        "math" => math_method_type(method),
        "stats" => stats_method_type(method),
        "linalg" => linalg_method_type(method),
        "exec" => exec_method_type(method),
        "random" => random_method_type(method),
        _ => None,
    }
}

/// `json` 模块：`stringify` 返回文本；`parse` 的结果由输入文本决定（对象/数组/标量），
/// 无法静态确定，按已登记的签名给 `any`。
fn json_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "stringify" => Type::String,
        "parse" => Type::Any,
        _ => return None,
    })
}

/// `file` 模块：路径派生/读取返回文本，目录列举返回 `list<string>`，
/// 写操作返回 `nil`，`check_path` 返回沙箱路径凭证，
/// `read_binary` / `read_binary_range` 返回 `u8` 张量。
fn file_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "read_text" | "read_bytes" | "abs" | "basename" | "dirname" | "extname" => Type::String,
        "cwd" | "home_dir" | "os_name" | "arch" | "join" => Type::String,
        "is_confined" => Type::Bool,
        "check_path" => Type::CheckedPath,
        "env" => Type::Union(vec![Type::String, Type::Nil]),
        "size" => Type::Float,
        "list" => list_of(Type::String),
        "exists" | "is_file" | "is_dir" => Type::Bool,
        "mkdir" | "mkdir_all" | "remove" | "remove_all" | "touch" | "chdir" => Type::Nil,
        "write_text" | "append_text" | "write_bytes" | "write_binary" | "rename" | "copy" => {
            Type::Nil
        }
        "read_binary" | "read_binary_range" => byte_tensor(),
        _ => return None,
    })
}

/// `math` 模块：常量与一元/二元浮点函数返回 `float`；`abs` / `sign` /
/// `floor` / `ceil` / `round` / `trunc` 保持数值类型（登记为 `int | float`，
/// `hm` 在调用点按实参类型精化）；类型谓词返回 `bool`。
fn math_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "PI" | "E" | "TAU" | "INF" | "NAN" => Type::Float,
        "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "exp"
        | "log" | "log2" | "log10" | "log1p" | "sqrt" | "cbrt" | "fract" | "pow" | "hypot"
        | "atan2" => Type::Float,
        "abs" | "sign" | "floor" | "ceil" | "round" | "trunc" => {
            Type::Union(vec![Type::Int, Type::Float])
        }
        "is_nan" | "is_inf" | "is_finite" => Type::Bool,
        _ => return None,
    })
}

/// `stats` 模块：一元统计量与相关/协方差返回 `float`；`histogram` 返回
/// `list<dict<string, float>>`（每个 bin 是 `{lo, hi, count}`）。
fn stats_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "sum" | "mean" | "median" | "var" | "stddev" | "min" | "max" | "quantile" | "corr"
        | "cov" => Type::Float,
        "histogram" => list_of(dict_of(Type::String, Type::Float)),
        _ => return None,
    })
}

/// `linalg` 模块：矩阵结果返回 `list<list<float>>`，向量结果返回 `list<float>`，
/// 标量结果返回 `float`。张量实参的精化结果（张量进张量出）由 `hm` 给出。
fn linalg_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "transpose" | "matmul" => list_of(list_of(Type::Float)),
        "cross" => list_of(Type::Float),
        "dot" | "norm" => Type::Float,
        _ => return None,
    })
}

/// `exec` 模块：`parallel` 的每个命令结果是 `dict<string, any>`。
fn exec_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "parallel" => list_of(dict_of(Type::String, Type::Any)),
        _ => return None,
    })
}

/// `random` 模块：返回类型来自 `hm` 的 ambient 效果签名
/// （`random_random` / `random_rand_int` / `random_rand_float` /
/// `random_rand_choice` / `random_seed` / `random_shuffle`）。
///
/// 注意：`dispatch::RANDOM_METHODS` 只列出五个方法名（不含 `random` 本身），
/// 但 `hm::infer::infer_random_method` 与运行期 `dispatch_op` 都支持 `random.random()`，
/// 本表按 ambient 签名登记六个方法。
fn random_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "random" => Type::Float,
        "rand_int" => Type::Int,
        "rand_float" => Type::Float,
        "rand_choice" => Type::Any,
        "seed" => Type::Nil,
        "shuffle" => list_of(Type::Any),
        _ => return None,
    })
}
