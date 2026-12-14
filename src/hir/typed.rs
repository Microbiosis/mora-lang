//! `TypedHirProgram`：**只有通过类型检查的 HIR 才存在的类型**。
//!
//! 设计要点（与 tree_architecture_design_plan.md §3.2 一致）：
//! - 字段私有，外部无法把未检查的 `HirProgram` 冒充成 typed；唯一的构造入口是
//!   `elaborate`，它要求 `TypeckResults` **覆盖每一个表达式节点**——缺一个就 fail closed，
//!   不产出「部分有类型」的程序（§0.6「装不下就报错」）。
//! - `AnalysisSnapshot` 是给 LSP 的只读投影：按源码位置索引的类型结论，与编译器主流程解耦。

use crate::common::Span;
use crate::common::diagnostic::{Diagnostic, Severity};
use crate::common::types::Type;
use crate::hir::id::NodeIdRef;
use crate::hir::program::HirProgram;
use crate::hir::results::TypeckResults;
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use crate::hir::{HirExpr, HirStmt, HirStmtKind};

/// `TypedHirProgram` 构造失败的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedHirError {
    /// 源程序已有生产诊断；即使结论表覆盖全部节点也不能进入 lowering。
    Diagnostics(Vec<Diagnostic>),
    /// 类型检查没有覆盖全部表达式节点。
    MissingTypes(Vec<MissingType>),
}

impl TypedHirError {
    pub fn len(&self) -> usize {
        match self {
            Self::Diagnostics(diagnostics) => diagnostics.len(),
            Self::MissingTypes(missing) => missing.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        match self {
            Self::Diagnostics(diagnostics) => diagnostics,
            Self::MissingTypes(_) => &[],
        }
    }

    pub fn missing_types(&self) -> &[MissingType] {
        match self {
            Self::Diagnostics(_) => &[],
            Self::MissingTypes(missing) => missing,
        }
    }
}

impl std::fmt::Display for TypedHirError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Diagnostics(diagnostics) => {
                write!(f, "HIR has {} production diagnostic(s)", diagnostics.len())
            }
            Self::MissingTypes(missing) => {
                write!(
                    f,
                    "HIR is missing {} expression type conclusion(s)",
                    missing.len()
                )
            }
        }
    }
}

impl std::error::Error for TypedHirError {}

/// 一个没有被类型检查覆盖的表达式节点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingType {
    pub id: NodeIdRef,
    pub span: Span,
}

/// 一个被导入模块的 lowering 元信息。
///
/// 由 elaborate 阶段一次性解析（本地 + 全部递归导入模块），lowering 只读它，
/// 不解析任何源码文件，从而满足「零前端重入」。
#[derive(Debug, Clone, Default)]
pub struct ImportedModuleInfo {
    /// 模块路径（std/... 或文件路径），用于去重与诊断。
    pub path: String,
    /// 该模块导出的名义 struct 布局。
    pub struct_metas: Vec<ImportedStructMeta>,
    /// 该模块导出 task 的返回名义类型名（task_name -> base_type）。
    pub task_return_types: Vec<(String, String)>,
}

/// 导入模块中一个名义 struct 的 lowering 元信息。
#[derive(Debug, Clone)]
pub struct ImportedStructMeta {
    pub name: String,
    /// (字段名, 字段基础类型名)；无名义基础类型时为 None。
    pub fields: Vec<(String, Option<String>)>,
    /// 泛型参数按声明头顺序排列的完整名称（用于跨模块 `Linear<f32, cpu, 4, 3>` 定位 const 实参）。
    pub ordered_params: Vec<String>,
    /// const 泛型参数名集合。
    pub const_params: Vec<String>,
}

/// 已类型检查的 HIR 程序。
pub struct TypedHirProgram {
    program: HirProgram,
    results: TypeckResults,
    /// 导入模块的 lowering 元信息；无 import 的程序为空。
    imported: Vec<ImportedModuleInfo>,
}

impl std::fmt::Debug for TypedHirProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TypedHirProgram")
            .field("statements", &self.program.len())
            .field("expr_types", &self.results.expr_type_count())
            .field("imported", &self.imported.len())
            .finish()
    }
}

impl TypedHirProgram {
    /// 唯一的构造入口：要求每个表达式节点都有类型结论。
    ///
    /// 返回 %B%Err%B% 时附带全部缺失节点（不是第一个），调用方可一次性报告。
    pub fn elaborate(program: HirProgram, results: TypeckResults) -> Result<Self, TypedHirError> {
        Self::elaborate_with_imports(program, results, Vec::new())
    }

    /// 带跨模块元信息的构造入口：imported 由 elaborate 阶段的 import 预扫描填充。
    ///
    /// 覆盖检查与 [Self::elaborate] 完全一致：缺一个表达式结论就整体失败。
    pub fn elaborate_with_imports(
        program: HirProgram,
        results: TypeckResults,
        imported: Vec<ImportedModuleInfo>,
    ) -> Result<Self, TypedHirError> {
        if program
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
        {
            return Err(TypedHirError::Diagnostics(program.diagnostics().to_vec()));
        }
        let mut missing = Vec::new();
        for (id, span) in expression_nodes(&program) {
            if results.expr_type_id(id).is_none() {
                missing.push(MissingType { id, span });
            }
        }
        if missing.is_empty() {
            Ok(Self {
                program,
                results,
                imported,
            })
        } else {
            Err(TypedHirError::MissingTypes(missing))
        }
    }

    pub fn program(&self) -> &HirProgram {
        &self.program
    }

    pub fn results(&self) -> &TypeckResults {
        &self.results
    }

    /// Crate-internal mutation hook used only by explicit test support.
    pub(crate) fn results_mut(&mut self) -> &mut TypeckResults {
        &mut self.results
    }

    /// 导入模块的 lowering 元信息（由 elaborate 阶段填充）。
    pub fn imported(&self) -> &[ImportedModuleInfo] {
        &self.imported
    }

    /// 生成给 LSP 的位置索引快照。
    pub fn snapshot(&self) -> AnalysisSnapshot {
        let mut entries = Vec::new();
        for (id, span) in expression_nodes(&self.program) {
            if let Some(ty) = self
                .results
                .expr_type_id(id)
                .map(|ty_id| self.results.resolve_type(ty_id))
                && is_user_presentable(ty)
            {
                entries.push(SnapshotEntry {
                    id,
                    line: span.line,
                    column: span.column,
                    ty: ty.clone(),
                });
            }
        }
        entries.sort_by_key(|entry| (entry.line, entry.column));
        AnalysisSnapshot {
            entries,
            bindings: Vec::new(),
            fn_returns: Vec::new(),
        }
    }
}

/// 一条位置索引：某节点在某处具有某类型。
#[derive(Debug, Clone)]
pub struct SnapshotEntry {
    pub id: NodeIdRef,
    pub line: usize,
    pub column: usize,
    pub ty: Type,
}

/// 一条绑定索引：let / fn 声明的名字、声明位置（1 基）与结论类型。
///
/// 位置落点与 SnapshotEntry 同口径：节点 span 起点，1 基行列。
#[derive(Debug, Clone)]
pub struct SnapshotBinding {
    pub name: String,
    pub line: usize,
    pub column: usize,
    pub ty: Type,
}

/// 只读分析快照（LSP hover / completion / 语义高亮用）。
///
/// 只含已经推出的结论；没有被类型检查覆盖的节点不出现在快照里。LSP 请求期只读
/// 本结构，不重新解析 / 推断。
#[derive(Debug, Default)]
pub struct AnalysisSnapshot {
    entries: Vec<SnapshotEntry>,
    bindings: Vec<SnapshotBinding>,
    fn_returns: Vec<(String, Type)>,
}

impl AnalysisSnapshot {
    /// 精确位置查找（同一位置有多个节点时返回最后一个，即最深/最内层的结论）。
    pub fn type_at(&self, line: usize, column: usize) -> Option<&Type> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.line == line && entry.column == column)
            .map(|entry| &entry.ty)
    }

    pub fn entries(&self) -> &[SnapshotEntry] {
        &self.entries
    }

    /// 全部绑定（按声明先序；同名按出现顺序保留）。
    pub fn bindings(&self) -> &[SnapshotBinding] {
        &self.bindings
    }

    /// 命名函数的返回类型（fn 声明的推断结果）。
    pub fn fn_return_type(&self, name: &str) -> Option<&Type> {
        self.fn_returns
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, ty)| ty)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl AnalysisSnapshot {
    /// 从类型检查结论直接构造快照（LSP 通道使用）。
    ///
    /// 与 [`TypedHirProgram::snapshot`] 的区别：不要求覆盖全部表达式节点——
    /// 没有被推断出类型的节点直接缺席，其余结论照常按位置排序。
    ///
    /// **LSP 面向用户的面变了**：自 R2-2 起 `fn_return_types` 有真实生产者，因此
    /// 命名函数的返回类型会经 `fn_return_type` 进入 `textDocument/completion` 的
    /// `detail`（见 `lsp::providers::completion`）。这条投影因此显式 **fail closed**：
    /// 含恢复值或未定型成分的结论直接缺席，不会退化成 `any` / `unknown` 之类的
    /// 文案展示给用户（见 [`is_user_presentable`]）。
    pub fn from_results(program: &HirProgram, results: &TypeckResults) -> Self {
        let mut entries = Vec::new();
        for (id, span) in expression_nodes(program) {
            if let Some(ty) = results
                .expr_type_id(id)
                .map(|ty_id| results.resolve_type(ty_id))
                && is_user_presentable(ty)
            {
                entries.push(SnapshotEntry {
                    id,
                    line: span.line,
                    column: span.column,
                    ty: ty.clone(),
                });
            }
        }
        entries.sort_by_key(|entry| (entry.line, entry.column));
        let mut fn_returns: Vec<(String, Type)> = results
            .fn_return_types()
            .filter(|(_, ty)| is_user_presentable(ty))
            .map(|(name, ty)| (name.to_string(), ty.clone()))
            .collect();
        fn_returns.sort_by(|left, right| left.0.cmp(&right.0));
        AnalysisSnapshot {
            entries,
            bindings: binding_nodes(program, results),
            fn_returns,
        }
    }
}

/// 结论类型是否可以直接展示给用户。
///
/// `Any` / `Unknown` / `Error` 是「没有结论」与「检查器恢复值」，元变量是尚未定型的
/// 推断中间态；三者都不是语言契约。投影遇到它们一律缺席（fail closed），绝不把
/// 检查器内部状态当作用户可见的类型文本。
pub(crate) fn is_user_presentable(ty: &Type) -> bool {
    !type_has_unpresentable_part(ty)
}

/// Recovery sentinels are never valid components of a public contract.
pub(crate) fn has_recovery_type(ty: &Type) -> bool {
    match ty {
        Type::Unknown | Type::Error => true,
        Type::List(inner)
        | Type::Channel(inner)
        | Type::TaskHandle(inner)
        | Type::ForAll(_, inner) => has_recovery_type(inner),
        Type::Dict(key, value) | Type::Result_(key, value) => {
            has_recovery_type(key) || has_recovery_type(value)
        }
        Type::Tuple(items) => items.iter().any(|item| has_recovery_type(item)),
        Type::Union(items) => items.iter().any(has_recovery_type),
        Type::Cons(head, tail) => has_recovery_type(head) || has_recovery_type(tail),
        Type::Arrow(input, output, _) => has_recovery_type(input) || has_recovery_type(output),
        Type::Concrete {
            generics, traits, ..
        } => generics.iter().any(has_recovery_type) || traits.iter().any(has_recovery_type),
        Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
            generics.iter().any(has_recovery_type)
        }
        Type::Tensor { dtype, .. } => has_recovery_type(dtype),
        _ => false,
    }
}

fn type_has_unpresentable_part(ty: &Type) -> bool {
    match ty {
        Type::Any
        | Type::Unknown
        | Type::Error
        | Type::TypeVar(crate::common::types::TypeVarId::Meta(_)) => true,
        Type::List(inner)
        | Type::Channel(inner)
        | Type::TaskHandle(inner)
        | Type::ForAll(_, inner) => type_has_unpresentable_part(inner),
        Type::Dict(key, value) | Type::Result_(key, value) => {
            type_has_unpresentable_part(key) || type_has_unpresentable_part(value)
        }
        Type::Tuple(items) => items.iter().any(|item| type_has_unpresentable_part(item)),
        Type::Union(items) => items.iter().any(type_has_unpresentable_part),
        Type::Cons(head, tail) => {
            type_has_unpresentable_part(head) || type_has_unpresentable_part(tail)
        }
        Type::Arrow(input, output, _) => {
            type_has_unpresentable_part(input) || type_has_unpresentable_part(output)
        }
        Type::Concrete {
            generics, traits, ..
        } => {
            generics.iter().any(type_has_unpresentable_part)
                || traits.iter().any(type_has_unpresentable_part)
        }
        Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
            generics.iter().any(type_has_unpresentable_part)
        }
        Type::Tensor { dtype, .. } => type_has_unpresentable_part(dtype),
        _ => false,
    }
}

/// 先序遍历整棵程序，收集 let / fn 声明节点上的绑定结论（显式栈，无递归）。
///
/// 绑定结论由推断器写在声明语句的 NodeId 上（见 TypeckResults::binding）；本函数只
/// 负责把 NodeId 结论投影回源码位置与名字，供 LSP 侧按名字/行号查询。
fn binding_nodes(program: &HirProgram, results: &TypeckResults) -> Vec<SnapshotBinding> {
    enum Node<'a> {
        Stmt(&'a HirStmt),
        Expr(&'a HirExpr),
    }
    let mut out = Vec::new();
    let mut stack: Vec<Node<'_>> = program.stmts.iter().rev().map(Node::Stmt).collect();
    let mut buf: Vec<HirChildRef<'_>> = Vec::new();
    while let Some(node) = stack.pop() {
        buf.clear();
        match node {
            Node::Stmt(stmt) => {
                let name = match &stmt.kind {
                    HirStmtKind::Let { name, .. } | HirStmtKind::FnDef { name, .. } => {
                        Some(name.as_str())
                    }
                    _ => None,
                };
                if let Some(name) = name
                    && let Some(ty) = results
                        .binding_id(stmt.id())
                        .map(|ty_id| results.resolve_type(ty_id))
                    && is_user_presentable(ty)
                {
                    out.push(SnapshotBinding {
                        name: name.to_string(),
                        line: stmt.span.span.line,
                        column: stmt.span.span.column,
                        ty: ty.clone(),
                    });
                }
                children_of_stmt(stmt, &mut buf);
            }
            Node::Expr(expr) => {
                children_of_expr(expr, &mut buf);
            }
        }
        for child in buf.drain(..).rev() {
            stack.push(match child {
                HirChildRef::Stmt(stmt) => Node::Stmt(stmt),
                HirChildRef::Expr(expr) => Node::Expr(expr),
            });
        }
    }
    out
}

/// 迭代遍历整棵程序，按源码顺序给出全部表达式节点（显式栈，无递归）。
pub fn expression_nodes(program: &HirProgram) -> Vec<(NodeIdRef, Span)> {
    let mut out = Vec::new();
    let mut stack: Vec<HirChildRef<'_>> = Vec::new();
    for stmt in program.stmts.iter().rev() {
        stack.push(HirChildRef::Stmt(stmt));
    }
    let mut buf = Vec::new();
    while let Some(node) = stack.pop() {
        buf.clear();
        match node {
            HirChildRef::Expr(expr) => {
                out.push((expr.id(), expr.span.span));
                children_of_expr(expr, &mut buf);
            }
            HirChildRef::Stmt(stmt) => {
                // GPU `kernel` 体的标量结论由 `typeck::kernel` 产出
                // `KernelProgram`，并登记在 `TypeckResults::compiled_kernels`。
                // 通用 HM 不覆盖 kernel 体，因此它不进入表达式类型覆盖门禁。
                if !matches!(stmt.kind, HirStmtKind::KernelDef { .. }) {
                    children_of_stmt(stmt, &mut buf);
                }
            }
        }
        for child in buf.drain(..).rev() {
            stack.push(child);
        }
    }
    out.reverse();
    out
}

/// 供外部在测试或 LSP 侧识别未类型节点的辅助：表达式节点总数。
pub fn expression_count(program: &HirProgram) -> usize {
    expression_nodes(program).len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::types::TypeVarId;
    use crate::hir::{NodeIdGen, parse_hir};

    #[test]
    fn lsp_projection_filters_recovery_from_entries_and_bindings() {
        let mut ids = NodeIdGen::new();
        let program = parse_hir("let broken = 1\nlet poisoned = 2\n", &mut ids)
            .expect("parse binding fixture");
        let nodes = expression_nodes(&program);
        let mut results = TypeckResults::new();
        for (id, _) in &nodes {
            results.insert_expr_type(*id, Type::Int);
        }
        results.insert_binding(program.stmts[0].id(), Type::Unknown);
        results.insert_binding(program.stmts[1].id(), Type::Error);

        let snapshot = AnalysisSnapshot::from_results(&program, &results);
        assert_eq!(snapshot.entries().len(), nodes.len());
        assert!(
            snapshot.bindings().is_empty(),
            "recovery bindings must not enter LSP snapshots: {:?}",
            snapshot.bindings()
        );
    }

    #[test]
    fn lsp_projection_fails_closed_for_recovery_and_open_conclusions() {
        let program = HirProgram::new(Vec::new());
        let mut results = TypeckResults::new();
        results.insert_fn_return_type("any_fn".to_string(), Type::Any);
        results.insert_fn_return_type("unknown_fn".to_string(), Type::Unknown);
        results.insert_fn_return_type("error_fn".to_string(), Type::Error);
        results.insert_fn_return_type("meta_fn".to_string(), Type::TypeVar(TypeVarId::Meta(7)));
        results.insert_fn_return_type("nested_fn".to_string(), Type::List(Box::new(Type::Any)));
        results.insert_fn_return_type(
            "trait_any_fn".to_string(),
            Type::Trait {
                name: "Container".to_string(),
                generics: vec![Type::Any],
            },
        );
        results.insert_fn_return_type(
            "trait_object_meta_fn".to_string(),
            Type::TraitObject {
                trait_name: "Container".to_string(),
                generics: vec![Type::TypeVar(TypeVarId::Meta(9))],
            },
        );
        results.insert_fn_return_type("real_fn".to_string(), Type::Int);
        results.insert_fn_return_type("channel_fn".to_string(), Type::Channel(Box::new(Type::Int)));
        results.insert_fn_return_type(
            "trait_real_fn".to_string(),
            Type::TraitObject {
                trait_name: "Container".to_string(),
                generics: vec![Type::Int],
            },
        );

        let snapshot = AnalysisSnapshot::from_results(&program, &results);
        assert!(
            snapshot.fn_return_type("any_fn").is_none(),
            "any 不得进入补全文本"
        );
        assert!(snapshot.fn_return_type("unknown_fn").is_none());
        assert!(snapshot.fn_return_type("error_fn").is_none());
        assert!(snapshot.fn_return_type("meta_fn").is_none());
        assert!(snapshot.fn_return_type("nested_fn").is_none());
        assert!(snapshot.fn_return_type("trait_any_fn").is_none());
        assert!(snapshot.fn_return_type("trait_object_meta_fn").is_none());
        assert_eq!(snapshot.fn_return_type("real_fn"), Some(&Type::Int));
        assert_eq!(
            snapshot.fn_return_type("trait_real_fn"),
            Some(&Type::TraitObject {
                trait_name: "Container".to_string(),
                generics: vec![Type::Int],
            })
        );
        assert_eq!(
            snapshot.fn_return_type("channel_fn"),
            Some(&Type::Channel(Box::new(Type::Int)))
        );
    }
}
