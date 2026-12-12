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

// 共享类型（Span 等）统一来自 crate::common；语言类型数据模型统一来自
// crate::common::types（定义唯一 home），本模块只保留诊断与符号表。
use crate::common::Span;
use crate::common::diagnostic::Diagnostic;
use crate::common::types::Type;

// ===================================================================
// 类型检查诊断
// ===================================================================

/// 类型错误 + 位置 + 修复建议（v0.05）
#[derive(Debug, Clone, PartialEq)]
pub struct TypeError {
    pub line: usize,
    pub column: usize,
    pub message: String,
    /// 期望的类型（可选）
    pub expected: Option<String>,
    /// 实际的类型（可选）
    pub actual: Option<String>,
    /// 修复建议（可选）
    pub hint: Option<String>,
    /// Full frontend diagnostic when the producer has one. Legacy type errors
    /// keep this empty; macro and HIR diagnostics must not be flattened.
    pub diagnostic: Option<Diagnostic>,
}

impl TypeError {
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            column: 0,
            message: message.into(),
            expected: None,
            actual: None,
            hint: None,
            diagnostic: None,
        }
    }

    pub(crate) fn from_diagnostic(diagnostic: Diagnostic) -> Self {
        Self {
            line: 0,
            column: 0,
            message: diagnostic.message.clone(),
            expected: None,
            actual: None,
            hint: None,
            diagnostic: Some(diagnostic),
        }
    }

    pub(crate) fn prefix_message(&mut self, prefix: &str) {
        self.message = format!("{prefix}{}", self.message);
        if let Some(diagnostic) = &mut self.diagnostic {
            diagnostic.message = format!("{prefix}{}", diagnostic.message);
        }
    }

    /// v0.05: 从 Span 构造 (line + column)
    pub fn from_span(span: &Span, message: impl Into<String>) -> Self {
        Self {
            line: span.line,
            column: span.column,
            message: message.into(),
            expected: None,
            actual: None,
            hint: None,
            diagnostic: None,
        }
    }

    /// v0.05: 从 Span + 详情构造
    pub fn from_span_with_detail(
        span: &Span,
        message: impl Into<String>,
        expected: impl Into<String>,
        actual: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            line: span.line,
            column: span.column,
            message: message.into(),
            expected: Some(expected.into()),
            actual: Some(actual.into()),
            hint: Some(hint.into()),
            diagnostic: None,
        }
    }

    /// 完整构造：定位 + 期望 + 实际 + 修复建议
    pub fn with_detail(
        line: usize,
        message: impl Into<String>,
        expected: impl Into<String>,
        actual: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            line,
            column: 0,
            message: message.into(),
            expected: Some(expected.into()),
            actual: Some(actual.into()),
            hint: Some(hint.into()),
            diagnostic: None,
        }
    }

    /// 加修复建议
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

/// 格式化错误信息（含修复建议）
pub fn format_error(err: &TypeError) -> String {
    if let Some(diagnostic) = &err.diagnostic {
        let mut rendered = format!("{}: {}", diagnostic.code, diagnostic.message);
        for label in &diagnostic.labels {
            let kind = if label.primary {
                "primary"
            } else {
                "secondary"
            };
            rendered.push_str(&format!(
                "\n  {kind} {} at {}..{}: {}",
                label.span.source_id().get(),
                label.span.start(),
                label.span.end(),
                label.message
            ));
        }
        for note in &diagnostic.notes {
            rendered.push_str(&format!("\n  note: {note}"));
        }
        for suggestion in &diagnostic.suggestions {
            rendered.push_str(&format!(
                "\n  suggestion {} at {}..{}: {}",
                suggestion.span.source_id().get(),
                suggestion.span.start(),
                suggestion.span.end(),
                suggestion.message
            ));
        }
        return rendered;
    }
    // v0.104.6 D126：`line == 0` 表示这条诊断**没有可用的位置**（`Span::default()`），
    // 典型来源是约束求解阶段 —— `Constraint` 不携带 span，于是
    // `unify` 失败时只能报 `span: None`，一路渲染成「line 0」。
    // 「第 0 行」是误导性的（源码没有第 0 行），**宁可诚实说位置未知**。
    //
    // 根治方案（让 `Constraint` 携带 span、从构造点一路带到 unify）触及
    // 泛化/量化逻辑，风险高于本轮的其它改动，已记入 CHANGELOG D126 待办。
    let mut s = if err.line == 0 {
        "Type error (位置未跟踪)".to_string()
    } else if err.column > 0 {
        format!("Type error at line {}:{}", err.line, err.column)
    } else {
        format!("Type error at line {}", err.line)
    };
    s.push_str(&format!(": {}", err.message));
    if let (Some(exp), Some(act)) = (&err.expected, &err.actual) {
        s.push_str(&format!("\n  expected: {}", exp));
        s.push_str(&format!("\n  actual:   {}", act));
    }
    if let Some(hint) = &err.hint {
        s.push_str(&format!("\n  hint:     {}", hint));
    }
    s
}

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
