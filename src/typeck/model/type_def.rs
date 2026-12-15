//! Type 的算法：构造、显示、hint 解析、兼容性与子类型。

use super::effect_row::effect_row_subsumes;
use crate::common::types::{DeviceType, DimOp, EffectRow, ShapeType, Type, TypeVarId};

impl Type {
    /// Convert a `DType` into its canonical `Type` representation (`I64 -> Type::Int`, `F64 -> Type::Float`, `Bool -> Type::Bool`, others `Type::Scalar(dt)`).
    pub fn from_dtype(dt: crate::common::DType) -> Type {
        match dt {
            crate::common::DType::I64 => Type::Int,
            crate::common::DType::F64 => Type::Float,
            crate::common::DType::Bool => Type::Bool,
            other => Type::Scalar(other),
        }
    }

    /// Extract the concrete `DType` if this type is `Type::Int`, `Type::Float`, `Type::Bool`, or `Type::Scalar(dt)`.
    pub fn as_dtype(&self) -> Option<crate::common::DType> {
        match self {
            Type::Int => Some(crate::common::DType::I64),
            Type::Float => Some(crate::common::DType::F64),
            Type::Bool => Some(crate::common::DType::Bool),
            Type::Scalar(dt) => Some(*dt),
            _ => None,
        }
    }

    /// Construct an unconstrained `Type::Tensor` (used for bare `tensor` annotations and fallback signatures).
    pub fn any_tensor() -> Type {
        Type::Tensor {
            dtype: Box::new(Type::Any),
            shape: ShapeType::Unranked(None),
            device: DeviceType::Any,
        }
    }

    /// Build a curried `Arrow` type for a parameter slice, using empty `Tuple([])`
    /// as the unit domain when `param_types` is empty so 0-arg callables remain
    /// `Type::Arrow` values rather than bare return types.
    pub(crate) fn curried_arrow(param_types: &[Type], ret: Type, row: &EffectRow) -> Type {
        if param_types.is_empty() {
            return Type::Arrow(
                Box::new(Type::Tuple(Vec::new())),
                Box::new(ret),
                row.clone(),
            );
        }
        let mut ty = ret;
        for param_ty in param_types.iter().rev() {
            ty = Type::Arrow(Box::new(param_ty.clone()), Box::new(ty), row.clone());
        }
        ty
    }

    /// 返回类型的字符串表示。v0.x 起支持泛型：`list<number>` / `dict<string, any>` / `result<T, E>`
    pub fn name(&self) -> String {
        match self {
            Type::String => "string".to_string(),
            Type::Bytes => "bytes".to_string(),
            Type::Char => "char".to_string(),
            // v0.38: Int and Float distinct.
            Type::Int => "int".to_string(),
            Type::Float => "float".to_string(),
            Type::Bool => "bool".to_string(),
            Type::Nil => "nil".to_string(),
            Type::Any => "any".to_string(),
            Type::Unknown => "unknown".to_string(),
            Type::Error => "<error>".to_string(),
            Type::BuiltinModule(name) => format!("module<{name}>"),
            Type::List(elem) => format!("list<{}>", elem.name()),
            Type::Dict(k, v) => format!("dict<{}, {}>", k.name(), v.name()),
            Type::Task => "task".to_string(),
            Type::Closure => "closure".to_string(),
            Type::Builtin => "builtin".to_string(),
            Type::RandomModule => "random".to_string(),
            Type::Result_(ok, err) => format!("result<{}, {}>", ok.name(), err.name()),
            Type::CastError => "CastError".to_string(),
            // v0.83: Tuple 类型
            Type::Tuple(types) => {
                let parts: Vec<String> = types.iter().map(|t| t.name()).collect();
                format!("({})", parts.join(", "))
            }
            Type::Trait { name, generics } => {
                if generics.is_empty() {
                    name.clone()
                } else {
                    format!(
                        "{}<{}>",
                        name,
                        generics
                            .iter()
                            .map(|g| g.name())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            Type::Concrete { name, generics, .. } => {
                if generics.is_empty() {
                    name.clone()
                } else {
                    format!(
                        "{}<{}>",
                        name,
                        generics
                            .iter()
                            .map(|g| g.name())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            Type::TraitObject {
                trait_name,
                generics,
            } => {
                if generics.is_empty() {
                    format!("dyn {}", trait_name)
                } else {
                    format!(
                        "dyn {}<{}>",
                        trait_name,
                        generics
                            .iter()
                            .map(|t| t.name())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            Type::Compose => "compose".to_string(),
            Type::Partial => "partial".to_string(),
            Type::Atom => "atom".to_string(),
            Type::Macro => "macro".to_string(),
            Type::TypeVar(id) => format!("'{}", id),
            // v0.75.17: 泛型量化显示为 "forall<'a, 'b>. τ"（let-generalization 产物）
            Type::ForAll(vars, inner) => {
                let names: Vec<String> = vars.iter().map(|v| format!("'{}", v)).collect();
                format!("forall<{}>. {}", names.join(", "), inner.name())
            }
            // v0.80: 函数类型带 effect row —— `fn (T) -> U ! {Ai, Fs}` 形式。
            Type::Arrow(input, output, row) => {
                let row_str = row.to_string();
                let arg_str = if matches!(&**input, Type::Tuple(elems) if elems.is_empty()) {
                    String::new()
                } else {
                    input.name()
                };
                if row_str == "pure" {
                    format!("fn ({arg_str}) -> {}", output.name())
                } else {
                    format!("fn ({arg_str}) -> {} ! {{ {} }}", output.name(), row_str)
                }
            }
            // v0.13: Union 类型显示为 "T1 | T2 | T3"
            Type::Union(members) => {
                if members.is_empty() {
                    return "any".to_string();
                }
                let parts: Vec<String> = members.iter().map(|m| m.name()).collect();
                parts.join(" | ")
            }
            Type::Cons(h, t) => format!("cons<{}, {}>", h.name(), t.name()),
            Type::Channel(t) => format!("channel<{}>", t.name()),
            Type::TaskHandle(t) => format!("task_handle<{}>", t.name()),
            Type::Context => "context".to_string(),
            Type::TcpListener => "tcp_listener".to_string(),
            Type::TcpStream => "tcp_stream".to_string(),
            Type::TlsListener => "tls_listener".to_string(),
            Type::TlsStream => "tls_stream".to_string(),
            Type::ComputeDag => "compute_dag".to_string(),
            Type::KVAllocator => "kv_allocator".to_string(),
            Type::MemoryPool => "memory_pool".to_string(),
            Type::ProcessGroup => "process_group".to_string(),
            Type::TraceProfiler => "trace_profiler".to_string(),
            Type::CheckedPath => "checked_path".to_string(),
            Type::ConstInt(n) => n.to_string(),
            Type::Device(dev) => dev.to_string(),
            Type::DynTensor => "DynTensor".to_string(),
            Type::GpuKernel(params) => match params {
                Some(ps) => {
                    let parts: Vec<&str> = ps.iter().map(|p| p.canonical_name()).collect();
                    format!("gpu_kernel({})", parts.join(", "))
                }
                None => "gpu_kernel".to_string(),
            },
            Type::Scalar(dt) => dt.canonical_type_name().to_string(),
            Type::Fin(dim) => format!("fin<{dim}>"),
            Type::Tensor {
                dtype,
                shape,
                device,
            } => {
                if matches!(**dtype, Type::Any)
                    && matches!(shape, ShapeType::Unranked(None))
                    && matches!(device, DeviceType::Any)
                {
                    "tensor".to_string()
                } else {
                    format!("Tensor<{}, {}, {}>", dtype.name(), shape, device)
                }
            }
        }
    }

    /// 从用户写的类型 hint 字符串解析
    pub fn from_hint(hint: &str) -> Type {
        if let Some(dt) = crate::common::DType::from_name(hint) {
            return Type::from_dtype(dt);
        }
        if let Ok(dev) = crate::common::Device::parse(hint) {
            return Type::Device(dev);
        }
        match hint {
            "string" => Type::String,
            "bytes" => Type::Bytes,
            "char" => Type::Char,
            "int" => Type::Int,
            "float" => Type::Float,
            "number" => Type::Union(vec![Type::Int, Type::Float]),
            "bool" => Type::Bool,
            "nil" => Type::Nil,
            // v0.50: "any" 应解析为 Union(vec![])（兼容任何类型）
            "any" => Type::Union(vec![]),
            "list" => Type::List(Box::new(Type::Union(vec![]))),
            "dict" => Type::Dict(Box::new(Type::Union(vec![])), Box::new(Type::Union(vec![]))),
            "result" => Type::Result_(Box::new(Type::Union(vec![])), Box::new(Type::Union(vec![]))),
            "casterror" => Type::CastError,
            "channel" => Type::Channel(Box::new(Type::Union(vec![]))),
            "task_handle" | "taskhandle" => Type::TaskHandle(Box::new(Type::Union(vec![]))),
            "context" => Type::Context,
            "tcp_listener" | "tcplistener" => Type::TcpListener,
            "tcp_stream" | "tcpstream" => Type::TcpStream,
            "tls_listener" | "tlslistener" => Type::TlsListener,
            "tls_stream" | "tlsstream" => Type::TlsStream,
            "compute_dag" | "computedag" => Type::ComputeDag,
            "kv_allocator" | "kvallocator" => Type::KVAllocator,
            "memory_pool" | "memorypool" => Type::MemoryPool,
            "process_group" | "processgroup" => Type::ProcessGroup,
            "trace_profiler" | "traceprofiler" => Type::TraceProfiler,
            "checked_path" | "checkedpath" => Type::CheckedPath,
            "gpu_kernel" | "gpukernel" | "kernel" => Type::GpuKernel(None),
            "tensor" | "Tensor" => Type::any_tensor(),
            "DynTensor" | "dyn_tensor" | "dyntensor" => Type::DynTensor,
            "task" => Type::Task,
            "closure" => Type::Closure,
            // v0.x: list<T> 泛型语法
            s if s.starts_with("list<") && s.ends_with('>') => {
                let inner = &s[5..s.len() - 1];
                Type::List(Box::new(Type::from_hint(inner.trim())))
            }
            s if s.starts_with("channel<") && s.ends_with('>') => {
                let inner = &s[8..s.len() - 1];
                Type::Channel(Box::new(Type::from_hint(inner.trim())))
            }
            s if s.starts_with("task_handle<") && s.ends_with('>') => {
                let inner = &s[12..s.len() - 1];
                Type::TaskHandle(Box::new(Type::from_hint(inner.trim())))
            }
            // v0.x: dict<K, V> 泛型语法（顶层 split，保留嵌套）
            s if s.starts_with("dict<") && s.ends_with('>') => {
                let inner = &s[5..s.len() - 1];
                match split_top_level_comma(inner) {
                    Some((k_str, v_str)) => Type::Dict(
                        Box::new(Type::from_hint(k_str.trim())),
                        Box::new(Type::from_hint(v_str.trim())),
                    ),
                    None => {
                        Type::Dict(Box::new(Type::Union(vec![])), Box::new(Type::Union(vec![])))
                    }
                }
            }
            s if s.starts_with("result<") && s.ends_with('>') => {
                let inner = &s[7..s.len() - 1];
                match split_top_level_comma(inner) {
                    Some((ok_str, err_str)) => Type::Result_(
                        Box::new(Type::from_hint(ok_str.trim())),
                        Box::new(Type::from_hint(err_str.trim())),
                    ),
                    None => Type::Result_(
                        Box::new(Type::from_hint(inner.trim())),
                        Box::new(Type::String),
                    ),
                }
            }
            // v0.x: string<char> 单字符
            "string<char>" => Type::Char,
            // v0.08: dyn: 前缀 → Trait 类型
            // v0.09: dyn:Foo<number> → Trait { name: "Foo", generics: [Number] }
            // v0.10: 泛型嵌套如 Boxed<number> → Type::Trait { name: "Boxed", generics: [Number] }
            s if s.starts_with("dyn:") => {
                let rest = &s[4..];
                if let Some(lt) = rest.find('<') {
                    let name = rest[..lt].to_string();
                    let generics_str = &rest[lt + 1..rest.len() - 1];
                    let generics: Vec<Type> = if generics_str.is_empty() {
                        vec![]
                    } else {
                        generics_str
                            .split(',')
                            .map(|s| Type::from_hint(s.trim()))
                            .collect()
                    };
                    Type::Trait { name, generics }
                } else {
                    Type::Trait {
                        name: rest.to_string(),
                        generics: vec![],
                    }
                }
            }
            // v0.10 修复: 嵌套泛型 `Foo<Bar<number>>` 解析为 Type::Trait
            s if s.contains('<') && s.ends_with('>') => {
                if let Some(lt) = s.find('<') {
                    let name = s[..lt].to_string();
                    let generics_str = &s[lt + 1..s.len() - 1];
                    let generics: Vec<Type> = if generics_str.is_empty() {
                        vec![]
                    } else {
                        generics_str
                            .split(',')
                            .map(|s| Type::from_hint(s.trim()))
                            .collect()
                    };
                    Type::Trait { name, generics }
                } else {
                    Type::Union(vec![])
                }
            }
            _ => Type::Trait {
                name: hint.to_string(),
                generics: vec![],
            },
        }
    }

    /// v0.12: 判断类型名是否是合法 builtin / 已知类型
    pub fn is_builtin_type_name(name: &str) -> bool {
        matches!(
            name,
            "string"
                | "bytes"
                | "char"
                | "int"
                | "i4"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "float"
                | "f16"
                | "bf16"
                | "fp8"
                | "f32"
                | "f64"
                | "number"
                | "bool"
                | "nil"
                | "list"
                | "dict"
                | "channel"
                | "task_handle"
                | "taskhandle"
                | "context"
                | "tensor"
                | "Tensor"
                | "DynTensor"
                | "dyn_tensor"
                | "cpu"
                | "cuda"
                | "metal"
                | "vulkan"
                | "task"
                | "closure"
                | "result"
                | "CastError"
                | "casterror"
                | "any"
        )
    }

    /// Type compatibility predicate (symmetric across compatible types; numeric coercion allowed).
    pub fn compatible_with(&self, expected: &Type) -> bool {
        if matches!(self, Type::Error) || matches!(expected, Type::Error) {
            return true;
        }
        // Fail-closed sentinel: Unknown must never silently pass type compatibility.
        if matches!(self, Type::Unknown) || matches!(expected, Type::Unknown) {
            return false;
        }
        if matches!(self, Type::Any) || matches!(expected, Type::Any) {
            return true;
        }
        if matches!(self, Type::TypeVar(TypeVarId::Meta(_)))
            || matches!(expected, Type::TypeVar(TypeVarId::Meta(_)))
        {
            return true;
        }
        // Empty Union represents top element placeholder (`any`).
        if let Type::Union(members) = expected {
            if members.is_empty() {
                return true;
            }
            if matches!(self, Type::Scalar(_))
                && members.contains(&Type::Int)
                && members.contains(&Type::Float)
            {
                return true;
            }
            return members.iter().any(|m| self.compatible_with(m));
        }
        if let Type::Union(members) = self {
            if members.is_empty() {
                return true;
            }
            if matches!(expected, Type::Scalar(_))
                && members.contains(&Type::Int)
                && members.contains(&Type::Float)
            {
                return true;
            }
            return members.iter().all(|m| m.compatible_with(expected));
        }
        if let (Type::ForAll(left_vars, left_inner), Type::ForAll(right_vars, right_inner)) =
            (self, expected)
        {
            return left_vars == right_vars && left_inner.compatible_with(right_inner);
        }
        if let Type::ForAll(_, _) = self {
            return false;
        }
        if let Type::ForAll(vars, inner) = expected {
            let skolemized = skolemize_forall(vars, inner, self);
            return self.compatible_with(&skolemized);
        }
        if let (Type::TypeVar(TypeVarId::Rigid(a)), Type::TypeVar(TypeVarId::Rigid(b))) =
            (self, expected)
        {
            return a == b;
        }
        if matches!(self, Type::TypeVar(TypeVarId::Rigid(_)))
            || matches!(expected, Type::TypeVar(TypeVarId::Rigid(_)))
        {
            return false;
        }
        if let (Type::Fin(left), Type::Fin(right)) = (self, expected) {
            return crate::common::omega::dims_equiv(left, right)
                || fin_bound_le(left, right)
                || fin_bound_le(right, left);
        }
        if let (
            Type::Tensor {
                dtype: d1,
                shape: s1,
                device: dev1,
            },
            Type::Tensor {
                dtype: d2,
                shape: s2,
                device: dev2,
            },
        ) = (self, expected)
        {
            let dtype_ok = (d1.subtype_of(d2) && d2.subtype_of(d1))
                || matches!(**d1, Type::Any | Type::TypeVar(TypeVarId::Meta(_)))
                || matches!(**d2, Type::Any | Type::TypeVar(TypeVarId::Meta(_)));
            return dtype_ok && s1.compatible_with(s2) && dev1.compatible_with(dev2);
        }
        // v0.13: Result<T1, E1> 兼容 Result<T2, E2> 当 T1 兼容 T2 且 E1 兼容 E2
        if let (Type::Result_(t1, e1), Type::Result_(t2, e2)) = (self, expected) {
            return t1.compatible_with(t2) && e1.compatible_with(e2);
        }
        // v0.83: Tuple 元素逐一兼容
        if let (Type::Tuple(a), Type::Tuple(b)) = (self, expected) {
            if a.len() != b.len() {
                return false;
            }
            for (ta, tb) in a.iter().zip(b.iter()) {
                if !ta.compatible_with(tb) {
                    return false;
                }
            }
            return true;
        }
        // v0.x: List<T1> 兼容 List<T2> 当 T1 兼容 T2
        if let (Type::List(a), Type::List(b)) = (self, expected) {
            return a.compatible_with(b);
        }
        if let (Type::Channel(a), Type::Channel(b)) = (self, expected) {
            return a.compatible_with(b);
        }
        if let (Type::TaskHandle(a), Type::TaskHandle(b)) = (self, expected) {
            return a.compatible_with(b);
        }
        // v0.x: Dict<K1, V1> 兼容 Dict<K2, V2> 当 K 兼容且 V 兼容
        if let (Type::Dict(k1, v1), Type::Dict(k2, v2)) = (self, expected) {
            return k1.compatible_with(k2) && v1.compatible_with(v2);
        }
        if matches!(self, Type::Nil) && matches!(expected, Type::Nil) {
            return true;
        }
        if matches!(self, Type::Nil) || matches!(expected, Type::Nil) {
            return false;
        }
        if let (
            Type::Concrete {
                name: a,
                generics: ga,
                ..
            },
            Type::Concrete {
                name: b,
                generics: gb,
                ..
            },
        ) = (self, expected)
        {
            if a != b || ga.len() != gb.len() {
                return false;
            }
            return ga.iter().zip(gb.iter()).all(|(x, y)| x.compatible_with(y));
        }
        if let (
            Type::Trait {
                name: a,
                generics: ga,
            },
            Type::Trait {
                name: b,
                generics: gb,
            },
        ) = (self, expected)
        {
            if a != b || ga.len() != gb.len() {
                return false;
            }
            for (x, y) in ga.iter().zip(gb.iter()) {
                if !x.compatible_with(y) {
                    return false;
                }
            }
            return true;
        }
        if let (Type::Arrow(i1, o1, r1), Type::Arrow(i2, o2, r2)) = (self, expected) {
            return i1.compatible_with(i2)
                && o1.compatible_with(o2)
                && (effect_row_subsumes(r1, r2) || effect_row_subsumes(r2, r1));
        }
        if (matches!(self, Type::Int) && matches!(expected, Type::Float))
            || (matches!(self, Type::Float) && matches!(expected, Type::Int))
        {
            return true;
        }
        if let (Type::Cons(h1, t1), Type::Cons(h2, t2)) = (self, expected) {
            return h1.compatible_with(h2) && t1.compatible_with(t2);
        }
        if let (Type::TraitObject { .. }, Type::TraitObject { .. }) = (self, expected) {
            return true;
        }
        if let (Type::GpuKernel(a), Type::GpuKernel(b)) = (self, expected) {
            return match (a, b) {
                (None, _) | (_, None) => true,
                (Some(pa), Some(pb)) => pa == pb,
            };
        }
        self == expected
    }

    /// Asymmetric subtyping `self <: super_ty` (strict: `Int <: Float`, not `Float <: Int`).
    pub fn subtype_of(&self, super_ty: &Type) -> bool {
        if matches!(self, Type::Error) || matches!(super_ty, Type::Error) {
            return true;
        }
        // Fail-closed sentinel: Unknown never participates in subtyping.
        if matches!(self, Type::Unknown) || matches!(super_ty, Type::Unknown) {
            return false;
        }
        if matches!(self, Type::Any) || matches!(super_ty, Type::Any) {
            return true;
        }
        if matches!(self, Type::TypeVar(TypeVarId::Meta(_)))
            || matches!(super_ty, Type::TypeVar(TypeVarId::Meta(_)))
        {
            return true;
        }
        if let (Type::ForAll(left_vars, left_inner), Type::ForAll(right_vars, right_inner)) =
            (self, super_ty)
        {
            return left_vars == right_vars && left_inner.subtype_of(right_inner);
        }
        if let Type::ForAll(_, _) = self {
            return false;
        }
        if let Type::ForAll(vars, inner) = super_ty {
            let skolemized = skolemize_forall(vars, inner, self);
            return self.subtype_of(&skolemized);
        }
        if let Type::Union(members) = self {
            if members.is_empty() {
                return true;
            }
            return members.iter().all(|m| m.subtype_of(super_ty));
        }
        if let Type::Union(members) = super_ty {
            if members.is_empty() {
                return true;
            }
            if matches!(self, Type::Scalar(_))
                && members.contains(&Type::Int)
                && members.contains(&Type::Float)
            {
                return true;
            }
            return members.iter().any(|m| self.subtype_of(m));
        }
        if let (Type::TypeVar(TypeVarId::Rigid(a)), Type::TypeVar(TypeVarId::Rigid(b))) =
            (self, super_ty)
        {
            return a == b;
        }
        if matches!(self, Type::TypeVar(TypeVarId::Rigid(_)))
            || matches!(super_ty, Type::TypeVar(TypeVarId::Rigid(_)))
        {
            return false;
        }
        if let (Type::Fin(left), Type::Fin(right)) = (self, super_ty) {
            return crate::common::omega::dims_equiv(left, right) || fin_bound_le(left, right);
        }
        if let (
            Type::Tensor {
                dtype: d1,
                shape: s1,
                device: dev1,
            },
            Type::Tensor {
                dtype: d2,
                shape: s2,
                device: dev2,
            },
        ) = (self, super_ty)
        {
            let dtype_ok = (d1.subtype_of(d2) && d2.subtype_of(d1))
                || matches!(**d1, Type::Any | Type::TypeVar(TypeVarId::Meta(_)))
                || matches!(**d2, Type::Any | Type::TypeVar(TypeVarId::Meta(_)));
            return dtype_ok && s1.compatible_with(s2) && dev1.compatible_with(dev2);
        }
        // Existential packing upcast: any `Tensor<D, S, Dev> <: DynTensor`.
        // Downcasting `DynTensor <: Tensor<...>` is strictly forbidden (requires `unpack`).
        if matches!(self, Type::Tensor { .. }) && matches!(super_ty, Type::DynTensor) {
            return true;
        }
        if matches!(self, Type::DynTensor) && matches!(super_ty, Type::DynTensor) {
            return true;
        }
        // Result<T, E> is covariant in both ok (T) and err (E) variants.
        if let (Type::Result_(t1, e1), Type::Result_(t2, e2)) = (self, super_ty) {
            return t1.subtype_of(t2) && e1.subtype_of(e2);
        }
        if let (Type::Tuple(a), Type::Tuple(b)) = (self, super_ty) {
            if a.len() != b.len() {
                return false;
            }
            for (ta, tb) in a.iter().zip(b.iter()) {
                if !ta.subtype_of(tb) {
                    return false;
                }
            }
            return true;
        }
        if let (Type::List(a), Type::List(b)) = (self, super_ty) {
            return a.subtype_of(b);
        }
        // Channel<T> is INVARIANT in T because channels both receive and send values.
        if let (Type::Channel(a), Type::Channel(b)) = (self, super_ty) {
            return a.subtype_of(b) && b.subtype_of(a);
        }
        // TaskHandle<T> is COVARIANT in T because join() only reads the produced result.
        if let (Type::TaskHandle(a), Type::TaskHandle(b)) = (self, super_ty) {
            return a.subtype_of(b);
        }
        if let (Type::Dict(k1, v1), Type::Dict(k2, v2)) = (self, super_ty) {
            return k1.subtype_of(k2) && v1.subtype_of(v2);
        }
        match (self, super_ty) {
            (Type::Nil, Type::Nil) => return true,
            (Type::Nil, _) | (_, Type::Nil) => return false,
            _ => {}
        }
        if let (
            Type::Concrete {
                name: a,
                generics: ga,
                ..
            },
            Type::Concrete {
                name: b,
                generics: gb,
                ..
            },
        ) = (self, super_ty)
        {
            if a != b || ga.len() != gb.len() {
                return false;
            }
            return ga.iter().zip(gb.iter()).all(|(x, y)| x.subtype_of(y));
        }
        if let (Type::Concrete { traits, .. }, Type::Trait { .. }) = (self, super_ty) {
            return traits.iter().any(|t| t.subtype_of(super_ty));
        }
        if let (
            Type::TraitObject {
                trait_name: tn1,
                generics: g1,
            },
            Type::Trait {
                name: n2,
                generics: g2,
            },
        ) = (self, super_ty)
        {
            if tn1 != n2 || g1.len() != g2.len() {
                return false;
            }
            return g1.iter().zip(g2.iter()).all(|(a, b)| a.subtype_of(b));
        }
        if let (
            Type::Trait {
                name: a,
                generics: ga,
            },
            Type::Trait {
                name: b,
                generics: gb,
            },
        ) = (self, super_ty)
        {
            if a != b || ga.len() != gb.len() {
                return false;
            }
            return ga.iter().zip(gb.iter()).all(|(x, y)| x.subtype_of(y));
        }
        // Function subtyping: contravariant parameter, covariant return, subsumed effect row.
        if let (Type::Arrow(i1, o1, r1), Type::Arrow(i2, o2, r2)) = (self, super_ty) {
            return i2.subtype_of(i1) && o1.subtype_of(o2) && effect_row_subsumes(r1, r2);
        }
        // Int widens cleanly to Float; Float does not narrow to Int.
        if matches!(self, Type::Int) && matches!(super_ty, Type::Float) {
            return true;
        }
        if let (Type::Cons(h1, t1), Type::Cons(h2, t2)) = (self, super_ty) {
            return h1.subtype_of(h2) && t1.subtype_of(t2);
        }
        if let (Type::GpuKernel(a), Type::GpuKernel(b)) = (self, super_ty) {
            return match (a, b) {
                (_, None) | (None, _) => true,
                (Some(pa), Some(pb)) => pa == pb,
            };
        }
        self == super_ty
    }
}

fn skolemize_forall(vars: &[TypeVarId], inner: &Type, self_ty: &Type) -> Type {
    use std::collections::{HashMap, HashSet};

    let mut used: HashSet<TypeVarId> = crate::typeck::solver::env::collect_type_vars(self_ty)
        .into_iter()
        .collect();
    used.extend(crate::typeck::solver::env::collect_type_vars(inner));
    let mut mapping = HashMap::new();
    for (index, var) in vars.iter().enumerate() {
        let mut name = format!("$forall{index}");
        while used.contains(&TypeVarId::Rigid(name.clone())) {
            name.push('$');
        }
        let skolem = TypeVarId::Rigid(name);
        used.insert(skolem.clone());
        mapping.insert(var.clone(), skolem);
    }
    crate::typeck::solver::generalize::remap_type_vars(inner, &mapping)
}

/// Prove `left <= right` for `fin<M> -> fin<N>` widening via the shared omega solver.
fn fin_bound_le(
    left: &crate::common::types::DimExpr,
    right: &crate::common::types::DimExpr,
) -> bool {
    let (Some(left), Some(right)) = (
        crate::common::omega::AffineExpr::from_dim(left),
        crate::common::omega::AffineExpr::from_dim(right),
    ) else {
        return false;
    };
    let ctx = crate::common::omega::OmegaContext::new();
    ctx.entails_le(&left, &right) == crate::common::omega::SolveResult::True
}

/// v0.x: 在顶层（不进入嵌套 `<...>`）按 ',' 分割字符串。
/// 返回 `Some((head, tail))`；若找不到顶层 ',' 则 `None`。
/// 例：`"string, list<int>"` → `Some(("string", " list<int>"))`
fn split_top_level_comma(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return Some((&s[..i], &s[i + 1..])),
            _ => {}
        }
    }
    None
}

impl std::fmt::Display for TypeVarId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TypeVarId::Meta(id) => write!(f, "t{id}"),
            TypeVarId::Rigid(name) => write!(f, "{name}"),
        }
    }
}

impl std::fmt::Display for DimOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DimOp::Add => write!(f, "+"),
            DimOp::Sub => write!(f, "-"),
            DimOp::Mul => write!(f, "*"),
            DimOp::Div => write!(f, "/"),
        }
    }
}
