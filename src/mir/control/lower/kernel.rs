//! GPU `kernel` 体降低的 mir 侧接线。
//!
//! 降级实现只有一份，位于 [`crate::hir::kernel`]：kernel 的类型规则要进
//! `typeck::kernel`，而 `typeck` 只允许依赖 `hir`（不依赖执行层 `mir`）。本模块
//! 保留为 `mir::control::lower` 的内部入口名，把调用转发到 hir 侧实现。

use crate::common::kernel_ir::{KernelParam, KernelProgram, KernelSharedArray};
use crate::hir::{HirStmt, kernel};
use crate::mir::control::error::{LoweringError, LoweringResult};

/// 把 HIR kernel 定义降低为带类型与 SharedSiteId 的 KernelProgram。
pub(super) fn lower_hir_kernel(
    name: &str,
    params: &[KernelParam],
    shared: &[KernelSharedArray],
    body: &[HirStmt],
) -> LoweringResult<KernelProgram> {
    kernel::lower_hir_kernel(name, params, shared, body)
        .map_err(|error| LoweringError::Parse(error.message().to_string()))
}
