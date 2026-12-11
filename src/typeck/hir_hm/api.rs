//! 推断公开入口：HirInferOutput 与 infer_program / infer_module 系列。

use super::*;

/// 推断结果：以 NodeId 为键的结论（表达式类型 + let 绑定类型）与诊断。
#[derive(Debug, Default)]
pub struct HirInferOutput {
    pub results: TypeckResults,
    pub errors: Vec<TypeError>,
    /// Non-blocking diagnostics produced by domain rules such as L3001.
    pub diagnostics: Vec<Diagnostic>,
    /// 顶层声明的绑定名到已应用替换的类型（import 预扫描据此投影符号）。
    pub top_bindings: Vec<(String, Type)>,
    /// FnDef 名 → 效果行（HIR 侧不动点推断结果，供 import 投影与测试读取）。
    pub fn_effect_rows: HashMap<String, EffectRow>,
    /// impl 方法与 trait 默认方法 → 效果行。impl 行使用与 coherence/签名/导出
    /// 相同的规范泛型身份；trait 默认声明在投影前保持独立的声明键。
    pub method_effect_rows: HashMap<crate::typeck::rules::traits::MethodEffectKey, EffectRow>,
    /// 方法分派对表：(目标类型键小写, 方法名小写) → 行并集。
    /// 结论投影直接消费不动点结果，不重建第二套派发规则。
    pub method_dispatch_rows: HashMap<(String, String), EffectRow>,
    /// 导入模块的 lowering 元信息（与 import 符号同一次递归收集；无 import 时为空）。
    /// elaborate 原样交给 `TypedHirProgram::elaborate_with_imports`。
    pub imported_infos: Vec<crate::hir::typed::ImportedModuleInfo>,
    /// 本程序可写的具名类型（程序内声明 + 导入的名义类型/别名），供 elaborate
    /// 做类型注解校验。内置类型名由 [`crate::typeck::is_known_type`] 单独判定。
    pub known_named_types: std::collections::HashSet<String>,
}

/// 对整棵 HIR 做推断。
///
/// 推断前先做 import 符号预扫描（HIR producer）：导入名注入 env 后，引用
/// import 符号不再报 UnboundVariable。import 规则的唯一实现在
/// [`crate::typeck::imports`] 的共享核心，本函数只负责选择 HIR producer 并注入。
pub fn infer_program(program: &HirProgram) -> HirInferOutput {
    infer_program_with_modules(program, None)
}

/// 带虚拟模块表的推断入口（测试与 bundle 场景使用）。
pub fn infer_program_with_modules(
    program: &HirProgram,
    virtual_modules: Option<&crate::typeck::modules::VirtualModules>,
) -> HirInferOutput {
    infer_program_with_modules_mode(program, virtual_modules)
}

fn infer_program_with_modules_mode(
    program: &HirProgram,
    virtual_modules: Option<&crate::typeck::modules::VirtualModules>,
) -> HirInferOutput {
    let (imported, infos, import_errors) =
        crate::typeck::modules::hir::collect_imported_symbols_hir_with_infos(
            program,
            virtual_modules,
        );
    let mut output = infer_program_with_imported(program, &imported);
    output.imported_infos = infos;
    if !import_errors.is_empty() {
        // import 阶段诊断（读取/解析失败、被导入模块自身推断错误）排在根程序
        // 诊断之前，与 witness 管线的错误顺序一致。
        let mut errors = import_errors;
        errors.append(&mut output.errors);
        output.errors = errors;
    }
    output
}

/// Infer a program from an already resolved import symbol table.
///
/// Graph-resolved modules use this entry point so production typechecking never
/// re-enters source discovery or the legacy recursive collector.
pub fn infer_program_with_imported(
    program: &HirProgram,
    imported: &crate::typeck::modules::ImportedModuleSymbols,
) -> HirInferOutput {
    let mut output = run_inference(program, imported);
    output.known_named_types = crate::typeck::modules::collect_known_named_types(program, imported);
    output
}

/// 对单个 HIR 模块做推断：imported 是调用方已收集好的嵌套 import 符号。
///
/// 这是 import 预扫描递归使用的入口：本函数不再自行收集 import，递归与防环
/// 由共享核心负责。
pub fn infer_module(program: &HirProgram, imported: &ImportedModuleSymbols) -> HirInferOutput {
    run_inference(program, imported)
}

/// 统一推断入口：根程序与导入模块体走同一条严格口径。
///
/// 历史上这里按「是否导入模块体」分叉（旧管线只投影模块导出签名、不检查模块体），
/// 现在模块体与根程序使用完全相同的检查规则；不再有宽松模式开关。
fn run_inference(program: &HirProgram, imported: &ImportedModuleSymbols) -> HirInferOutput {
    let (local_types, local_effects) =
        crate::typeck::rules::effects::program_type_and_effect_names(program);
    let imported_types = imported
        .struct_defs
        .iter()
        .map(|(name, _)| name.clone())
        .chain(imported.enum_defs.iter().map(|(name, _)| name.clone()))
        .chain(imported.trait_defs.keys().cloned())
        .chain(imported.type_alias_names.iter().cloned())
        .collect::<Vec<_>>();
    let imported_effects = imported
        .effect_signatures
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    let collisions = crate::typeck::rules::effects::visible_name_collisions(
        &local_types,
        &local_effects,
        &imported_types,
        &imported_effects,
    );

    let mut inferencer = Inferencer::with_imports(imported);
    inferencer.run(program);
    let mut output = inferencer.finish();
    output.errors.splice(
        0..0,
        collisions
            .into_iter()
            .map(|name| TypeError::new(0, format!("effect/type name collision for `{name}`"))),
    );
    output.diagnostics =
        crate::typeck::rules::numeric::lint_untrusted_conversions(program, &output.results);
    output
}
