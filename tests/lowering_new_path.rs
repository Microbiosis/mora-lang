//! C1 新 lowering 路径验收：HIR → ControlProgram（不再经过 witness / 旧前端）。
//!
//! 路径：parse_hir → hir_hm::infer_program → TypedHirProgram::elaborate → lower_typed
//! → verify_program，可执行样例再用 VM 跑真实结果。
//!
//! 说明：hir_hm 是迁移期的 HIR 推断器，口径是“允许漏报、禁止误报”，因此本测试
//! 只用它的 TypeckResults（每个表达式节点的结论）来构造 TypedHirProgram，不把它的
//! 诊断当作合法性判据；合法性由 lower_typed + verify_program 的硬门禁承担。

use std::sync::Arc;

use mora::hir::{NodeIdGen, TypedHirProgram, parse_hir};
use mora::mir::control::ControlProgram;
use mora::mir::control::lower::lower_typed;
use mora::mir::control::verify_program;
use mora::runtime::vm::execute_program;
use mora::typeck::hir_hm::infer_program;

/// 只走新路径把源码降低为 ControlProgram 并静态校验。
fn lower_new_path(src: &str) -> Result<ControlProgram, String> {
    let mut ids = NodeIdGen::new();
    let (program, parse_errors) = parse_hir(src, &mut ids);
    if !parse_errors.is_empty() {
        return Err(format!("HIR 翻译错误: {parse_errors:?}"));
    }
    let output = infer_program(&program);
    let typed = TypedHirProgram::elaborate(program, output.results).map_err(|missing| {
        format!(
            "elaborate 失败：{} 个表达式节点缺少类型结论（首个 {:?}）",
            missing.len(),
            missing.first().map(|m| m.id)
        )
    })?;
    let program = lower_typed(&typed).map_err(|e| format!("lower_typed 失败: {e}"))?;
    verify_program(&program).map_err(|e| format!("verify_program 失败: {e}"))?;
    Ok(program)
}

/// 走新路径编译并执行，返回末表达式值的 Debug 形式。
fn run_new_path(src: &str) -> Result<String, String> {
    let program = lower_new_path(src)?;
    let mut core = mora::test_support::pipeline::runtime();
    execute_program(Arc::new(program), &mut core)
        .map(|(v, _)| format!("{v:?}"))
        .map_err(|e| format!("VM 执行失败: {e}"))
}

#[test]
fn literal_arithmetic_and_tail_value() {
    assert_eq!(
        run_new_path("let x = 1 + 2\nx * 3").expect("lower+run"),
        "Int(9)"
    );
}

#[test]
fn strings_and_concatenation() {
    assert_eq!(
        run_new_path("let s = \", \"\n(\"a\" + s) + \"b\"").expect("lower+run"),
        "String(\"a, b\")"
    );
}

#[test]
fn if_else_merges_branch_values() {
    assert_eq!(
        run_new_path("let n = 7\nif n > 3\n  n * 2\nelse\n  0\nend").expect("lower+run"),
        "Int(14)"
    );
}

#[test]
fn match_literal_and_wildcard_arms() {
    let src = "let v = 2\nmatch v with\n  1 -> 10\n  2 -> 20\n  _ -> 30\nend";
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(20)");
}

/// `assign x = v` 关键字段真：CST→HIR 保留目标名后，lowering 走正常赋值路径。
#[test]
fn assign_keyword_updates_the_binding() {
    assert_eq!(
        run_new_path("let x = 1\nassign x = 2\nx").expect("lower+run"),
        "Int(2)"
    );
    assert_eq!(
        run_new_path("let total = 0\nlet i = 0\nwhile i < 5\n  assign total = total + i\n  assign i = i + 1\nend\ntotal")
            .expect("lower+run"),
        "Int(10)"
    );
}

#[test]
fn while_loop_with_mutation() {
    let src = "let total = 0\nlet i = 0\nwhile i < 5\n  total = total + i\n  i = i + 1\nend\ntotal";
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(10)");
}

#[test]
fn for_loop_fresh_iteration_cell() {
    let src = "let total = 0\nfor x in [1, 2, 3, 4]\n  total = total + x\nend\ntotal";
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(10)");
}

#[test]
fn closure_capture_and_call() {
    let src = "let base = 10\nlet add = fn(x) x + base end\nadd(5)";
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(15)");
}

#[test]
fn task_definition_and_direct_call() {
    let src = "task double(x)\n  return x * 2\nend\ndouble(21)";
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(42)");
}

#[test]
fn recursive_task_with_tail_positions() {
    let src =
        "task fac(n) : int\n  if n <= 1\n    return 1\n  end\n  return n * fac(n - 1)\nend\nfac(5)";
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(120)");
}

#[test]
fn dict_literal_lowering_keeps_static_keys() {
    let program = lower_new_path("let d = { a: 1, b: 2 }\nd").expect("lower");
    let main = program.func(program.entry);
    let has_dict_lit = main.blocks.iter().any(|b| {
        b.insts.iter().any(
            |i| matches!(i, mora::mir::control::ControlInst::DictLit(_, pairs) if pairs.len() == 2),
        )
    });
    assert!(has_dict_lit, "字典字面量应降为 DictLit（键为静态符号）");
}

#[test]
fn perform_and_handle_are_lowered() {
    let src = "let r = handle ask { perform ask(1) } { __arg0 + 1 }\nr";
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(2)");
}

#[test]
fn spawn_is_lowered_to_spawn_instruction() {
    let program = lower_new_path("spawn fn() 1 end").expect("lower");
    let main = program.func(program.entry);
    let spawns = main
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|i| matches!(i, mora::mir::control::ControlInst::Spawn { .. }))
        .count();
    assert_eq!(spawns, 1, "spawn 应降为一条 Spawn 指令");
}

#[test]
fn kernel_definition_registers_typed_kernel_program() {
    let src = "kernel saxpy(a: f32, x: buf<f32>, y: buf<f32>)\n  y[0] = a * x[0]\nend";
    let program = lower_new_path(src).expect("lower");
    let main = program.func(program.entry);
    let kernel = main
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find_map(|i| match i {
            mora::mir::control::ControlInst::RegisterKernel { program, .. } => Some(program),
            _ => None,
        });
    let kernel = kernel.expect("必须注册一个 KernelProgram");
    assert_eq!(kernel.name, "saxpy");
    assert_eq!(kernel.params.len(), 3);
    assert!(
        !kernel.body.is_empty(),
        "kernel 体应被降低为 KernelStmt（不再是空壳）"
    );
}

#[test]
fn struct_definition_and_new_instruction() {
    let src = "struct Point\n  x: int\n  y: int\nend\nlet p = Point::new(1, 2)\np";
    let program = lower_new_path(src).expect("lower");
    let main = program.func(program.entry);
    let has_register_struct = main
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|i| matches!(i, mora::mir::control::ControlInst::RegisterStruct { .. }));
    assert!(has_register_struct, "struct 定义应降低为 RegisterStruct");
}

#[test]
fn enum_trait_impl_declarations_are_registered() {
    let src = r#"
enum Shape
  Circle(f64)
  Square(f64)
end
trait Area
  task area(self) : f64
end
impl Area for Shape
  task area(self) : f64
    return 1.0
  end
end
"#;
    let program = lower_new_path(src).expect("lower");
    let main = program.func(program.entry);
    let insts: Vec<&mora::mir::control::ControlInst> =
        main.blocks.iter().flat_map(|b| &b.insts).collect();
    assert!(
        insts
            .iter()
            .any(|i| matches!(i, mora::mir::control::ControlInst::RegisterEnum { .. })),
        "enum 定义应降低为 RegisterEnum"
    );
    assert!(
        insts
            .iter()
            .any(|i| matches!(i, mora::mir::control::ControlInst::RegisterTrait { .. })),
        "trait 定义应降低为 RegisterTrait"
    );
    assert!(
        insts
            .iter()
            .any(|i| matches!(i, mora::mir::control::ControlInst::RegisterImpl { .. })),
        "impl 块应降低为 RegisterImpl"
    );
}

#[test]
fn parallel_and_worker_blocks_are_lowered() {
    let src = "parallel\n  worker w1\n    let x = 1\n  end\nend";
    let program = lower_new_path(src).expect("lower");
    let main = program.func(program.entry);
    let has_parallel = main.blocks.iter().flat_map(|b| &b.insts).any(|i| {
        matches!(
            i,
            mora::mir::control::ControlInst::Parallel { segments, .. } if !segments.is_empty()
        )
    });
    assert!(has_parallel, "parallel + worker 应降低为带段的 Parallel");
}

#[test]
fn transaction_no_grad_defer_are_lowered() {
    let src = r#"
transaction
  let a = 1
end
no_grad
  let b = 2
end
defer
  let c = 3
end
"#;
    let program = lower_new_path(src).expect("lower");
    let main = program.func(program.entry);
    let insts: Vec<&mora::mir::control::ControlInst> =
        main.blocks.iter().flat_map(|b| &b.insts).collect();
    assert!(
        insts
            .iter()
            .any(|i| matches!(i, mora::mir::control::ControlInst::Transaction { .. }))
    );
    assert!(
        insts
            .iter()
            .any(|i| matches!(i, mora::mir::control::ControlInst::NoGrad { .. }))
    );
    assert!(
        insts
            .iter()
            .any(|i| matches!(i, mora::mir::control::ControlInst::PushDefer { .. }))
    );
}

/// 无 import 的 examples/ 样例必须全部走新路径通过 lower_typed + verify_program。
#[test]
fn import_free_examples_lower_through_new_path() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut checked = 0usize;
    let mut failures = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("read examples") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|s| s.to_str()) != Some("mora") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read .mora");
        if src
            .lines()
            .any(|line| line.trim_start().starts_with("import "))
        {
            continue;
        }
        match lower_new_path(&src) {
            Ok(_) => checked += 1,
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }
    assert!(checked > 0, "examples/ 中应至少有一个无 import 样例");
    assert!(
        failures.is_empty(),
        "无 import 样例走新路径失败: {failures:#?}"
    );
    println!("无 import examples 走新路径通过 {checked} 个");
}

#[test]
fn index_expression_lowers_to_index_instruction() {
    assert_eq!(
        run_new_path("let xs = [10, 20, 30]\nxs[1]").expect("lower+run"),
        "Int(20)"
    );
}

#[test]
fn struct_field_projection_uses_compile_time_layout() {
    let src = "struct Point\n  x: int\n  y: int\nend\nlet p = Point::new(7, 9)\np.x";
    let program = lower_new_path(src).expect("lower");
    let main = program.func(program.entry);
    let has_project = main
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|i| matches!(i, mora::mir::control::ControlInst::ProjectField { .. }));
    assert!(has_project, "已知 struct 的字段读取应降为 ProjectField");
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(7)");
}

#[test]
fn module_object_method_call_uses_module_call_instruction() {
    let src = "math.sqrt(9.0)";
    let program = lower_new_path(src).expect("lower");
    let main = program.func(program.entry);
    let has_module_call = main
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|i| matches!(i, mora::mir::control::ControlInst::ModuleCall { .. }));
    assert!(has_module_call, "math.sqrt 应降为 ModuleCall");
    assert_eq!(run_new_path(src).expect("lower+run"), "Float(3.0)");
}

#[test]
fn default_parameter_slots_are_filled_at_call_site() {
    let src = "task add(a, b = 10)\n  return a + b\nend\nadd(1)";
    assert_eq!(run_new_path(src).expect("lower+run"), "Int(11)");
}

#[test]
fn optimized_program_stays_verifiable_and_executable() {
    use mora::mir::control::{OptLevel, optimize_program};
    let program =
        lower_new_path("let total = 0\nfor x in [1, 2, 3]\n  total = total + x\nend\ntotal")
            .expect("lower");
    let mut optimized = program;
    optimize_program(&mut optimized, OptLevel::Aggressive);
    verify_program(&optimized).expect("optimize 后仍须通过 verifier");
    let mut core = mora::test_support::pipeline::runtime();
    let (value, _) = execute_program(Arc::new(optimized), &mut core).expect("执行");
    assert_eq!(format!("{value:?}"), "Int(6)");
}

/// 执行无 import 的 examples/ 样例（新路径），记录末值用于固定输出断言。
#[test]
fn import_free_examples_execute_through_new_path() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut executed = Vec::new();
    for name in ["hm_basic_demo.mora", "ai_compute_dag_and_autograd.mora"] {
        let path = dir.join(name);
        let src = std::fs::read_to_string(&path).expect("read example");
        let value = run_new_path(&src).unwrap_or_else(|e| panic!("{name}: {e}"));
        executed.push((name, value));
    }
    // 两个样例都以 print(...) 结尾（print 的值是 Nil），末值固定为 Nil；
    // 各自的演示输出由运行时打到测试 stdout，供 --nocapture 复核。
    assert_eq!(executed.len(), 2);
    for (name, value) in &executed {
        assert_eq!(value, "Nil", "{name} 末值应为 Nil");
        println!("example {name} => {value}");
    }
}
