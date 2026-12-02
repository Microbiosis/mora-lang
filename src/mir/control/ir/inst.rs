//! Control SSA 指令与控制终结符（ControlInst / ControlTerminator / KillMask）。

use super::*;

/// One explicit-CFG instruction in a [`BasicBlock`].
#[derive(Debug, Clone)]
pub enum ControlInst {
    Const(VReg, ControlConst),
    Copy(VReg, VReg),
    Unary(VReg, UnaryOp, VReg),
    Binary(VReg, VReg, BinaryOp, VReg),
    ListLit(VReg, Vec<VReg>),
    DictLit(VReg, Vec<(SymId, VReg)>),
    Quasiquote(VReg, Vec<ControlQqSegment>),
    MakeClosure {
        dst: VReg,
        fn_id: FnId,
        captures: Vec<CaptureSource>,
    },
    MakeDynTrait {
        dst: VReg,
        src: VReg,
        trait_name: SymId,
        generics: Vec<String>,
    },

    // Slot / global storage operations
    LoadLocal(VReg, LocalSlot),
    /// P6-1 Perceus/FBIP: Zero-clone borrow of a still-live unshared `LocalSlot` feeding a
    /// verified `param_borrows[i] == true` `Call` site in the same basic block.
    BorrowLocal(VReg, LocalSlot),
    /// P6-1 Perceus/FBIP: Final live read of an unshared `LocalSlot` — transfers ownership
    /// directly into `dst` (clearing the local slot to `Nil` when no effect `HandleBarrier` is active).
    MoveLocal(VReg, LocalSlot),
    StoreLocal(LocalSlot, VReg),
    /// P6-1 Perceus/FBIP: Drop a dead unshared `LocalSlot` on asymmetric branch entry.
    DropLocal(LocalSlot),
    /// P6-1 Perceus/FBIP: Drop a dead SSA `VReg` on asymmetric branch entry or unused effectful `dst`.
    DropReg(VReg),
    /// P5-1A: Allocate a fresh `UpvalueCell` for `LocalSlot` if it is shared with closures,
    /// enforcing Go-1.22-style per-iteration loop variable capture semantics.
    FreshLocalCell(LocalSlot),
    /// Wave 3 Stage 3C: Sets `dst` to `Bool(true)` iff `local` holds `Value::MissingArg`.
    IsMissingArg(VReg, LocalSlot),
    LoadUpvalue(VReg, UpvalueSlot),
    StoreUpvalue(UpvalueSlot, VReg),
    LoadGlobal(VReg, GlobalSlot),
    /// P6-1 Perceus/FBIP: Final live read of a private `<main>` `GlobalSlot` prior to a
    /// post-dominating `StoreGlobal`, transferring ownership into `dst`.
    MoveGlobal(VReg, GlobalSlot),
    StoreGlobal(GlobalSlot, VReg),
    LoadDyn(VReg, SymId),
    DefineDyn(SymId, VReg, bool),
    AssignDyn(SymId, VReg),
    ExportGlobal(GlobalSlot),
    ExportDyn(SymId),

    // Fallible / call / runtime operations
    Index(VReg, VReg, VReg),
    IndexAssign(VReg, VReg, VReg, VReg),
    /// Wave 3 Stage 3C: Multi-dimensional zero-copy tensor slice view.
    TensorSlice {
        dst: VReg,
        target: VReg,
        axes: Vec<ControlSliceAxis>,
    },
    Call {
        dst: VReg,
        target: CalleeTarget,
        args: Vec<VReg>,
        named_args: Vec<(SymId, VReg)>,
    },
    /// P4-1A: Nominal generic constructor/associated call with explicit const-generic integer args (`Linear<4, 3>(w, b)`).
    CallGeneric {
        dst: VReg,
        target: CalleeTarget,
        const_args: Vec<(SymId, i64)>,
        args: Vec<VReg>,
        named_args: Vec<(SymId, VReg)>,
    },
    /// P4-1A: Read a compile-time const-generic integer bound on a `StructInstance` receiver (`self`).
    GetConstGeneric {
        dst: VReg,
        src: VReg,
        name: SymId,
    },
    ModuleCall {
        dst: VReg,
        module: BuiltinKind,
        method: SymId,
        args: Vec<VReg>,
        named_args: Vec<(SymId, VReg)>,
    },
    MethodCall {
        dst: VReg,
        receiver: VReg,
        method: SymId,
        args: Vec<VReg>,
        named_args: Vec<(SymId, VReg)>,
    },
    /// P6-1 / Foundation #2 Perceus/FBIP: Compile-time statically resolved nominal struct field
    /// projection. Carries the declaration `slot` index when statically resolved so VM execution
    /// reads/extracts directly from fixed-slot `StructFields` in $O(1)$ without hashing or string
    /// allocation, falling back to `field` name lookup if dynamic.
    ProjectField {
        dst: VReg,
        receiver: VReg,
        field: SymId,
        slot: Option<u32>,
    },
    Pipe {
        dst: VReg,
        lhs: VReg,
        rhs: VReg,
    },
    MatchPattern {
        dst_ok: VReg,
        val: VReg,
        pattern: CompiledPattern,
    },

    // Structured runtime constructs & top-level declarations
    Handle {
        dst: VReg,
        effect: SymId,
        body_fn: FnId,
        body_captures: Vec<CaptureSource>,
        handler_fn: FnId,
        handler_captures: Vec<CaptureSource>,
        auto_resume: bool,
    },
    Transaction {
        dst: VReg,
        body_fn: FnId,
        body_captures: Vec<CaptureSource>,
        comp_fn: FnId,
        comp_captures: Vec<CaptureSource>,
    },
    Parallel {
        dst: VReg,
        segments: Vec<ParallelSegment>,
    },
    Spawn {
        dst: VReg,
        target: ControlSpawnTarget,
    },
    Select {
        dst: VReg,
        arms: Vec<ControlSelectArm>,
    },
    /// Wave 3 Stage 3C: Execute `body_fn` with autograd tape recording suppressed.
    NoGrad {
        dst: VReg,
        body_fn: FnId,
        body_captures: Vec<CaptureSource>,
    },
    /// G2: Probe whether `src` is an ok/present value (`Result::Ok`, `Option::Some`, or non-nil)
    /// vs an early-return propagation value (`Result::Err`, `Option::None`, or `Nil`).
    TryProbe(VReg, VReg),
    /// G2: Unwrap payload from `Ok(v)` / `Some(v)` or pass through a verified non-nil value.
    TryUnwrap(VReg, VReg),
    /// G2: Register a zero-arg closure on the active frame's LIFO defer stack.
    PushDefer {
        fn_id: FnId,
        captures: Vec<CaptureSource>,
    },
    Import {
        path: String,
    },
    EvalAssert {
        name: SymId,
        given: VReg,
        expects: Vec<VReg>,
        tolerance: Option<f64>,
        replay_path: Option<String>,
    },
    Assert(VReg, VReg),
    Commit,
    Rollback,
    RegisterTypeAlias {
        name: SymId,
        target: String,
        dst: Option<GlobalSlot>,
    },
    RegisterEnum {
        name: SymId,
        type_params: Vec<SymId>,
        const_params: Vec<SymId>,
        const_shape_bindings: Vec<(SymId, SymId, usize, usize)>,
        variants: Vec<(SymId, Vec<String>)>,
        dst: Option<GlobalSlot>,
    },
    RegisterStruct {
        name: SymId,
        type_params: Vec<SymId>,
        const_params: Vec<SymId>,
        const_shape_bindings: Vec<(SymId, usize, usize)>,
        fields: Vec<ControlStructField>,
        dst: Option<GlobalSlot>,
    },
    RegisterTrait {
        name: SymId,
        type_params: Vec<SymId>,
        parents: Vec<SymId>,
        methods: Vec<ControlTraitMethod>,
        dst: Option<GlobalSlot>,
    },
    RegisterImpl {
        trait_name: Option<SymId>,
        trait_generics: Vec<String>,
        target_type: SymId,
        target_generics: Vec<String>,
        methods: Vec<ControlImplMethod>,
    },
    RegisterMacro {
        name: SymId,
        params: Vec<SymId>,
        body_fn: FnId,
        dst: Option<GlobalSlot>,
    },
    RegisterTask {
        name: SymId,
        params: Vec<SymId>,
        fn_id: FnId,
        dst: Option<GlobalSlot>,
    },
    /// P4-1B: Register a compiled first-class GPU `kernel` value in global/lexical scope.
    RegisterKernel {
        name: SymId,
        program: Box<crate::common::kernel_ir::KernelProgram>,
        dst: Option<GlobalSlot>,
    },
    /// Optional statement expression marker keeping last statement value live.
    KeepAlive(VReg),
}

impl ControlInst {
    /// Return the destination [`VReg`] written by this instruction, if any.
    pub fn dst(&self) -> Option<VReg> {
        match self {
            Self::Const(d, _)
            | Self::Copy(d, _)
            | Self::Unary(d, _, _)
            | Self::Binary(d, _, _, _)
            | Self::ListLit(d, _)
            | Self::DictLit(d, _)
            | Self::Quasiquote(d, _)
            | Self::MakeClosure { dst: d, .. }
            | Self::MakeDynTrait { dst: d, .. }
            | Self::LoadLocal(d, _)
            | Self::BorrowLocal(d, _)
            | Self::MoveLocal(d, _)
            | Self::IsMissingArg(d, _)
            | Self::LoadUpvalue(d, _)
            | Self::LoadGlobal(d, _)
            | Self::MoveGlobal(d, _)
            | Self::LoadDyn(d, _)
            | Self::Index(d, _, _)
            | Self::IndexAssign(d, _, _, _)
            | Self::TensorSlice { dst: d, .. }
            | Self::Call { dst: d, .. }
            | Self::CallGeneric { dst: d, .. }
            | Self::GetConstGeneric { dst: d, .. }
            | Self::ModuleCall { dst: d, .. }
            | Self::MethodCall { dst: d, .. }
            | Self::ProjectField { dst: d, .. }
            | Self::Pipe { dst: d, .. }
            | Self::MatchPattern { dst_ok: d, .. }
            | Self::Handle { dst: d, .. }
            | Self::Transaction { dst: d, .. }
            | Self::Parallel { dst: d, .. }
            | Self::Spawn { dst: d, .. }
            | Self::Select { dst: d, .. }
            | Self::NoGrad { dst: d, .. }
            | Self::TryProbe(d, _)
            | Self::TryUnwrap(d, _)
            | Self::Assert(d, _) => Some(*d),
            Self::StoreLocal(..)
            | Self::DropLocal(..)
            | Self::DropReg(..)
            | Self::FreshLocalCell(..)
            | Self::PushDefer { .. }
            | Self::StoreUpvalue(..)
            | Self::StoreGlobal(..)
            | Self::DefineDyn(..)
            | Self::AssignDyn(..)
            | Self::ExportGlobal(..)
            | Self::ExportDyn(..)
            | Self::Import { .. }
            | Self::EvalAssert { .. }
            | Self::Commit
            | Self::Rollback
            | Self::RegisterTypeAlias { .. }
            | Self::RegisterEnum { .. }
            | Self::RegisterStruct { .. }
            | Self::RegisterTrait { .. }
            | Self::RegisterImpl { .. }
            | Self::RegisterMacro { .. }
            | Self::RegisterTask { .. }
            | Self::RegisterKernel { .. }
            | Self::KeepAlive(..) => None,
        }
    }

    /// Collect every input [`VReg`] read by this instruction.
    pub fn input_regs(&self) -> Vec<VReg> {
        match self {
            Self::Const(..)
            | Self::MakeClosure { .. }
            | Self::LoadLocal(..)
            | Self::BorrowLocal(..)
            | Self::MoveLocal(..)
            | Self::DropLocal(..)
            | Self::DropReg(..)
            | Self::FreshLocalCell(..)
            | Self::IsMissingArg(..)
            | Self::LoadUpvalue(..)
            | Self::LoadGlobal(..)
            | Self::MoveGlobal(..)
            | Self::LoadDyn(..)
            | Self::ExportGlobal(..)
            | Self::ExportDyn(..)
            | Self::Import { .. }
            | Self::Commit
            | Self::Rollback
            | Self::RegisterTypeAlias { .. }
            | Self::RegisterEnum { .. }
            | Self::RegisterStruct { .. }
            | Self::RegisterTrait { .. }
            | Self::RegisterImpl { .. }
            | Self::RegisterMacro { .. }
            | Self::RegisterTask { .. }
            | Self::RegisterKernel { .. }
            | Self::Handle { .. }
            | Self::Transaction { .. }
            | Self::Parallel { .. }
            | Self::NoGrad { .. }
            | Self::PushDefer { .. } => Vec::new(),
            Self::Copy(_, s)
            | Self::Unary(_, _, s)
            | Self::TryProbe(_, s)
            | Self::TryUnwrap(_, s)
            | Self::MakeDynTrait { src: s, .. }
            | Self::GetConstGeneric { src: s, .. }
            | Self::ProjectField { receiver: s, .. }
            | Self::StoreLocal(_, s)
            | Self::StoreUpvalue(_, s)
            | Self::StoreGlobal(_, s)
            | Self::DefineDyn(_, s, _)
            | Self::AssignDyn(_, s)
            | Self::MatchPattern { val: s, .. }
            | Self::Assert(_, s)
            | Self::KeepAlive(s) => vec![*s],
            Self::Binary(_, l, _, r) | Self::Index(_, l, r) | Self::Pipe { lhs: l, rhs: r, .. } => {
                vec![*l, *r]
            }
            Self::IndexAssign(_, obj, idx, val) => vec![*obj, *idx, *val],
            Self::TensorSlice { target, axes, .. } => {
                let mut out = vec![*target];
                for ax in axes {
                    match ax {
                        ControlSliceAxis::Index(r) => out.push(*r),
                        ControlSliceAxis::Range { start, stop, step } => {
                            if let Some(r) = start {
                                out.push(*r);
                            }
                            if let Some(r) = stop {
                                out.push(*r);
                            }
                            if let Some(r) = step {
                                out.push(*r);
                            }
                        }
                        ControlSliceAxis::Ellipsis | ControlSliceAxis::NewAxis => {}
                    }
                }
                out
            }
            Self::ListLit(_, items) => items.clone(),
            Self::DictLit(_, pairs) => pairs.iter().map(|(_, r)| *r).collect(),
            Self::Quasiquote(_, segs) => segs
                .iter()
                .filter_map(|s| match s {
                    ControlQqSegment::Quote(_) => None,
                    ControlQqSegment::Unquote(r) | ControlQqSegment::UnquoteSplice(r) => Some(*r),
                })
                .collect(),
            Self::Call {
                target,
                args,
                named_args,
                ..
            }
            | Self::CallGeneric {
                target,
                args,
                named_args,
                ..
            } => {
                let mut out = Vec::new();
                if let CalleeTarget::Value(v) = target {
                    out.push(*v);
                }
                out.extend_from_slice(args);
                out.extend(named_args.iter().map(|(_, r)| *r));
                out
            }
            Self::ModuleCall {
                args, named_args, ..
            } => {
                let mut out = args.clone();
                out.extend(named_args.iter().map(|(_, r)| *r));
                out
            }
            Self::MethodCall {
                receiver,
                args,
                named_args,
                ..
            } => {
                let mut out = vec![*receiver];
                out.extend_from_slice(args);
                out.extend(named_args.iter().map(|(_, r)| *r));
                out
            }
            Self::EvalAssert { given, expects, .. } => {
                let mut out = vec![*given];
                out.extend_from_slice(expects);
                out
            }
            Self::Spawn { target, .. } => {
                let mut out = Vec::new();
                match target {
                    ControlSpawnTarget::Call {
                        target,
                        args,
                        named_args,
                    } => {
                        if let CalleeTarget::Value(v) = target {
                            out.push(*v);
                        }
                        out.extend_from_slice(args);
                        out.extend(named_args.iter().map(|(_, r)| *r));
                    }
                    ControlSpawnTarget::MethodCall {
                        receiver,
                        args,
                        named_args,
                        ..
                    } => {
                        out.push(*receiver);
                        out.extend_from_slice(args);
                        out.extend(named_args.iter().map(|(_, r)| *r));
                    }
                    ControlSpawnTarget::Callable(v) => out.push(*v),
                }
                out
            }
            Self::Select { arms, .. } => {
                let mut out = Vec::new();
                for arm in arms {
                    match arm {
                        ControlSelectArm::Recv { channel, .. } => out.push(*channel),
                        ControlSelectArm::Send { channel, value, .. } => {
                            out.push(*channel);
                            out.push(*value);
                        }
                        ControlSelectArm::Timeout { ms, .. } => out.push(*ms),
                        ControlSelectArm::Default { .. } => {}
                    }
                }
                out
            }
        }
    }

    /// Rewrite every [`VReg`] operand read or written by this instruction using `f`.
    pub fn remap_regs(&mut self, mut f: impl FnMut(VReg) -> VReg) {
        match self {
            Self::Const(d, _)
            | Self::LoadLocal(d, _)
            | Self::BorrowLocal(d, _)
            | Self::MoveLocal(d, _)
            | Self::IsMissingArg(d, _)
            | Self::LoadUpvalue(d, _)
            | Self::LoadGlobal(d, _)
            | Self::MoveGlobal(d, _)
            | Self::LoadDyn(d, _)
            | Self::MakeClosure { dst: d, .. }
            | Self::Handle { dst: d, .. }
            | Self::Transaction { dst: d, .. }
            | Self::Parallel { dst: d, .. }
            | Self::NoGrad { dst: d, .. } => {
                *d = f(*d);
            }
            Self::Copy(d, s)
            | Self::Unary(d, _, s)
            | Self::Assert(d, s)
            | Self::MakeDynTrait { dst: d, src: s, .. }
            | Self::GetConstGeneric { dst: d, src: s, .. }
            | Self::ProjectField {
                dst: d,
                receiver: s,
                ..
            } => {
                *d = f(*d);
                *s = f(*s);
            }
            Self::Binary(d, l, _, r)
            | Self::Pipe {
                dst: d,
                lhs: l,
                rhs: r,
            } => {
                *d = f(*d);
                *l = f(*l);
                *r = f(*r);
            }
            Self::Index(d, o, i) => {
                *d = f(*d);
                *o = f(*o);
                *i = f(*i);
            }
            Self::IndexAssign(d, o, i, v) => {
                *d = f(*d);
                *o = f(*o);
                *i = f(*i);
                *v = f(*v);
            }
            Self::TensorSlice { dst, target, axes } => {
                *dst = f(*dst);
                *target = f(*target);
                for ax in axes {
                    match ax {
                        ControlSliceAxis::Index(r) => *r = f(*r),
                        ControlSliceAxis::Range { start, stop, step } => {
                            if let Some(r) = start {
                                *r = f(*r);
                            }
                            if let Some(r) = stop {
                                *r = f(*r);
                            }
                            if let Some(r) = step {
                                *r = f(*r);
                            }
                        }
                        ControlSliceAxis::Ellipsis | ControlSliceAxis::NewAxis => {}
                    }
                }
            }
            Self::ListLit(d, items) => {
                *d = f(*d);
                for item in items {
                    *item = f(*item);
                }
            }
            Self::DictLit(d, pairs) => {
                *d = f(*d);
                for (_, r) in pairs {
                    *r = f(*r);
                }
            }
            Self::Quasiquote(d, segs) => {
                *d = f(*d);
                for s in segs {
                    match s {
                        ControlQqSegment::Quote(_) => {}
                        ControlQqSegment::Unquote(r) | ControlQqSegment::UnquoteSplice(r) => {
                            *r = f(*r);
                        }
                    }
                }
            }
            Self::StoreLocal(_, s)
            | Self::DropReg(s)
            | Self::StoreUpvalue(_, s)
            | Self::StoreGlobal(_, s)
            | Self::DefineDyn(_, s, _)
            | Self::AssignDyn(_, s)
            | Self::KeepAlive(s) => {
                *s = f(*s);
            }
            Self::MatchPattern { dst_ok, val, .. } => {
                *dst_ok = f(*dst_ok);
                *val = f(*val);
            }
            Self::TryProbe(d, s) | Self::TryUnwrap(d, s) => {
                *d = f(*d);
                *s = f(*s);
            }
            Self::Call {
                dst,
                target,
                args,
                named_args,
            }
            | Self::CallGeneric {
                dst,
                target,
                args,
                named_args,
                ..
            } => {
                *dst = f(*dst);
                if let CalleeTarget::Value(v) = target {
                    *v = f(*v);
                }
                for a in args {
                    *a = f(*a);
                }
                for (_, a) in named_args {
                    *a = f(*a);
                }
            }
            Self::ModuleCall {
                dst,
                args,
                named_args,
                ..
            } => {
                *dst = f(*dst);
                for a in args {
                    *a = f(*a);
                }
                for (_, a) in named_args {
                    *a = f(*a);
                }
            }
            Self::MethodCall {
                dst,
                receiver,
                args,
                named_args,
                ..
            } => {
                *dst = f(*dst);
                *receiver = f(*receiver);
                for a in args {
                    *a = f(*a);
                }
                for (_, a) in named_args {
                    *a = f(*a);
                }
            }
            Self::EvalAssert { given, expects, .. } => {
                *given = f(*given);
                for e in expects {
                    *e = f(*e);
                }
            }
            Self::Spawn { dst, target } => {
                *dst = f(*dst);
                match target {
                    ControlSpawnTarget::Call {
                        target,
                        args,
                        named_args,
                    } => {
                        if let CalleeTarget::Value(v) = target {
                            *v = f(*v);
                        }
                        for a in args {
                            *a = f(*a);
                        }
                        for (_, a) in named_args {
                            *a = f(*a);
                        }
                    }
                    ControlSpawnTarget::MethodCall {
                        receiver,
                        args,
                        named_args,
                        ..
                    } => {
                        *receiver = f(*receiver);
                        for a in args {
                            *a = f(*a);
                        }
                        for (_, a) in named_args {
                            *a = f(*a);
                        }
                    }
                    ControlSpawnTarget::Callable(v) => *v = f(*v),
                }
            }
            Self::Select { dst, arms } => {
                *dst = f(*dst);
                for arm in arms {
                    match arm {
                        ControlSelectArm::Recv { channel, .. } => *channel = f(*channel),
                        ControlSelectArm::Send { channel, value, .. } => {
                            *channel = f(*channel);
                            *value = f(*value);
                        }
                        ControlSelectArm::Timeout { ms, .. } => *ms = f(*ms),
                        ControlSelectArm::Default { .. } => {}
                    }
                }
            }
            Self::ExportGlobal(..)
            | Self::DropLocal(..)
            | Self::FreshLocalCell(..)
            | Self::PushDefer { .. }
            | Self::ExportDyn(..)
            | Self::Import { .. }
            | Self::Commit
            | Self::Rollback
            | Self::RegisterTypeAlias { .. }
            | Self::RegisterEnum { .. }
            | Self::RegisterStruct { .. }
            | Self::RegisterTrait { .. }
            | Self::RegisterImpl { .. }
            | Self::RegisterMacro { .. }
            | Self::RegisterTask { .. }
            | Self::RegisterKernel { .. } => {}
        }
    }

    /// Classify side-effect behavior conservatively for optimization soundness.
    pub fn purity(&self) -> Purity {
        match self {
            Self::Const(..)
            | Self::Copy(..)
            | Self::Unary(_, UnaryOp::Truthy | UnaryOp::Not, _)
            | Self::ListLit(..)
            | Self::DictLit(..)
            | Self::MakeDynTrait { .. } => Purity::Pure,
            Self::Unary(_, UnaryOp::Neg, _) => Purity::Fallible,
            Self::Binary(_, _, op, _) => match op {
                BinaryOp::Div | BinaryOp::Mod => Purity::Fallible,
                _ => Purity::Fallible,
            },
            Self::Index(..)
            | Self::IndexAssign(..)
            | Self::TensorSlice { .. }
            | Self::GetConstGeneric { .. }
            | Self::Quasiquote(..)
            | Self::TryProbe(..)
            | Self::TryUnwrap(..)
            | Self::Assert(..) => Purity::Fallible,
            Self::MatchPattern { .. }
            | Self::MakeClosure { .. }
            | Self::LoadLocal(..)
            | Self::BorrowLocal(..)
            | Self::MoveLocal(..)
            | Self::DropLocal(..)
            | Self::DropReg(..)
            | Self::FreshLocalCell(..)
            | Self::IsMissingArg(..)
            | Self::StoreLocal(..)
            | Self::LoadUpvalue(..)
            | Self::StoreUpvalue(..)
            | Self::LoadGlobal(..)
            | Self::MoveGlobal(..)
            | Self::StoreGlobal(..)
            | Self::LoadDyn(..)
            | Self::DefineDyn(..)
            | Self::AssignDyn(..)
            | Self::ExportGlobal(..)
            | Self::ExportDyn(..)
            | Self::Call { .. }
            | Self::ModuleCall { .. }
            | Self::MethodCall { .. }
            | Self::ProjectField { .. }
            | Self::Pipe { .. }
            | Self::Handle { .. }
            | Self::Transaction { .. }
            | Self::Parallel { .. }
            | Self::Spawn { .. }
            | Self::Select { .. }
            | Self::NoGrad { .. }
            | Self::PushDefer { .. }
            | Self::Import { .. }
            | Self::EvalAssert { .. }
            | Self::Commit
            | Self::Rollback
            | Self::RegisterTypeAlias { .. }
            | Self::RegisterEnum { .. }
            | Self::RegisterStruct { .. }
            | Self::RegisterTrait { .. }
            | Self::RegisterImpl { .. }
            | Self::RegisterMacro { .. }
            | Self::RegisterTask { .. }
            | Self::RegisterKernel { .. }
            | Self::CallGeneric { .. }
            | Self::KeepAlive(..) => Purity::Effectful,
        }
    }
}

/// Terminator of a [`BasicBlock`] in explicit CFG form.
#[derive(Debug, Clone)]
pub enum ControlTerminator {
    /// Unconditional branch to `target`, passing `args` into `target.params`.
    Jump { target: BlockId, args: Vec<VReg> },
    /// Conditional branch based on `cond` (already evaluated bool/value via truthiness).
    Branch {
        cond: VReg,
        then_bb: BlockId,
        then_args: Vec<VReg>,
        else_bb: BlockId,
        else_args: Vec<VReg>,
    },
    /// Return optional value from the current [`ControlFunction`].
    Return(Option<VReg>),
    /// Delimited algebraic effect yield: unwinds frames to nearest matching handler, captures
    /// continuation resuming at `resume_bb(reply)`, and invokes handler.
    Perform {
        effect: SymId,
        args: Vec<VReg>,
        resume_bb: BlockId,
    },
    /// Explicit tail-call terminator replacing the current frame on the heap frame stack.
    TailCall {
        target: CalleeTarget,
        args: Vec<VReg>,
    },
    /// VM execution halt signal.
    Halt(Option<VReg>),
    /// Dead/unreachable terminator following an unconditional return/break/continue.
    Unreachable,
}

impl ControlTerminator {
    /// List outgoing successor block IDs of this terminator.
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Self::Jump { target, .. } => vec![*target],
            Self::Branch {
                then_bb, else_bb, ..
            } => vec![*then_bb, *else_bb],
            Self::Perform { resume_bb, .. } => vec![*resume_bb],
            Self::Return(_) | Self::TailCall { .. } | Self::Halt(_) | Self::Unreachable => {
                Vec::new()
            }
        }
    }

    /// Collect input [`VReg`]s read by this terminator.
    pub fn input_regs(&self) -> Vec<VReg> {
        match self {
            Self::Jump { args, .. } => args.clone(),
            Self::Branch {
                cond,
                then_args,
                else_args,
                ..
            } => {
                let mut out = vec![*cond];
                out.extend_from_slice(then_args);
                out.extend_from_slice(else_args);
                out
            }
            Self::Return(r) | Self::Halt(r) => r.iter().copied().collect(),
            Self::Perform { args, .. } => args.clone(),
            Self::TailCall { target, args } => {
                let mut out = Vec::new();
                if let CalleeTarget::Value(v) = target {
                    out.push(*v);
                }
                out.extend_from_slice(args);
                out
            }
            Self::Unreachable => Vec::new(),
        }
    }

    /// Rewrite input [`VReg`]s of this terminator in place.
    pub fn remap_regs(&mut self, mut f: impl FnMut(VReg) -> VReg) {
        match self {
            Self::Jump { args, .. } => {
                for a in args {
                    *a = f(*a);
                }
            }
            Self::Branch {
                cond,
                then_args,
                else_args,
                ..
            } => {
                *cond = f(*cond);
                for a in then_args {
                    *a = f(*a);
                }
                for a in else_args {
                    *a = f(*a);
                }
            }
            Self::Return(Some(r)) | Self::Halt(Some(r)) => {
                *r = f(*r);
            }
            Self::Return(None) | Self::Halt(None) | Self::Unreachable => {}
            Self::Perform { args, .. } => {
                for a in args {
                    *a = f(*a);
                }
            }
            Self::TailCall { target, args } => {
                if let CalleeTarget::Value(v) = target {
                    *v = f(*v);
                }
                for a in args {
                    *a = f(*a);
                }
            }
        }
    }
}

/// Exact arbitrary-arity operand last-use bitset for Perceus / FBIP ownership transfer.
///
/// Stores `<= 64` operand bits inline in a single `u64` (zero heap allocation on virtually all
/// instructions and terminators) and transparently spills to `Box<[u64]>` when an instruction or
/// terminator has `> 64` input registers — guaranteeing uniform in-place ownership transfer at
/// every operand index with no 64-bit truncation or post-instruction fallback.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum KillMask {
    #[default]
    Empty,
    Inline(u64),
    Words(Box<[u64]>),
}

impl KillMask {
    #[inline]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Inline(w) => *w == 0,
            Self::Words(ws) => ws.iter().all(|&w| w == 0),
        }
    }

    #[inline]
    pub fn test(&self, bit: usize) -> bool {
        match self {
            Self::Empty => false,
            Self::Inline(w) => bit < 64 && ((*w >> bit) & 1) != 0,
            Self::Words(ws) => ws
                .get(bit / 64)
                .is_some_and(|w| ((*w >> (bit % 64)) & 1) != 0),
        }
    }

    #[inline]
    pub fn set(&mut self, bit: usize) {
        if bit < 64 {
            match self {
                Self::Empty => *self = Self::Inline(1u64 << bit),
                Self::Inline(w) => *w |= 1u64 << bit,
                Self::Words(ws) => {
                    if let Some(w) = ws.get_mut(0) {
                        *w |= 1u64 << bit;
                    } else {
                        *self = Self::Inline(1u64 << bit);
                    }
                }
            }
            return;
        }
        let word_idx = bit / 64;
        let bit_off = bit % 64;
        match self {
            Self::Empty => {
                let mut v = vec![0u64; word_idx + 1];
                v[word_idx] = 1u64 << bit_off;
                *self = Self::Words(v.into_boxed_slice());
            }
            Self::Inline(w0) => {
                let mut v = vec![0u64; word_idx + 1];
                v[0] = *w0;
                v[word_idx] = 1u64 << bit_off;
                *self = Self::Words(v.into_boxed_slice());
            }
            Self::Words(ws) => {
                if word_idx >= ws.len() {
                    let mut v = ws.to_vec();
                    v.resize(word_idx + 1, 0);
                    v[word_idx] |= 1u64 << bit_off;
                    *self = Self::Words(v.into_boxed_slice());
                } else {
                    ws[word_idx] |= 1u64 << bit_off;
                }
            }
        }
    }

    /// True if any set bit lies at index `>= bound`.
    pub fn has_bits_at_or_above(&self, bound: usize) -> bool {
        match self {
            Self::Empty => false,
            Self::Inline(w) => bound < 64 && (*w >> bound) != 0,
            Self::Words(ws) => {
                let first_word = bound / 64;
                let rem = bound % 64;
                if let Some(&w) = ws.get(first_word)
                    && (w >> rem) != 0
                {
                    return true;
                }
                let start = if rem == 0 { first_word } else { first_word + 1 };
                ws.get(start..)
                    .is_some_and(|tail| tail.iter().any(|&w| w != 0))
            }
        }
    }

    #[inline]
    pub fn words(&self) -> &[u64] {
        match self {
            Self::Empty => &[],
            Self::Inline(0) => &[],
            Self::Inline(w) => std::slice::from_ref(w),
            Self::Words(ws) => ws,
        }
    }

    pub fn from_words(mut words: Vec<u64>) -> Self {
        while words.last() == Some(&0) {
            words.pop();
        }
        match words.len() {
            0 => Self::Empty,
            1 => Self::Inline(words[0]),
            _ => Self::Words(words.into_boxed_slice()),
        }
    }
}
