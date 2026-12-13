//! v0.110.0: 统一静态类型系统与 AI-Native 编译期检查器（`src/typeck/`）。
//!
//! 架构原则（Wave 3 Stage 3A / 3B / 3C）：
//! - **单一求解入口**：[`crate::typeck::elaborate`] 是 CLI、运行期与 LSP 的唯一类型检查入口。
//! - **单一执行管线**：前端 CST → HIR → elaborate → lower_typed → ControlProgram，没有 witness 中间层。
//! - **精确 `Span` 追踪与错误毒化恢复**：基于 `TypeVarId::{Meta, Rigid}`、`Type::Error` 毒化隔离与 fail-closed `Type::Unknown` 一次收集全部静态错误。
//! - **5 项 AI-Native 静态检查**：
//!   1. `DType`：硬件数值位宽严格匹配（`f64`/`f32`/`f16`/`bf16`/`fp8`/`i64`..`i4`/`u64`..`u8`/`bool`）
//!   2. `Shape`：一等 `Tensor<DType, Shape, Device>` 符号维度合一、广播与多维切片边界校验
//!   3. `Device`：静态追踪设备位置（`cpu`/`cuda:N`/`vulkan:N`/`metal:N`），禁止隐式跨设备混算
//!   4. `Resource`：作用域资源配额与自动微分磁带期间的原位修改（`tensor_mutate`）别名检查
//!   5. `Effect`：封闭可组合效果行（`EffectRow`）包含检查与自动微分纯度校验
//! - **名义与服务类型契约**：泛型 `struct`（含默认值与编译期 `@tag` 元数据）、带载荷 `enum`、源码级 `trait`/`impl`/`dyn Trait`、具名/默认参数、同构 `list<T>`/`dict<K, V>`、不变 `channel<T>` 与协变 `task_handle<T>`/`result<T, E>`。

pub mod builtin_methods;
/// 面向 owned HIR 的双向类型检查核心与 HM 泛化。
pub mod core;
/// 唯一检查/装配入口：HIR + 虚拟模块 -> TypedHirProgram / AnalysisSnapshot。
pub mod elaborate;
pub mod ext_methods;
pub mod hir_hm;
/// GPU kernel 类型检查层（共享内存静态边界证明算法）。
pub(crate) mod kernel;
/// Static policy lints, including the reviewed dynamic-type density census.
pub mod lint;
/// Compile-time hygienic macro expansion over owned HIR.
pub mod macros;
/// 内建函数 / 方法 / 模块方法签名数据表与解释层（唯一事实源）。
pub mod methods;
/// 类型数据模型算法层（数据定义唯一位于 crate::common::types）。
pub mod model;
/// 跨模块 import 解析的共享核心 + HIR producer + 虚拟模块表。
pub mod modules;
pub mod net_methods;
/// Domain-owned static rules.
pub mod rules;
/// HM 求解器内核（unify / generalize / env / error / row / omega / HMInference 公共部分）。
pub mod solver;
pub(crate) mod tensor_rules;
pub mod trait_methods;

use std::collections::HashMap;

use crate::common::types::Type;

// ===================================================================
// 符号表
// ===================================================================

/// 多 scope 嵌套的变量类型表
#[derive(Debug, Clone, Default)]
pub struct SymbolTable {
    scopes: Vec<HashMap<String, Type>>,
}

impl SymbolTable {
    pub fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
        }
    }

    pub fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    pub fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    /// 当前 scope 定义变量
    pub fn define(&mut self, name: String, ty: Type) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, ty);
        }
    }

    /// 沿作用域链查找；找不到返回空 Union（`any` 占位）
    pub fn lookup(&self, name: &str) -> Type {
        for scope in self.scopes.iter().rev() {
            if let Some(t) = scope.get(name) {
                return t.clone();
            }
        }
        Type::Union(vec![])
    }
}

// ===================================================================
// 类型检查入口
// ===================================================================

// 唯一入口：elaborate::elaborate（CLI / 运行期 / LSP 共用），
// 跨模块版本为 elaborate（跨模块）。
