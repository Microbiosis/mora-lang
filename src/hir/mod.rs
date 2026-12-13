//! v0.113.0 Stage B：Owned HIR（`src/hir/`）。
//!
//! 设计约束（与 tree_architecture_design_plan.md §3.2 一致）：
//! - 结构边只有 `Box` / `Vec`：无环、单父、无裸索引，编译期静态保证；
//! - 每个节点携带独占 `NodeId`、`HirSpan`（单一日志位置 + 展开帧）、`MacroScopeSet`；
//! - `HirExpr` / `HirStmt` / `HirProgram` 均**不实现 `Clone`**，杜绝隐式复制身份；
//! - 析构走显式栈，深层嵌套不依赖线程栈。
//!
//! 交付范围：身份、溯源、卫生作用域、节点树、程序容器、CST → HIR 翻译
//! （[`parse_hir`，错误为结构化 [`HirLowerError`]）、`TypedHirProgram`（elaborate 产物）；
//! 中立 `TypeckResults<K>` 侧表由 `common` 拥有；本模块用密封的 `NodeIdRef` 特化它，
//! 并保留 transition re-export。
//!
//! 宏展开阶段：宏定义在 HIR 中保留为 `HirStmtKind::MacroDef`，由
//! `macro::expand_macros` 在类型检查与 lowering 之前展开为普通 HIR；
//! 本模块只拥有中立模板数据，不依赖宏算法层。

pub(crate) mod boundaries;
pub mod clone;
pub mod error;
pub mod id;
pub mod kernel;
pub mod literal_syntax;
pub mod lower;
/// Neutral owned-HIR macro template data; algorithms live in `crate::r#macro`.
pub mod macros;
pub mod node;
pub mod program;
pub mod results;
pub mod scope;
pub mod span;
pub mod span_index;
pub mod type_syntax;
pub mod typed;
pub mod walk;

pub use clone::{CloneCtx, clone_expr, clone_stmt};
pub use error::HirLowerError;
pub use id::{NodeId, NodeIdGen, NodeIdRef};
pub use literal_syntax::{is_literal_token, parse_literal};
pub(crate) use lower::parse_hir_from_cst;
pub use lower::{Lower, MAX_EXPR_NESTING, parse_hir, parse_hir_with_source_id};
pub use node::{
    HirBuiltinOp, HirCallee, HirEnumVariant, HirExpr, HirExprKind, HirImplMethod, HirMatchArm,
    HirParam, HirPattern, HirPlace, HirSelectArm, HirSliceAxis, HirSpawnTarget, HirStmt,
    HirStmtKind, HirStructField, HirTraitMethod, HirUnpackBinding, LabelId,
};
pub use program::HirProgram;
pub use results::TypeckResults;
pub use scope::{MacroScopeId, MacroScopeSet, MacroScopeTable};
pub use span::{ExpansionFrame, ExpansionId, ExpansionTable, HirSpan};
pub use span_index::SpanIndex;
pub use type_syntax::{
    TypeAst, TypeCtx, TypeSyntaxError, parse_type_ast, parse_type_ast_syntax,
    parse_type_ast_syntax_with_metadata, parse_type_ast_with_metadata,
};
pub use typed::{
    AnalysisSnapshot, MissingType, SnapshotEntry, TypedHirError, TypedHirProgram, expression_count,
    expression_nodes,
};
pub use walk::{HirChildRef, children_of_expr, children_of_stmt, walk_expr_preorder};
