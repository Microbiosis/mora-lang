//! Stage B / B4-1 验收：`TypedHirProgram` 的构造门禁与 `AnalysisSnapshot` 投影。

use mora::common::Span;
use mora::common::types::Type;
use mora::hir::results::TypeckResults;
use mora::hir::{NodeIdGen, TypedHirProgram, expression_nodes, parse_hir};

fn build(source: &str, fill_all: bool, skip_second: bool) -> Result<TypedHirProgram, usize> {
    let mut ids = NodeIdGen::new();
    let (program, errors) = parse_hir(source, &mut ids);
    assert!(errors.is_empty(), "翻译必须成功: {errors:?}");
    let nodes = expression_nodes(&program);
    let mut results = TypeckResults::new();
    for (index, (id, _)) in nodes.iter().enumerate() {
        if fill_all && !(skip_second && index == 1) {
            results.insert_expr_type(*id, Type::Int);
        }
    }
    TypedHirProgram::elaborate(program, results).map_err(|missing| missing.len())
}

#[test]
fn full_coverage_is_the_only_way_in() {
    let source = "let a = 1 + 2\nlet b = a * 3\n";
    assert!(build(source, true, false).is_ok(), "全覆盖应构造成功");
    let missing = build(source, true, true).expect_err("少一个结论必须拒绝");
    assert_eq!(missing, 1, "只缺一个节点，就应报告一个");
    let empty = build(source, false, false).expect_err("空结论必须拒绝");
    assert!(empty > 1, "空结论应报告全部缺失节点，实得 {empty}");
}

#[test]
fn snapshot_indexes_types_by_source_position() {
    let source = "let a = 1 + 2\n";
    let typed = build(source, true, false).expect("typed");
    let snapshot = typed.snapshot();
    assert!(!snapshot.is_empty(), "快照必须包含表达式类型");
    let entry = &snapshot.entries()[0];
    assert_eq!(entry.ty, Type::Int);
    assert_eq!(
        snapshot.type_at(entry.line, entry.column),
        Some(&Type::Int),
        "按源码位置应查得到类型"
    );
    assert!(snapshot.type_at(9999, 9999).is_none());
}

#[test]
fn typed_program_exposes_program_and_results() {
    let source = "let a = 1\n";
    let typed = build(source, true, false).expect("typed");
    assert_eq!(typed.program().len(), 1);
    assert_eq!(
        typed.results().expr_type_count(),
        expression_nodes(typed.program()).len()
    );
    let _unused_span_type = Span::new(0, 0);
}
