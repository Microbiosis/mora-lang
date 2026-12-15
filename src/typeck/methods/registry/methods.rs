//! 按接收者类型索引的方法签名表 + 返回类型规则（数据）。

use crate::common::builtins::{Signature, module_method_signature};
use crate::common::types::{Type, TypeVarId};
use crate::typeck::builtin_methods::json_result_type;
use crate::typeck::ext_methods::{
    cost_report_type, profiler_events_type, profiler_summary_type, run_profiled_type,
};
use crate::typeck::rules::builtins::dict_index_type;

/// A top-level `ForAll` scheme with one rigid variable; callers instantiate it per call.
fn forall_var(name: &str) -> Type {
    let var = TypeVarId::Rigid(name.to_string());
    Type::ForAll(vec![var.clone()], Box::new(Type::TypeVar(var)))
}

pub fn method_arity(receiver: &Type, method: &str) -> Option<usize> {
    if let Some(sig) = method_signature(receiver, method) {
        Some(sig.params.len())
    } else {
        None
    }
}

///  Look up a method's `Signature` (parameter list + return type) for
///  `receiver`. Returns `None` for unknown `(receiver, method)` pairs.
pub fn method_signature(receiver: &Type, method: &str) -> Option<Signature> {
    if let Type::BuiltinModule(module) = receiver {
        return module_method_signature(module, method);
    }
    if let Type::Union(members) = receiver
        && !members.is_empty()
    {
        let mut member_sigs: Vec<Signature> = Vec::with_capacity(members.len());
        for m in members {
            let sig = method_signature(m, method)?;
            member_sigs.push(sig);
        }
        let first = member_sigs[0].clone();
        if member_sigs.iter().all(|s| {
            s.params.len() == first.params.len()
                && s.min_arity == first.min_arity
                && s.variadic == first.variadic
        }) {
            let mut merged_params = first.params.clone();
            if let Some(p0) = merged_params.first_mut() {
                p0.1 = receiver.clone();
            }
            let mut ret_types: Vec<Type> = Vec::new();
            for s in &member_sigs {
                if !ret_types.contains(&s.return_type) {
                    ret_types.push(s.return_type.clone());
                }
            }
            let merged_ret = if ret_types.len() == 1 {
                ret_types.remove(0)
            } else {
                Type::Union(ret_types)
            };
            let mut sig = match first.min_arity {
                Some(min_a) => Signature::with_min_arity(merged_params, min_a, merged_ret),
                None => Signature::new(merged_params, merged_ret),
            };
            sig.variadic = first.variadic;
            return Some(sig);
        }
    }
    if let Some(sig) = method_signature_builtin(receiver, method) {
        return Some(sig);
    }
    if let Some(sig) = method_signature_via_type(receiver, method) {
        return Some(sig);
    }
    if method == "len" {
        // v0.104.6：`Float` → `Int`，与运行期及本文件上方的 builtin 签名一致。
        return Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Int,
        ));
    }
    None
}

fn method_signature_builtin(receiver: &Type, method: &str) -> Option<Signature> {
    match (receiver, method) {
        (Type::Fin(_), "val") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Int,
        )),
        // v0.75.16: 保留 List 元素类型（此前 map/filter/push 返回 List<Any>、
        // reduce/pop/get 返回 Any — 元素类型信息丢失）。
        // v0.75.16: 保留 List 元素类型。map/filter 接收闭包参数（M2 前
        // 用 Any 宽松约束）；push 接收元素参数（elem 类型）。
        (Type::List(elem), "map" | "filter") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("f".to_string(), forall_var("F")),
            ],
            Type::List(elem.clone()),
        )),
        (Type::List(elem), "push") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("value".to_string(), elem.as_ref().clone()),
            ],
            Type::List(elem.clone()),
        )),
        (Type::List(elem), "pop") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            (**elem).clone(),
        )),
        // ── v0.104.6 D130：补齐 spec §12 承诺、运行期已实现、但 typeck 无签名的
        // 9 个 List 方法 ──────────────────────────────────────────────
        //
        // 缺陷形态是**假阴性**（与 D54 的 `let n: String = d.len()` 同型）：
        // 无签名 → 返回未解算的 TypeVar → 与**任何**标注都「相容」→
        // 类型标注形同虚设。实测：
        //   let xs = [1, 2, 3]
        //   let bad: string = xs.take(2)     → exit 0，**零诊断**，而运行时
        //                                          `bad` 是个 list
        //
        // 运行期全部可用（已实测）：`reduce`=6.0、`take`=[1,2]、`drop`=[2,3]、
        // `window`=[[1,2],[2,3]]、`batch`=[[1,2],[3]]、`flatten`=[1,2,3]、
        // `transpose`（要求矩形）、`reshape`、`shape`。
        //
        // 返回类型尽量保留元素类型 `elem`（与上方 map/filter/push 同做法）；
        // flatten 由 `flattened_element` 递归剥离嵌套列表层。
        (Type::List(elem), "take" | "drop") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("n".to_string(), Type::Union(vec![Type::Int, Type::Float])),
            ],
            Type::List(elem.clone()),
        )),
        (Type::List(elem), "window" | "batch") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                (
                    "size".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
            ],
            Type::List(Box::new(Type::List(elem.clone()))),
        )),
        (Type::List(elem), "reduce") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("f".to_string(), forall_var("F")),
                // 累加初值必须与元素同类型（`[1,2,3].reduce(f, "")` 是错的）
                ("init".to_string(), elem.as_ref().clone()),
            ],
            (**elem).clone(),
        )),
        (Type::List(elem), "reshape") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                (
                    "rows".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
                (
                    "cols".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
            ],
            Type::List(elem.clone()),
        )),
        (Type::List(elem), "transpose") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::List(Box::new(Type::List(elem.clone()))),
        )),
        (Type::List(elem), "flatten") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            // 递归剥掉嵌套 list 层，保留最内层元素类型。
            Type::List(Box::new(crate::typeck::builtin_methods::flattened_element(
                elem,
            ))),
        )),
        (Type::List(_), "shape") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::List(Box::new(Type::Int)),
        )),
        // 列表统计与排序（运行期 call_method_list_inner 的
        // "sum" | "mean" | "median" | "stddev" | "var" | "min" | "max" 分支复用
        // stats.*，结果一律 Float；"sort" 返回同元素类型的列表）。
        (Type::List(_), "sum" | "mean" | "median" | "stddev" | "var" | "min" | "max") => Some(
            Signature::new(vec![("self".to_string(), receiver.clone())], Type::Float),
        ),
        (Type::List(elem), "sort") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::List(elem.clone()),
        )),
        // v0.104.6 D52：下标收 **Int | Float**，与运行期 `index_value` 的
        // 两个分支（`(Value::List, Value::Int)` / `(Value::List, Value::Float)`，
        // 两者都走 `checked_index`）对齐。
        //
        // 收窄成单边会让同一操作的两种写法出现分歧（`xs.get(1)` 被拒，而
        // 等价的 `xs[1]` 落 `Any` 放行），故收 Int | Float。
        (Type::List(elem), "get") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                (
                    "index".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
            ],
            (**elem).clone(),
        )),
        (Type::List(elem), "set") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                (
                    "index".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
                ("value".to_string(), (**elem).clone()),
            ],
            Type::List(elem.clone()),
        )),
        // v0.104.6：以下三条 `len` 方法签名此前声明 `Type::Float`，与运行期的
        // `Value::Int` 不符（详见上方 builtin `len` 签名的说明）。
        (Type::List(_), "len") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Int,
        )),
        // get 接收 key（String）；返回 Union<V, Nil>（v0.75.16 unify 成员合一）
        (Type::Dict(_, v), "get") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("key".to_string(), Type::String),
            ],
            dict_index_type(v.as_ref()),
        )),
        // set 接收 key + value
        //
        // v0.104.6 D127：形参 `value` 此前绑成 **dict 自身的 `V`**，与 spec §12
        // 方法表 `.set(key, val) | string, any -> dict` 明确写的 **`any`** 相悖。
        // 后果是一条**假阳性**：
        //   let d = {a: 1}
        //   let e = d.set("b", "text")     → 报 expected float, got string
        // 而运行期 `Value::Dict(HashMap<String, Value>)` **完全支持**异质，
        // `json.parse` 也能产出异质 dict（它的 `V` 未受约束，故那条路径可用）——
        // 于是「从字面量 dict 出发就不能再加异质键」，同一门语言里两套行为。
        //
        // `keys` / `values` / `len` / `get` 四条签名都正确，`set` 是**孤例**，
        // 故按疏漏修正而非设计决定。
        //
        // 返回类型同步放宽为 `Dict(k, Any)`：形参放宽后若仍返回 `Dict(k, v)`，
        // 存进去的 `Any` 值与声明的 `v` 会对不上（`e["b"]` 又会被按 `v` 检查而
        // 再次报错）。spec 的 `-> dict` 未指定 `V`，且运行时确实可异质。
        (Type::Dict(k, v), "set") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("key".to_string(), k.as_ref().clone()),
                (
                    "value".to_string(),
                    Type::ForAll(
                        vec![TypeVarId::Rigid("V2".to_string())],
                        Box::new(Type::TypeVar(TypeVarId::Rigid("V2".to_string()))),
                    ),
                ),
            ],
            Type::ForAll(
                vec![TypeVarId::Rigid("V2".to_string())],
                Box::new(Type::Dict(
                    k.clone(),
                    Box::new(Type::Union(vec![
                        v.as_ref().clone(),
                        Type::TypeVar(TypeVarId::Rigid("V2".to_string())),
                    ])),
                )),
            ),
        )),
        (Type::Dict(k, v), "remove") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("key".to_string(), k.as_ref().clone()),
            ],
            Type::Dict(k.clone(), v.clone()),
        )),
        (Type::Dict(k, _), "keys") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::List(Box::new(k.as_ref().clone())),
        )),
        (Type::Dict(_, v), "values") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::List(Box::new(v.as_ref().clone())),
        )),
        (Type::Dict(_, _), "len") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Int,
        )),
        // dict 的 JSON 投影（运行期 call_method_dict_pure 的 "json" 分支读 "body" 键）：
        // 成功给 {ok: 解析值}，失败给 {err: string}。
        (Type::Dict(_, _), "json") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            json_result_type(),
        )),
        (Type::Result_(_, _), "is_ok" | "is_err") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Bool,
        )),
        (Type::Result_(ok_ty, _), "unwrap") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            (**ok_ty).clone(),
        )),
        (Type::Result_(ok_ty, _), "unwrap_or") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("default".to_string(), (**ok_ty).clone()),
            ],
            (**ok_ty).clone(),
        )),
        (Type::Result_(_, err_ty), "unwrap_err") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            (**err_ty).clone(),
        )),
        (Type::Result_(ok_ty, _), "ok") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Union(vec![(**ok_ty).clone(), Type::Nil]),
        )),
        (Type::Result_(_, err_ty), "err") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Union(vec![(**err_ty).clone(), Type::Nil]),
        )),
        (Type::String, "len" | "byte_len") => Some(Signature::new(
            vec![("self".to_string(), Type::String)],
            Type::Int,
        )),
        (Type::String, "byte_at") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::String),
                ("index".to_string(), Type::Int),
            ],
            Type::Int,
        )),
        (Type::String, "byte_slice") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::String),
                ("start".to_string(), Type::Int),
                ("end".to_string(), Type::Int),
            ],
            Type::String,
        )),
        (Type::String, "find_byte") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::String),
                ("byte".to_string(), Type::Int),
                ("start".to_string(), Type::Union(vec![Type::Int, Type::Nil])),
            ],
            2,
            Type::Int,
        )),
        (Type::String, "to_bytes") => Some(Signature::new(
            vec![("self".to_string(), Type::String)],
            Type::Bytes,
        )),
        // ── First-class zero-copy Bytes methods ──
        (Type::Bytes, "len") => Some(Signature::new(
            vec![("self".to_string(), Type::Bytes)],
            Type::Int,
        )),
        (Type::Bytes, "is_empty") => Some(Signature::new(
            vec![("self".to_string(), Type::Bytes)],
            Type::Bool,
        )),
        (Type::Bytes, "get") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("index".to_string(), Type::Int),
            ],
            Type::Union(vec![Type::Int, Type::Nil]),
        )),
        (
            Type::Bytes,
            "at" | "read_u16_le" | "read_i16_le" | "read_u32_le" | "read_i32_le" | "read_i64_le",
        ) => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("offset".to_string(), Type::Int),
            ],
            Type::Int,
        )),
        (Type::Bytes, "read_f32_le" | "read_f64_le") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("offset".to_string(), Type::Int),
            ],
            Type::Float,
        )),
        (Type::Bytes, "slice") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("start".to_string(), Type::Int),
                ("end".to_string(), Type::Int),
            ],
            Type::Bytes,
        )),
        (
            Type::Bytes,
            "push" | "push_u16_le" | "push_i16_le" | "push_u32_le" | "push_i32_le" | "push_i64_le",
        ) => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("value".to_string(), Type::Int),
            ],
            Type::Bytes,
        )),
        (Type::Bytes, "push_f32_le" | "push_f64_le") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                (
                    "value".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
            ],
            Type::Bytes,
        )),
        (Type::Bytes, "set") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("index".to_string(), Type::Int),
                ("byte".to_string(), Type::Int),
            ],
            Type::Bytes,
        )),
        (Type::Bytes, "concat") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("other".to_string(), Type::Bytes),
            ],
            Type::Bytes,
        )),
        (Type::Bytes, "find") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::Bytes),
                ("needle".to_string(), Type::Bytes),
                ("start".to_string(), Type::Union(vec![Type::Int, Type::Nil])),
            ],
            2,
            Type::Int,
        )),
        (Type::Bytes, "starts_with" | "ends_with" | "contains") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("needle".to_string(), Type::Bytes),
            ],
            Type::Bool,
        )),
        (Type::Bytes, "split") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Bytes),
                ("sep".to_string(), Type::Bytes),
            ],
            Type::List(Box::new(Type::Bytes)),
        )),
        (Type::Bytes, "to_utf8" | "to_utf8_lossy" | "to_hex") => Some(Signature::new(
            vec![("self".to_string(), Type::Bytes)],
            Type::String,
        )),
        (Type::Bytes, "try_to_utf8") => Some(Signature::new(
            vec![("self".to_string(), Type::Bytes)],
            Type::Result_(Box::new(Type::String), Box::new(Type::String)),
        )),
        (Type::Bytes, "to_list") => Some(Signature::new(
            vec![("self".to_string(), Type::Bytes)],
            Type::List(Box::new(Type::Int)),
        )),
        // v0.104.2: String 方法签名补全**实参**。此前 `upper/lower/trim/replace`
        // 与 `starts_with/ends_with/contains/split` 各自共用一条只声明 `self`
        // 的签名，而运行期 `call_method_string` 对这些名字都要读实参：
        //   replace(from, to) / starts_with(p) / ends_with(p) / contains(n) / split(sep)
        // 于是 `"a,b" |> split(",")` 报 "Expected 0 arguments, got 1"
        //（spec §7.6 的管道示例正是这个形状）。按运行期真实 arity 拆开。
        (Type::String, "upper" | "lower" | "trim") => Some(Signature::new(
            vec![("self".to_string(), Type::String)],
            Type::String,
        )),
        (Type::String, "replace") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::String),
                ("from".to_string(), Type::String),
                ("to".to_string(), Type::String),
            ],
            Type::String,
        )),
        (Type::String, "starts_with" | "ends_with" | "contains") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::String),
                ("needle".to_string(), Type::String),
            ],
            Type::Bool,
        )),
        (Type::String, "split") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::String),
                ("sep".to_string(), Type::String),
            ],
            Type::List(Box::new(Type::String)),
        )),
        // 字符串 JSON 投影（运行期 call_method_string_pure 的 "json" 分支）：
        // 成功给 {ok: 解析值}，失败给 {err: string}。
        (Type::String, "json") => Some(Signature::new(
            vec![("self".to_string(), Type::String)],
            json_result_type(),
        )),
        // ── Go-style Channel<T>, TaskHandle<T>, and Context methods ──
        (Type::Channel(elem), "send") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("value".to_string(), (**elem).clone()),
            ],
            Type::Nil,
        )),
        (Type::Channel(elem), "try_send") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("value".to_string(), (**elem).clone()),
            ],
            Type::Bool,
        )),
        (Type::Channel(elem), "send_ctx") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("value".to_string(), (**elem).clone()),
                ("ctx".to_string(), Type::Context),
            ],
            Type::Nil,
        )),
        (Type::Channel(elem), "recv") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            (**elem).clone(),
        )),
        (Type::Channel(elem), "try_recv") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Union(vec![(**elem).clone(), Type::Nil]),
        )),
        (Type::Channel(elem), "recv_ctx") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("ctx".to_string(), Type::Context),
            ],
            (**elem).clone(),
        )),
        (Type::Channel(_), "close") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Nil,
        )),
        (Type::Channel(_), "is_closed") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Bool,
        )),
        (Type::Channel(_), "len" | "capacity") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Int,
        )),
        (Type::TaskHandle(res), "join") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            (**res).clone(),
        )),
        (Type::TaskHandle(_), "abort") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Nil,
        )),
        (Type::TaskHandle(_), "is_done") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Bool,
        )),
        (Type::TaskHandle(_), "context") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Context,
        )),
        (Type::Context, "child") => Some(Signature::new(
            vec![("self".to_string(), Type::Context)],
            Type::Context,
        )),
        (Type::Context, "with_timeout") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Context),
                ("ms".to_string(), Type::Union(vec![Type::Int, Type::Float])),
            ],
            Type::Context,
        )),
        (Type::Context, "cancel") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::Context),
                (
                    "reason".to_string(),
                    Type::Union(vec![Type::String, Type::Nil]),
                ),
            ],
            Type::Nil,
        )),
        (Type::Context, "is_cancelled") => Some(Signature::new(
            vec![("self".to_string(), Type::Context)],
            Type::Bool,
        )),
        (Type::Context, "spawn") => Some(Signature::variadic(
            vec![
                ("self".to_string(), Type::Context),
                (
                    "fn".to_string(),
                    Type::ForAll(
                        vec![TypeVarId::Rigid("F".to_string())],
                        Box::new(Type::TypeVar(TypeVarId::Rigid("F".to_string()))),
                    ),
                ),
            ],
            Type::ForAll(
                vec![TypeVarId::Rigid("T".to_string())],
                Box::new(Type::TaskHandle(Box::new(Type::TypeVar(TypeVarId::Rigid(
                    "T".to_string(),
                ))))),
            ),
        )),
        // ── Wave 2: AsyncTcpListener / AsyncTcpStream methods ──
        (Type::TcpListener, "accept") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TcpListener),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            1,
            Type::TcpStream,
        )),
        (Type::TcpListener, "local_addr") => Some(Signature::new(
            vec![("self".to_string(), Type::TcpListener)],
            Type::String,
        )),
        (Type::TcpListener, "close") => Some(Signature::new(
            vec![("self".to_string(), Type::TcpListener)],
            Type::Nil,
        )),
        (Type::TcpListener, "is_closed") => Some(Signature::new(
            vec![("self".to_string(), Type::TcpListener)],
            Type::Bool,
        )),
        (Type::TcpStream, "read" | "read_line") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TcpStream),
                (
                    "max_bytes".to_string(),
                    Type::Union(vec![Type::Int, Type::Nil]),
                ),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            1,
            Type::String,
        )),
        (Type::TcpStream, "read_bytes") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TcpStream),
                (
                    "max_bytes".to_string(),
                    Type::Union(vec![Type::Int, Type::Nil]),
                ),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            1,
            Type::Bytes,
        )),
        (Type::TcpStream, "write") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TcpStream),
                ("data".to_string(), Type::String),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            2,
            Type::Int,
        )),
        (Type::TcpStream, "write_bytes") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TcpStream),
                ("bytes".to_string(), Type::Bytes),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            2,
            Type::Int,
        )),
        (Type::TcpStream, "shutdown" | "close") => Some(Signature::new(
            vec![("self".to_string(), Type::TcpStream)],
            Type::Nil,
        )),
        (Type::TcpStream, "is_closed") => Some(Signature::new(
            vec![("self".to_string(), Type::TcpStream)],
            Type::Bool,
        )),
        (Type::TcpStream, "local_addr" | "peer_addr") => Some(Signature::new(
            vec![("self".to_string(), Type::TcpStream)],
            Type::String,
        )),
        // ── v0.110.1: Native Async TLS 1.2/1.3 Listener / Stream methods ──
        (Type::TlsListener, "accept") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TlsListener),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            1,
            Type::TlsStream,
        )),
        (Type::TlsListener, "local_addr") => Some(Signature::new(
            vec![("self".to_string(), Type::TlsListener)],
            Type::String,
        )),
        (Type::TlsListener, "close") => Some(Signature::new(
            vec![("self".to_string(), Type::TlsListener)],
            Type::Nil,
        )),
        (Type::TlsListener, "is_closed") => Some(Signature::new(
            vec![("self".to_string(), Type::TlsListener)],
            Type::Bool,
        )),
        (Type::TlsStream, "read" | "read_line") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TlsStream),
                (
                    "max_bytes".to_string(),
                    Type::Union(vec![Type::Int, Type::Nil]),
                ),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            1,
            Type::String,
        )),
        (Type::TlsStream, "read_bytes") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TlsStream),
                (
                    "max_bytes".to_string(),
                    Type::Union(vec![Type::Int, Type::Nil]),
                ),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            1,
            Type::Bytes,
        )),
        (Type::TlsStream, "write") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TlsStream),
                ("data".to_string(), Type::String),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            2,
            Type::Int,
        )),
        (Type::TlsStream, "write_bytes") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TlsStream),
                ("bytes".to_string(), Type::Bytes),
                (
                    "ctx".to_string(),
                    Type::Union(vec![Type::Context, Type::Nil]),
                ),
            ],
            2,
            Type::Int,
        )),
        (Type::TlsStream, "shutdown" | "close") => Some(Signature::new(
            vec![("self".to_string(), Type::TlsStream)],
            Type::Nil,
        )),
        (Type::TlsStream, "is_closed") => Some(Signature::new(
            vec![("self".to_string(), Type::TlsStream)],
            Type::Bool,
        )),
        (
            Type::TlsStream,
            "local_addr" | "peer_addr" | "tls_version" | "cipher_suite" | "alpn_protocol",
        ) => Some(Signature::new(
            vec![("self".to_string(), Type::TlsStream)],
            Type::String,
        )),
        // ── Wave 4: TensorComputeDag & KVPageAllocator methods ──
        (Type::ComputeDag, "fuse" | "compile") => Some(Signature::new(
            vec![("self".to_string(), Type::ComputeDag)],
            Type::ComputeDag,
        )),
        (Type::ComputeDag, "vjp" | "grad" | "jvp") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::ComputeDag),
                ("input_idx".to_string(), Type::Int),
            ],
            1,
            Type::ComputeDag,
        )),
        (Type::ComputeDag, "run") => Some(Signature::variadic(
            vec![
                ("self".to_string(), Type::ComputeDag),
                ("input".to_string(), forall_var("T")),
            ],
            Type::any_tensor(),
        )),
        (Type::ComputeDag, "run_multi") => Some(Signature::variadic(
            vec![
                ("self".to_string(), Type::ComputeDag),
                ("input".to_string(), forall_var("T")),
            ],
            Type::List(Box::new(Type::any_tensor())),
        )),
        (Type::ComputeDag, "autodiff") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::ComputeDag),
                (
                    "wrt_indices".to_string(),
                    Type::Union(vec![Type::Int, Type::List(Box::new(Type::Int)), Type::Nil]),
                ),
            ],
            1,
            Type::ComputeDag,
        )),
        (Type::ComputeDag, "autodiff_checkpointed") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::ComputeDag),
                (
                    "arg1".to_string(),
                    Type::Union(vec![Type::Int, Type::List(Box::new(Type::Int)), Type::Nil]),
                ),
                ("arg2".to_string(), Type::Int),
            ],
            2,
            Type::ComputeDag,
        )),
        (Type::ComputeDag, "checkpoint") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::ComputeDag),
                ("vram_budget_bytes".to_string(), Type::Int),
            ],
            Type::ComputeDag,
        )),
        (Type::ComputeDag, "node_count" | "fused_count" | "output_count") => Some(Signature::new(
            vec![("self".to_string(), Type::ComputeDag)],
            Type::Int,
        )),
        (Type::ComputeDag, "is_fused") => Some(Signature::new(
            vec![("self".to_string(), Type::ComputeDag)],
            Type::Bool,
        )),
        (Type::ComputeDag, "op_names") => Some(Signature::new(
            vec![("self".to_string(), Type::ComputeDag)],
            Type::List(Box::new(Type::String)),
        )),
        (Type::ComputeDag, "to_dot" | "cache_key") => Some(Signature::new(
            vec![("self".to_string(), Type::ComputeDag)],
            Type::String,
        )),
        (Type::ComputeDag, "memory_plan" | "cache_stats") => Some(Signature::new(
            vec![("self".to_string(), Type::ComputeDag)],
            Type::Dict(Box::new(Type::String), Box::new(Type::Int)),
        )),
        (Type::ComputeDag, "cost_report") => Some(Signature::new(
            vec![("self".to_string(), Type::ComputeDag)],
            cost_report_type(),
        )),
        (Type::ComputeDag, "run_profiled") => Some(Signature::variadic(
            vec![
                ("self".to_string(), Type::ComputeDag),
                ("input".to_string(), forall_var("T")),
            ],
            run_profiled_type(),
        )),
        (Type::ComputeDag, "backend_info") => Some(Signature::new(
            vec![("self".to_string(), Type::ComputeDag)],
            Type::Dict(Box::new(Type::String), Box::new(Type::String)),
        )),
        (Type::KVAllocator, "alloc_seq") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
                (
                    "priority".to_string(),
                    Type::Union(vec![Type::Int, Type::Nil]),
                ),
            ],
            2,
            Type::Bool,
        )),
        (Type::KVAllocator, "set_priority") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
                ("priority".to_string(), Type::Int),
            ],
            Type::Nil,
        )),
        (Type::KVAllocator, "set_quota") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("max_bytes".to_string(), Type::Int),
            ],
            Type::Nil,
        )),
        (Type::KVAllocator, "on_watermark") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                (
                    "threshold".to_string(),
                    Type::Union(vec![Type::Float, Type::Int]),
                ),
                ("callback".to_string(), forall_var("F")),
            ],
            Type::Nil,
        )),
        (Type::KVAllocator, "clear_watermarks") => Some(Signature::new(
            vec![("self".to_string(), Type::KVAllocator)],
            Type::Nil,
        )),
        (Type::KVAllocator, "append_tokens") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
                ("count".to_string(), Type::Int),
            ],
            Type::List(Box::new(Type::Int)),
        )),
        (Type::KVAllocator, "fork_seq") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("src_seq_id".to_string(), Type::Int),
                ("dst_seq_id".to_string(), Type::Int),
            ],
            Type::List(Box::new(Type::Int)),
        )),
        (Type::KVAllocator, "write_kv") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
                ("token_pos".to_string(), Type::Int),
                ("k".to_string(), Type::DynTensor),
                ("v".to_string(), Type::DynTensor),
            ],
            Type::Nil,
        )),
        (Type::KVAllocator, "read_kv") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
            ],
            Type::List(Box::new(Type::any_tensor())),
        )),
        (Type::KVAllocator, "free_seq" | "seq_tokens" | "seq_priority") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
            ],
            Type::Int,
        )),
        (Type::KVAllocator, "seq_pages") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
            ],
            Type::List(Box::new(Type::Int)),
        )),
        (Type::KVAllocator, "evict_preempt") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::KVAllocator),
                (
                    "max_victim_priority".to_string(),
                    Type::Union(vec![Type::Int, Type::Nil]),
                ),
            ],
            1,
            Type::Int,
        )),
        (Type::KVAllocator, "reclaim_for") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("pages_needed".to_string(), Type::Int),
                ("requester_priority".to_string(), Type::Int),
            ],
            Type::List(Box::new(Type::Int)),
        )),
        (Type::KVAllocator, "swap_out") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
            ],
            Type::Int,
        )),
        (Type::KVAllocator, "swap_in") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
            ],
            Type::List(Box::new(Type::Int)),
        )),
        (Type::KVAllocator, "is_swapped") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
            ],
            Type::Bool,
        )),
        (Type::KVAllocator, "cache_prefix") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
                ("token_ids".to_string(), Type::List(Box::new(Type::Int))),
            ],
            Type::Int,
        )),
        (Type::KVAllocator, "match_prefix") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("token_ids".to_string(), Type::List(Box::new(Type::Int))),
            ],
            Type::Int,
        )),
        (Type::KVAllocator, "attach_prefix") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::KVAllocator),
                ("seq_id".to_string(), Type::Int),
                ("token_ids".to_string(), Type::List(Box::new(Type::Int))),
            ],
            Type::Int,
        )),
        (
            Type::KVAllocator,
            "evict_lru" | "free_pages" | "used_pages" | "total_pages" | "bytes_used"
            | "quota_bytes",
        ) => Some(Signature::new(
            vec![("self".to_string(), Type::KVAllocator)],
            Type::Int,
        )),
        (Type::KVAllocator, "utilization") => Some(Signature::new(
            vec![("self".to_string(), Type::KVAllocator)],
            Type::Float,
        )),
        (Type::KVAllocator, "stats") => Some(Signature::new(
            vec![("self".to_string(), Type::KVAllocator)],
            Type::Dict(Box::new(Type::String), Box::new(Type::Int)),
        )),
        // ── Wave 4 P1: General Tensor MemoryPool methods ──
        (Type::MemoryPool, "alloc" | "zeros") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::MemoryPool),
                ("shape".to_string(), Type::List(Box::new(Type::Int))),
                (
                    "dtype".to_string(),
                    Type::Union(vec![Type::String, Type::Nil]),
                ),
            ],
            2,
            Type::any_tensor(),
        )),
        (Type::MemoryPool, "full") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::MemoryPool),
                ("shape".to_string(), Type::List(Box::new(Type::Int))),
                (
                    "value".to_string(),
                    Type::Union(vec![Type::Float, Type::Int]),
                ),
                (
                    "dtype".to_string(),
                    Type::Union(vec![Type::String, Type::Nil]),
                ),
            ],
            3,
            Type::any_tensor(),
        )),
        (Type::MemoryPool, "release") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::MemoryPool),
                ("tensor".to_string(), Type::DynTensor),
            ],
            Type::Int,
        )),
        (Type::MemoryPool, "set_quota") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::MemoryPool),
                ("max_bytes".to_string(), Type::Int),
            ],
            Type::Nil,
        )),
        (Type::MemoryPool, "on_watermark") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::MemoryPool),
                (
                    "threshold".to_string(),
                    Type::Union(vec![Type::Float, Type::Int]),
                ),
                ("callback".to_string(), forall_var("F")),
            ],
            Type::Nil,
        )),
        (Type::MemoryPool, "clear_watermarks") => Some(Signature::new(
            vec![("self".to_string(), Type::MemoryPool)],
            Type::Nil,
        )),
        (Type::MemoryPool, "trim" | "active_bytes" | "cached_bytes" | "max_bytes") => Some(
            Signature::new(vec![("self".to_string(), Type::MemoryPool)], Type::Int),
        ),
        (Type::MemoryPool, "utilization") => Some(Signature::new(
            vec![("self".to_string(), Type::MemoryPool)],
            Type::Float,
        )),
        (Type::MemoryPool, "stats") => Some(Signature::new(
            vec![("self".to_string(), Type::MemoryPool)],
            Type::Dict(Box::new(Type::String), Box::new(Type::Int)),
        )),
        // ── P4-4: Distributed ProcessGroup collective methods ──
        (Type::ProcessGroup, "rank" | "world_size") => Some(Signature::new(
            vec![("self".to_string(), Type::ProcessGroup)],
            Type::Int,
        )),
        (Type::ProcessGroup, "backend") => Some(Signature::new(
            vec![("self".to_string(), Type::ProcessGroup)],
            Type::String,
        )),
        (Type::ProcessGroup, "ranks") => Some(Signature::new(
            vec![("self".to_string(), Type::ProcessGroup)],
            Type::List(Box::new(Type::ProcessGroup)),
        )),
        (Type::ProcessGroup, "all_reduce" | "reduce_scatter") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::ProcessGroup),
                ("tensor".to_string(), Type::DynTensor),
                ("op".to_string(), Type::Union(vec![Type::String, Type::Nil])),
            ],
            2,
            Type::any_tensor(),
        )),
        (Type::ProcessGroup, "all_reduce_async") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::ProcessGroup),
                ("tensor".to_string(), Type::DynTensor),
                ("op".to_string(), Type::Union(vec![Type::String, Type::Nil])),
            ],
            2,
            Type::TaskHandle(Box::new(Type::any_tensor())),
        )),
        (Type::ProcessGroup, "send") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::ProcessGroup),
                ("tensor".to_string(), Type::DynTensor),
                ("dst_rank".to_string(), Type::Int),
            ],
            Type::Nil,
        )),
        (Type::ProcessGroup, "recv") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::ProcessGroup),
                ("src_rank".to_string(), Type::Int),
            ],
            Type::any_tensor(),
        )),
        (Type::ProcessGroup, "split") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::ProcessGroup),
                ("color".to_string(), Type::Int),
                ("key".to_string(), Type::Union(vec![Type::Int, Type::Nil])),
            ],
            2,
            Type::ProcessGroup,
        )),
        (Type::ProcessGroup, "all_gather") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::ProcessGroup),
                ("tensor".to_string(), Type::DynTensor),
            ],
            Type::any_tensor(),
        )),
        (Type::ProcessGroup, "broadcast") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::ProcessGroup),
                ("tensor".to_string(), Type::DynTensor),
                ("root".to_string(), Type::Int),
            ],
            Type::any_tensor(),
        )),
        (Type::ProcessGroup, "barrier") => Some(Signature::new(
            vec![("self".to_string(), Type::ProcessGroup)],
            Type::Nil,
        )),
        (Type::ProcessGroup, "stats") => Some(Signature::new(
            vec![("self".to_string(), Type::ProcessGroup)],
            Type::Dict(Box::new(Type::String), Box::new(Type::Int)),
        )),
        // ── P4-4: TraceProfiler nanosecond span recorder methods ──
        (Type::TraceProfiler, "start" | "stop" | "clear") => Some(Signature::new(
            vec![("self".to_string(), Type::TraceProfiler)],
            Type::Nil,
        )),
        (Type::TraceProfiler, "is_active") => Some(Signature::new(
            vec![("self".to_string(), Type::TraceProfiler)],
            Type::Bool,
        )),
        (Type::TraceProfiler, "now_ns") => Some(Signature::new(
            vec![("self".to_string(), Type::TraceProfiler)],
            Type::Int,
        )),
        (Type::TraceProfiler, "record") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::TraceProfiler),
                ("cat".to_string(), Type::String),
                ("name".to_string(), Type::String),
                ("start_ns".to_string(), Type::Int),
                ("dur_ns".to_string(), Type::Int),
                (
                    "args".to_string(),
                    Type::ForAll(
                        vec![TypeVarId::Rigid("V".to_string())],
                        Box::new(Type::Union(vec![
                            Type::Dict(
                                Box::new(Type::String),
                                Box::new(Type::TypeVar(TypeVarId::Rigid("V".to_string()))),
                            ),
                            Type::Nil,
                        ])),
                    ),
                ),
            ],
            5,
            Type::Nil,
        )),
        (Type::TraceProfiler, "events") => Some(Signature::new(
            vec![("self".to_string(), Type::TraceProfiler)],
            profiler_events_type(),
        )),
        (Type::TraceProfiler, "summary") => Some(Signature::new(
            vec![("self".to_string(), Type::TraceProfiler)],
            profiler_summary_type(),
        )),
        (Type::TraceProfiler, "to_chrome_json") => Some(Signature::new(
            vec![("self".to_string(), Type::TraceProfiler)],
            Type::String,
        )),
        // ── v0.112.0 (G6): First-class sandboxed CheckedPath capability methods ──
        (
            Type::CheckedPath,
            "as_str" | "to_str" | "basename" | "dirname" | "extname" | "read_text",
        ) => Some(Signature::new(
            vec![("self".to_string(), Type::CheckedPath)],
            Type::String,
        )),
        (Type::CheckedPath, "join") => Some(Signature::variadic(
            vec![
                ("self".to_string(), Type::CheckedPath),
                ("segment".to_string(), Type::String),
            ],
            Type::CheckedPath,
        )),
        (Type::CheckedPath, "exists" | "is_file" | "is_dir") => Some(Signature::new(
            vec![("self".to_string(), Type::CheckedPath)],
            Type::Bool,
        )),
        (Type::CheckedPath, "size") => Some(Signature::new(
            vec![("self".to_string(), Type::CheckedPath)],
            Type::Float,
        )),
        (Type::CheckedPath, "list") => Some(Signature::new(
            vec![("self".to_string(), Type::CheckedPath)],
            Type::List(Box::new(Type::String)),
        )),
        (Type::CheckedPath, "mkdir" | "mkdir_all" | "remove" | "remove_all" | "touch") => Some(
            Signature::new(vec![("self".to_string(), Type::CheckedPath)], Type::Nil),
        ),
        (Type::CheckedPath, "write_text" | "append_text") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::CheckedPath),
                ("content".to_string(), Type::String),
            ],
            Type::Nil,
        )),
        (Type::CheckedPath, "read_bytes") => Some(Signature::new(
            vec![("self".to_string(), Type::CheckedPath)],
            Type::Bytes,
        )),
        (Type::CheckedPath, "read_bytes_range") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::CheckedPath),
                ("offset".to_string(), Type::Int),
                ("len".to_string(), Type::Int),
            ],
            Type::Bytes,
        )),
        (Type::CheckedPath, "write_bytes") => Some(Signature::new(
            vec![
                ("self".to_string(), Type::CheckedPath),
                ("data".to_string(), Type::Bytes),
            ],
            Type::Nil,
        )),
        (Type::Tensor { .. }, "shape") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::List(Box::new(Type::Int)),
        )),
        (
            Type::Tensor { .. },
            "ndim" | "rank" | "numel" | "nbytes" | "byte_len" | "storage_id" | "len",
        ) => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Int,
        )),
        (Type::Tensor { .. }, "dtype" | "device") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::String,
        )),
        (Type::Tensor { .. }, "is_contiguous" | "requires_grad" | "is_vram_resident") => Some(
            Signature::new(vec![("self".to_string(), receiver.clone())], Type::Bool),
        ),
        (
            Type::Tensor { .. },
            "contiguous" | "abs" | "sqrt" | "exp" | "ln" | "log" | "sin" | "cos" | "relu" | "gelu"
            | "silu" | "tanh" | "sigmoid" | "softmax" | "log_softmax",
        ) => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            receiver.clone(),
        )),
        (Type::Tensor { .. }, "with_grad") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), receiver.clone()),
                ("enabled".to_string(), Type::Bool),
            ],
            1,
            receiver.clone(),
        )),
        (Type::Tensor { .. }, "rms_norm" | "layer_norm") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), receiver.clone()),
                ("eps".to_string(), Type::Union(vec![Type::Int, Type::Float])),
            ],
            1,
            receiver.clone(),
        )),
        (Type::Tensor { .. }, "rope") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), receiver.clone()),
                ("pos_offset".to_string(), Type::Int),
                (
                    "theta".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
            ],
            1,
            receiver.clone(),
        )),
        (Type::Tensor { .. }, "index_select") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("axis".to_string(), Type::Int),
                (
                    "indices".to_string(),
                    Type::Union(vec![Type::List(Box::new(Type::Int)), Type::DynTensor]),
                ),
            ],
            Type::any_tensor(),
        )),
        (Type::Tensor { dtype, .. }, "sum" | "max" | "min" | "item") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            (**dtype).clone(),
        )),
        (Type::Tensor { dtype, .. }, "mean") => {
            let ret = match (**dtype).as_dtype() {
                Some(dt) if dt.is_float() => Type::from_dtype(dt),
                _ => Type::Float,
            };
            Some(Signature::new(
                vec![("self".to_string(), receiver.clone())],
                ret,
            ))
        }
        (Type::Tensor { dtype, shape, .. }, "to_list") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            crate::typeck::rules::tensor::to_list_type(dtype, shape),
        )),
        (Type::Tensor { .. }, "to_bytes") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Bytes,
        )),
        (Type::Tensor { .. }, "to_utf8") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::String,
        )),
        (Type::Tensor { .. }, "reshape") => Some(Signature::variadic(
            vec![
                ("self".to_string(), receiver.clone()),
                (
                    "shape".to_string(),
                    Type::Union(vec![Type::Int, Type::List(Box::new(Type::Int))]),
                ),
            ],
            Type::any_tensor(),
        )),
        (Type::Tensor { .. }, "transpose") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), receiver.clone()),
                (
                    "dim0".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
                (
                    "dim1".to_string(),
                    Type::Union(vec![Type::Int, Type::Float]),
                ),
            ],
            1,
            Type::any_tensor(),
        )),
        (Type::Tensor { .. }, "to" | "to_dtype" | "to_device") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), receiver.clone()),
                ("target".to_string(), Type::String),
                ("second".to_string(), Type::String),
            ],
            2,
            Type::any_tensor(),
        )),
        (Type::Tensor { .. }, "into_dyn") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::DynTensor,
        )),
        (Type::DynTensor, "shape") => Some(Signature::new(
            vec![("self".to_string(), Type::DynTensor)],
            Type::List(Box::new(Type::Int)),
        )),
        (
            Type::DynTensor,
            "ndim" | "rank" | "numel" | "nbytes" | "byte_len" | "storage_id" | "len",
        ) => Some(Signature::new(
            vec![("self".to_string(), Type::DynTensor)],
            Type::Int,
        )),
        (Type::DynTensor, "dtype" | "device") => Some(Signature::new(
            vec![("self".to_string(), Type::DynTensor)],
            Type::String,
        )),
        (Type::DynTensor, "is_contiguous" | "requires_grad" | "is_vram_resident") => Some(
            Signature::new(vec![("self".to_string(), Type::DynTensor)], Type::Bool),
        ),
        (Type::DynTensor, "contiguous" | "into_dyn") => Some(Signature::new(
            vec![("self".to_string(), Type::DynTensor)],
            Type::DynTensor,
        )),
        (Type::DynTensor, "with_grad") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::DynTensor),
                ("enabled".to_string(), Type::Bool),
            ],
            1,
            Type::DynTensor,
        )),
        (Type::DynTensor, "item") => Some(Signature::new(
            vec![("self".to_string(), Type::DynTensor)],
            Type::Float,
        )),
        (Type::DynTensor, "to_list") => Some(Signature::new(
            vec![("self".to_string(), Type::DynTensor)],
            Type::ForAll(
                vec![TypeVarId::Rigid("T".to_string())],
                Box::new(Type::List(Box::new(Type::TypeVar(TypeVarId::Rigid(
                    "T".to_string(),
                ))))),
            ),
        )),
        (Type::DynTensor, "to_bytes") => Some(Signature::new(
            vec![("self".to_string(), Type::DynTensor)],
            Type::Bytes,
        )),
        (Type::DynTensor, "to_utf8") => Some(Signature::new(
            vec![("self".to_string(), Type::DynTensor)],
            Type::String,
        )),
        (Type::DynTensor, "to" | "to_dtype" | "to_device") => Some(Signature::with_min_arity(
            vec![
                ("self".to_string(), Type::DynTensor),
                ("target".to_string(), Type::String),
                ("second".to_string(), Type::String),
            ],
            2,
            Type::DynTensor,
        )),
        (Type::Tensor { .. }, "fill_" | "add_" | "mul_") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("rhs".to_string(), forall_var("R")),
            ],
            receiver.clone(),
        )),
        // ── 数值标量接收者（Int / Float / Scalar<dtype>）──────
        //
        // 事实来源：运行期 runtime/builtins/numeric.rs 的方法分派只有一条路径，
        // 除类型转换外全部转交 math.*（runtime/builtins/math.rs）。按 math.rs 的
        // 三族结果形态登记：保留数值类型族 / 浮点结果族 / 双参浮点族。
        (
            Type::Int | Type::Float | Type::Scalar(_),
            "abs" | "sign" | "floor" | "ceil" | "round" | "trunc",
        ) => Some(numeric_preserve_signature(receiver)),
        (
            Type::Int | Type::Float | Type::Scalar(_),
            "fract" | "sqrt" | "cbrt" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh"
            | "cosh" | "tanh" | "exp" | "log" | "log2" | "log10" | "log1p",
        ) => Some(numeric_float_signature(receiver)),
        (Type::Int | Type::Float | Type::Scalar(_), "pow" | "hypot" | "atan2") => {
            Some(numeric_binary_signature(receiver))
        }
        (Type::Int | Type::Float | Type::Scalar(_), "is_nan" | "is_inf" | "is_finite") => Some(
            Signature::new(vec![("self".to_string(), receiver.clone())], Type::Bool),
        ),
        (Type::Int | Type::Float | Type::Scalar(_), "dtype") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::String,
        )),
        (Type::Int | Type::Float | Type::Scalar(_), "to_float") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Float,
        )),
        (Type::Int | Type::Float | Type::Scalar(_), "to_int") => Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            Type::Int,
        )),
        // 目标 dtype 由实参决定：无静态目标时与 HM 同口径取闭数值标量并集。
        (Type::Int | Type::Float | Type::Scalar(_), "to_dtype" | "to") => Some(Signature::new(
            vec![
                ("self".to_string(), receiver.clone()),
                ("target".to_string(), Type::String),
            ],
            crate::typeck::rules::numeric::dtype_method_result(None),
        )),
        _ => None,
    }
}

/// 数值接收者上保留数值类型族（abs/sign/floor/ceil/round/trunc）的签名。
///
/// 事实来源 math.rs 的 unary_preserve：Int 在 i64 域上算并保持 Int，Float 保持
/// Float，低位宽 Scalar 保持自身 dtype。
fn numeric_preserve_signature(receiver: &Type) -> Signature {
    Signature::new(
        vec![("self".to_string(), receiver.clone())],
        receiver.clone(),
    )
}

/// 数值接收者上浮点结果族（fract/sqrt/cbrt/三角函数/指数对数）的签名。
///
/// 事实来源 math.rs 的 unary_float：Int/Float 输入结果都是 Float；浮点 dtype 的
/// 低位宽 Scalar 保持自身 dtype，整数 dtype 的 Scalar 升级为 Float。
fn numeric_float_signature(receiver: &Type) -> Signature {
    let ret = match receiver {
        Type::Scalar(dtype) if dtype.is_float() => receiver.clone(),
        _ => Type::Float,
    };
    Signature::new(vec![("self".to_string(), receiver.clone())], ret)
}

/// 数值接收者上双参浮点族（pow/hypot/atan2）的签名。
///
/// 事实来源 math.rs 的 binary_float：Int/Float 结果 Float；只有「两个同 dtype 浮点
/// Scalar」才保持 Scalar，本表只有接收者信息，因此浮点 Scalar 接收者回落 any。
fn numeric_binary_signature(receiver: &Type) -> Signature {
    let ret = match receiver {
        Type::Scalar(dtype) if dtype.is_float() => Type::Any,
        _ => Type::Float,
    };
    Signature::new(
        vec![
            ("self".to_string(), receiver.clone()),
            (
                "other".to_string(),
                Type::Union(vec![Type::Int, Type::Float]),
            ),
        ],
        ret,
    )
}

fn method_signature_via_type(receiver: &Type, method: &str) -> Option<Signature> {
    let ret = method_return_type(receiver, method);
    // v0.75.91: top type (Any) 与 escape hatch (Unknown) 都不算「已知签名」，
    // 都应 None —— 调用方走 fallback 路径（unknown_method_returns_none 测试）
    if matches!(ret, Type::Any) || matches!(ret, Type::Unknown) {
        None
    } else {
        Some(Signature::new(
            vec![("self".to_string(), receiver.clone())],
            ret,
        ))
    }
}

///  Return the result type of a method call. Mirrors the dispatch
///  tables above. Returns `Type::Unknown` for unknown combinations so
///  callers can fall back gracefully.
pub fn method_return_type(receiver: &Type, method: &str) -> Type {
    if let Some(sig) = method_signature_builtin(receiver, method) {
        return sig.return_type;
    }
    method_return_type_fallback(receiver, method)
}

fn method_return_type_fallback(receiver: &Type, method: &str) -> Type {
    if let Type::Union(_) = receiver {
        return Type::Unknown;
    }
    if method == "len" {
        return Type::Int;
    }
    Type::Unknown
}
