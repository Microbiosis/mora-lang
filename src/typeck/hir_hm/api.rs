//! 推断公开入口：HirInferOutput 与 infer_program / infer_module 系列。

use super::*;

/// 推断结果：以 NodeId 为键的结论（表达式类型 + let 绑定类型）与诊断。
#[derive(Debug, Default)]
pub struct HirInferOutput {
    pub results: TypeckResults,
    pub errors: Vec<TypeError>,
    /// 顶层声明的绑定名到已应用替换的类型（import 预扫描据此投影符号）。
    pub top_bindings: Vec<(String, Type)>,
    /// FnDef 名 → 效果行（HIR 侧不动点推断结果，供 import 投影与测试读取）。
    pub fn_effect_rows: HashMap<String, EffectRow>,
    /// impl 方法 → 效果行，键为 (trait 名或空串, 目标类型名, 方法名)。
    /// 供 import 投影把方法签名里的效果行从「恒 Empty」改成体推断 / 注解行。
    pub method_effect_rows: HashMap<(String, String, String), EffectRow>,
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
    infer_program_with_modules_mode(program, virtual_modules, false)
}

/// 编译导入模块体时的推断入口：与根程序同一套收集/覆盖逻辑，但对「未知操作数
/// 拼接」保持迁移期静默（旧管线只投影模块导出签名、不检查模块体）。
pub fn infer_imported_program_with_modules(
    program: &HirProgram,
    virtual_modules: Option<&crate::typeck::modules::VirtualModules>,
) -> HirInferOutput {
    infer_program_with_modules_mode(program, virtual_modules, true)
}

fn infer_program_with_modules_mode(
    program: &HirProgram,
    virtual_modules: Option<&crate::typeck::modules::VirtualModules>,
    imported_module: bool,
) -> HirInferOutput {
    let (imported, infos, import_errors) =
        crate::typeck::modules::hir::collect_imported_symbols_hir_with_infos(
            program,
            virtual_modules,
        );
    let mut output = run_inference(program, &imported, imported_module);
    output.imported_infos = infos;
    output.known_named_types =
        crate::typeck::modules::collect_known_named_types(program, &imported);
    if !import_errors.is_empty() {
        // import 阶段诊断（读取/解析失败、被导入模块自身推断错误）排在根程序
        // 诊断之前，与 witness 管线的错误顺序一致。
        let mut errors = import_errors;
        errors.append(&mut output.errors);
        output.errors = errors;
    }
    output
}

/// 对单个 HIR 模块做推断：imported 是调用方已收集好的嵌套 import 符号。
///
/// 这是 import 预扫描递归使用的入口：本函数不再自行收集 import，递归与防环
/// 由共享核心负责。
pub fn infer_module(program: &HirProgram, imported: &ImportedModuleSymbols) -> HirInferOutput {
    run_inference(program, imported, true)
}

/// 统一推断入口：`imported_module` 区分「导入模块体」（旧管线只投影导出签名、
/// 不检查体，因此对未知操作数拼接保持迁移期静默）与根程序（按旧 HM 严格口径）。
fn run_inference(
    program: &HirProgram,
    imported: &ImportedModuleSymbols,
    imported_module: bool,
) -> HirInferOutput {
    let mut inferencer = Inferencer::with_imports(imported);
    inferencer.imported_module = imported_module;
    inferencer.run(program);
    inferencer.finish()
}
