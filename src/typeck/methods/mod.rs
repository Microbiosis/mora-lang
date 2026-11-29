//! 内建函数 / 方法与模块方法的签名数据及其解释层（唯一事实源）。
//!
//! 数据（[`registry`]）：内建函数签名注册表 `builtin_signatures()`（`variadic` /
//! `min_arity` / 参数与返回类型）、按接收者类型索引的方法签名表、按模块名索引的
//! 模块方法组表。两张表只在这里维护；运行时与前端都投影这张表，不另抄一份。
//!
//! 解释层（本文件）：对需要**每次实例化独立类型变量**的内建（`assert_eq` 的同质
//! `(T, T)`、`channel`、`Ok`/`Err`，以及 Lisp 系高阶内建 `cons`/`car`/`apply`/…），
//! 按名字产生一次 [`BuiltinCallSpec`]：参数/返回类型里含本次调用新铸的类型变量；
//! 其余名字直接投影 `registry::lookup_builtin` 的注册项。方法调用同理：
//! [`MethodCallSpec`] 把注册项折算成用户可见 arity / 形参 / 返回类型。

pub mod registry;

mod module_rules;

pub(crate) use module_rules::module_method_rule;
pub use registry::{
    RANDOM_METHODS, Signature, builtin_signatures, lookup_builtin, method_arity,
    method_return_type, method_signature, module_method_names, module_method_signature,
};

use crate::common::types::Type;

/// 一次内建调用的签名：参数类型、最小元数、是否变参、返回类型。
#[derive(Debug, Clone)]
pub(crate) struct BuiltinCallSpec {
    pub params: Vec<Type>,
    pub min_arity: usize,
    pub variadic: bool,
    pub return_type: Type,
}

impl BuiltinCallSpec {
    /// 该调用在该实参个数下是否合法（变参按最小元数判，固定元数按区间判）。
    pub(crate) fn accepts_arity(&self, arity: usize) -> bool {
        if self.variadic {
            arity >= self.min_arity
        } else {
            arity >= self.min_arity && arity <= self.params.len()
        }
    }
}

/// 第 `index` 个实参对应的参数类型（变参重复末位参数；超出固定元数返回 None）。
pub(crate) fn param_type_at(spec: &BuiltinCallSpec, index: usize) -> Option<&Type> {
    if index < spec.params.len() {
        spec.params.get(index)
    } else if spec.variadic {
        spec.params.last()
    } else {
        None
    }
}

/// 由 `name` 产生一次调用的签名；`fresh` 每次调用必须返回一个全新的推断元变量。
///
/// 数据来源：`dispatch::lookup_builtin`；仅对需要逐调用实例化的内建另写解释规则。
pub(crate) fn builtin_call_spec(
    name: &str,
    mut fresh: impl FnMut() -> Type,
) -> Option<BuiltinCallSpec> {
    if matches!(name, "math" | "stats" | "linalg") {
        return None;
    }
    // `assert_eq(left, right[, msg])`：两侧必须同质（旧 HM 同口径）。
    if name == "assert_eq" {
        let elem = fresh();
        return Some(BuiltinCallSpec {
            params: vec![elem.clone(), elem, Type::String],
            min_arity: 2,
            variadic: false,
            return_type: Type::Nil,
        });
    }
    if name == "channel" {
        let elem = fresh();
        return Some(BuiltinCallSpec {
            params: vec![Type::Union(vec![Type::Int, Type::Float, Type::Nil])],
            min_arity: 0,
            variadic: false,
            return_type: Type::Channel(Box::new(elem)),
        });
    }
    if name == "Ok" {
        let ok_ty = fresh();
        let err_ty = fresh();
        return Some(BuiltinCallSpec {
            params: vec![ok_ty.clone()],
            min_arity: 1,
            variadic: false,
            return_type: Type::Result_(Box::new(ok_ty), Box::new(err_ty)),
        });
    }
    if name == "Err" {
        let ok_ty = fresh();
        let err_ty = fresh();
        return Some(BuiltinCallSpec {
            params: vec![err_ty.clone()],
            min_arity: 1,
            variadic: false,
            return_type: Type::Result_(Box::new(ok_ty), Box::new(err_ty)),
        });
    }
    if let Some(sig) = crate::typeck::methods::lookup_builtin(name) {
        let min_arity = sig.min_arity.unwrap_or(sig.params.len());
        let params: Vec<Type> = sig.params.into_iter().map(|(_, ty)| ty).collect();
        return Some(BuiltinCallSpec {
            params,
            min_arity,
            variadic: sig.variadic,
            return_type: sig.return_type,
        });
    }
    match name {
        "cons" => {
            let head = fresh();
            let tail = fresh();
            Some(BuiltinCallSpec {
                params: vec![head.clone(), tail.clone()],
                min_arity: 2,
                variadic: false,
                return_type: Type::Cons(Box::new(head), Box::new(tail)),
            })
        }
        "tail" => {
            let path = fresh();
            let max = fresh();
            Some(BuiltinCallSpec {
                params: vec![path, max],
                min_arity: 2,
                variadic: false,
                return_type: Type::String,
            })
        }
        "curry" => {
            let function = fresh();
            let arity = fresh();
            Some(BuiltinCallSpec {
                params: vec![function, arity],
                min_arity: 1,
                variadic: false,
                return_type: Type::Any,
            })
        }
        "apply" => {
            let function = fresh();
            let arglist = fresh();
            let ret = fresh();
            Some(BuiltinCallSpec {
                params: vec![function, arglist],
                min_arity: 2,
                variadic: false,
                return_type: ret,
            })
        }
        "car" | "cdr" | "uncurry" => {
            let arg = fresh();
            let ret = fresh();
            Some(BuiltinCallSpec {
                params: vec![arg],
                min_arity: 1,
                variadic: false,
                return_type: ret,
            })
        }
        "into" => {
            let coll = fresh();
            let transform = fresh();
            let elem = fresh();
            Some(BuiltinCallSpec {
                params: vec![coll, transform],
                min_arity: 2,
                variadic: false,
                return_type: Type::List(Box::new(elem)),
            })
        }
        "swap" => {
            let arg = fresh();
            let function = fresh();
            let ret = fresh();
            Some(BuiltinCallSpec {
                params: vec![arg, function],
                min_arity: 2,
                variadic: false,
                return_type: ret,
            })
        }
        "type_of" => {
            let arg = fresh();
            Some(BuiltinCallSpec {
                params: vec![arg],
                min_arity: 1,
                variadic: false,
                return_type: Type::String,
            })
        }
        "atom" => {
            let arg = fresh();
            Some(BuiltinCallSpec {
                params: vec![arg],
                min_arity: 1,
                variadic: false,
                return_type: Type::Atom,
            })
        }
        "deref" => Some(BuiltinCallSpec {
            params: vec![Type::Atom],
            min_arity: 1,
            variadic: false,
            return_type: Type::Any,
        }),
        "methods_of" => {
            let arg = fresh();
            Some(BuiltinCallSpec {
                params: vec![arg],
                min_arity: 1,
                variadic: false,
                return_type: Type::List(Box::new(Type::String)),
            })
        }
        "gensym" => Some(BuiltinCallSpec {
            params: Vec::new(),
            min_arity: 0,
            variadic: false,
            return_type: Type::String,
        }),
        "is_instance" => {
            let value = fresh();
            let name = fresh();
            Some(BuiltinCallSpec {
                params: vec![value, name],
                min_arity: 2,
                variadic: false,
                return_type: Type::Bool,
            })
        }
        "eval" => Some(BuiltinCallSpec {
            params: vec![Type::String],
            min_arity: 1,
            variadic: false,
            return_type: Type::Any,
        }),
        "quote" => Some(BuiltinCallSpec {
            params: vec![Type::Any],
            min_arity: 1,
            variadic: false,
            return_type: Type::Any,
        }),
        "read" => Some(BuiltinCallSpec {
            params: vec![Type::Union(vec![Type::String, Type::Any])],
            min_arity: 1,
            variadic: false,
            return_type: Type::Any,
        }),
        _ => None,
    }
}

// ===================================================================
// 方法调用签名：arity / 形参约束的数据驱动投影
// ===================================================================

/// 一次方法调用的规范化签名（`self` 已去掉）。
#[derive(Debug, Clone)]
pub(crate) struct MethodCallSpec {
    /// 用户可见形参类型（不含 `self`）。
    pub params: Vec<Type>,
    /// 用户可见最大元数。
    pub user_arity: usize,
    /// 用户可见最小元数（尾部 `nil`/`nil | T` 可选参数自动扣除）。
    pub min_arity: usize,
    pub variadic: bool,
    pub return_type: Type,
}

/// 方法签名的数据来源：仅 `dispatch::method_signature` / `module_method_signature`。
///
/// 模块接收者（`Type::BuiltinModule` / `Type::RandomModule`）按模块名查，其余按接收者
/// 类型查；`self` 位于 `params[0]`，这里统一剥掉并折算 arity（口径与旧 HM
/// `infer_method_call` 的 `user_arity` / `min_arity` 完全一致）。
pub(crate) fn method_call_spec(receiver: &Type, method: &str) -> Option<MethodCallSpec> {
    let signature = match receiver {
        Type::RandomModule => crate::typeck::methods::module_method_signature("random", method)?,
        Type::BuiltinModule(module) => {
            crate::typeck::methods::module_method_signature(module, method)?
        }
        _ => crate::typeck::methods::method_signature(receiver, method)?,
    };
    let user_arity = signature.params.len().saturating_sub(1);
    let min_arity = if let Some(min) = signature.min_arity {
        min.saturating_sub(1)
    } else {
        let mut min = user_arity;
        while min > 0 {
            let ty = &signature.params[min].1;
            let optional = match ty {
                Type::Nil => true,
                Type::Union(members) => members.iter().any(|member| matches!(member, Type::Nil)),
                _ => false,
            };
            if optional {
                min -= 1;
            } else {
                break;
            }
        }
        min
    };
    let params = signature
        .params
        .into_iter()
        .skip(1)
        .map(|(_, ty)| ty)
        .collect();
    Some(MethodCallSpec {
        params,
        user_arity,
        min_arity,
        variadic: signature.variadic,
        return_type: signature.return_type,
    })
}

impl MethodCallSpec {
    /// 实参个数检查（口径与旧 HM 一致：变参只查下界；固定元数允许尾部
    /// `dict` / `nil` 作为可配置额外实参）。返回 `Err((expected, actual))`。
    pub(crate) fn check_arity(
        &self,
        arg_count: usize,
        arg_types: &[Type],
    ) -> Result<(), (usize, usize)> {
        if self.variadic {
            if arg_count < self.min_arity {
                return Err((self.min_arity, arg_count));
            }
            return Ok(());
        }
        let extra_configurable = arg_types
            .iter()
            .skip(self.min_arity)
            .all(|ty| matches!(ty, Type::Dict(_, _) | Type::Nil))
            || arg_types
                .iter()
                .skip(self.user_arity)
                .all(|ty| matches!(ty, Type::Dict(_, _)));
        if arg_count < self.min_arity || (arg_count > self.user_arity && !extra_configurable) {
            return Err((self.min_arity, arg_count));
        }
        Ok(())
    }
}

/// 接收者是模块对象时返回其全部方法名（未知方法诊断用；`None` 表示非模块接收者）。
pub(crate) fn module_method_names_for(receiver: &Type) -> Option<Vec<&'static str>> {
    match receiver {
        Type::RandomModule => Some(crate::typeck::methods::module_method_names("random")),
        Type::BuiltinModule(module) => Some(crate::typeck::methods::module_method_names(module)),
        _ => None,
    }
}
