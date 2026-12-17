//! M1-2: KernelDef lowering consumes typeck compiled_kernels and fails closed when missing.

use mora::mir::control::ControlInst;
use mora::mir::control::OptLevel;
use mora::mir::control::lower::lower_typed;

const KERNEL_SOURCE: &str =
    "kernel saxpy(a: f32, x: buf<f32>, y: buf<f32>) {\n  y[0] = a * x[0]\n}\n";

#[test]
fn kernel_def_lowering_consumes_typeck_compiled_kernel_and_fails_closed() {
    let mut compiled = mora::pipeline::compile_source(KERNEL_SOURCE, None, OptLevel::None)
        .expect("compile kernel source");
    assert_eq!(compiled.typed_hir.results().kernel_count(), 1);
    let control = lower_typed(&compiled.typed_hir, compiled.typed_hir.results())
        .expect("lower kernel definition");
    assert!(
        control.functions.iter().any(|function| {
            function.blocks.iter().any(|block| {
                block
                    .insts
                    .iter()
                    .any(|inst| matches!(inst, ControlInst::RegisterKernel { .. }))
            })
        }),
        "lowering must emit RegisterKernel from consumed compiled_kernels"
    );

    mora::test_support::clear_lowering_conclusion(&mut compiled.typed_hir, "compiled_kernels");
    let error = lower_typed(&compiled.typed_hir, compiled.typed_hir.results())
        .expect_err("missing compiled_kernels conclusion must fail closed");
    let message = format!("{error:?}");
    assert!(
        message.contains("compiled_kernels") || message.contains("kernel program"),
        "unexpected fail-closed error: {message}"
    );
}
