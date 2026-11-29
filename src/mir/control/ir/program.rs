//! Control 函数/程序结构与 CFG 验证（BasicBlock / ControlFunction / ControlProgram / verify_program）。

use super::*;

/// One basic block in a [`ControlFunction`].
#[derive(Debug, Clone)]
pub struct BasicBlock {
    pub id: BlockId,
    pub params: Vec<VReg>,
    pub insts: Vec<ControlInst>,
    /// P6-1 Perceus/FBIP: either empty (unannotated) or 1:1 with `insts`. Bit `k` of
    /// `inst_kill_masks[pc]` is 1 iff the `k`-th register in `insts[pc].input_regs()` is the final
    /// live read of that `VReg` on all reachable paths and its final occurrence in `insts[pc]`.
    pub inst_kill_masks: Vec<KillMask>,
    /// P6-1 Perceus/FBIP: exact last-use ownership bitset for `terminator` register operands.
    pub term_kill_mask: KillMask,
    pub terminator: ControlTerminator,
}

/// One compiled callable unit (main script, task, closure, macro, handler, worker, etc.).
#[derive(Debug, Clone)]
pub struct ControlFunction {
    pub id: FnId,
    pub name: Option<SymId>,
    pub kind: FunctionKind,
    pub params: Vec<SymId>,
    /// Wave 3 Stage 3C: `param_has_default[i] == true` when parameter `i` has a default initializer
    /// lowered into the entry prologue via `IsMissingArg`.
    pub param_has_default: Vec<bool>,
    /// P6-1 Perceus/FBIP: `param_borrows[i] == true` when parameter `i` is statically inferred as
    /// read-only & non-escaping (borrowed rather than owned).
    pub param_borrows: Vec<bool>,
    pub upvalues: Vec<UpvalueDesc>,
    /// For `LocalSlot(i)`: true if an inner closure/handler captures it as a shared mutable cell.
    pub shared_locals: Vec<bool>,
    /// Mapping `LocalSlot(i) -> SymId` for runtime `eval` scope materialization and diagnostics.
    pub local_names: Vec<SymId>,
    pub n_locals: u16,
    pub n_regs: u32,
    pub blocks: Vec<BasicBlock>,
    pub entry: BlockId,
    /// For `HandleHandler`: optional slot where `k_param` (`"resume"`) is bound, plus positional
    /// slots for `__arg0..__argN` referenced inside this handler.
    pub handler_k_slot: Option<LocalSlot>,
    pub handler_arg_slots: Vec<Option<LocalSlot>>,
}

impl ControlFunction {
    /// Compute predecessor adjacency lists indexed by `BlockId`.
    pub fn predecessors(&self) -> Vec<Vec<BlockId>> {
        let mut preds = vec![Vec::new(); self.blocks.len()];
        for b in &self.blocks {
            for succ in b.terminator.successors() {
                if let Some(p) = preds.get_mut(succ.0 as usize)
                    && !p.contains(&b.id)
                {
                    p.push(b.id);
                }
            }
        }
        preds
    }

    /// Return reachable blocks in Reverse Post-Order starting at `self.entry`.
    pub fn rpo_order(&self) -> Vec<BlockId> {
        let mut visited = vec![false; self.blocks.len()];
        let mut post = Vec::new();
        // Iterative DFS to remain stack-safe even on large CFGs.
        let mut stack: Vec<(BlockId, usize)> = vec![(self.entry, 0)];
        if (self.entry.0 as usize) < visited.len() {
            visited[self.entry.0 as usize] = true;
        }
        while let Some(&(bid, next_idx)) = stack.last() {
            let succs = self.blocks[bid.0 as usize].terminator.successors();
            if next_idx < succs.len() {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
                let s = succs[next_idx];
                if let Some(v) = visited.get_mut(s.0 as usize)
                    && !*v
                {
                    *v = true;
                    stack.push((s, 0));
                }
            } else {
                stack.pop();
                post.push(bid);
            }
        }
        post.reverse();
        post
    }

    /// Compute immediate dominator (`idom[b] = Some(dom)` or `None` for entry/unreachable)
    /// using the iterative Cooper-Harvey-Kennedy algorithm on RPO.
    pub fn compute_idom(&self) -> Vec<Option<BlockId>> {
        let n = self.blocks.len();
        let preds = self.predecessors();
        let rpo = self.rpo_order();
        let mut rpo_num = vec![usize::MAX; n];
        for (idx, b) in rpo.iter().enumerate() {
            rpo_num[b.0 as usize] = idx;
        }
        let mut idom: Vec<Option<BlockId>> = vec![None; n];
        idom[self.entry.0 as usize] = Some(self.entry);

        let intersect = |mut b1: BlockId, mut b2: BlockId, idom: &[Option<BlockId>]| -> BlockId {
            while b1 != b2 {
                while rpo_num[b1.0 as usize] > rpo_num[b2.0 as usize] {
                    b1 = idom[b1.0 as usize].expect("reachable predecessor must have idom");
                }
                while rpo_num[b2.0 as usize] > rpo_num[b1.0 as usize] {
                    b2 = idom[b2.0 as usize].expect("reachable predecessor must have idom");
                }
            }
            b1
        };

        let mut changed = true;
        while changed {
            changed = false;
            for &b in &rpo {
                if b == self.entry {
                    continue;
                }
                let mut new_idom: Option<BlockId> = None;
                for &p in &preds[b.0 as usize] {
                    if idom[p.0 as usize].is_some() {
                        new_idom = Some(match new_idom {
                            None => p,
                            Some(cur) => intersect(p, cur, &idom),
                        });
                    }
                }
                if new_idom.is_some() && idom[b.0 as usize] != new_idom {
                    idom[b.0 as usize] = new_idom;
                    changed = true;
                }
            }
        }
        idom[self.entry.0 as usize] = None;
        idom
    }

    /// Return true if block `a` dominates block `b` using precomputed `idom`.
    pub fn dominates(&self, idom: &[Option<BlockId>], a: BlockId, mut b: BlockId) -> bool {
        if a == b {
            return true;
        }
        let mut steps = 0usize;
        while let Some(d) = idom[b.0 as usize] {
            if d == a {
                return true;
            }
            if d == b || steps > idom.len() {
                break;
            }
            b = d;
            steps += 1;
        }
        false
    }
}

/// Complete compiled program in canonical Control SSA IR.
#[derive(Debug, Clone)]
pub struct ControlProgram {
    pub symbols: SymbolTable,
    pub functions: Vec<ControlFunction>,
    pub entry: FnId,
    pub globals: Vec<GlobalMeta>,
    /// P6-1 Perceus/FBIP: whether `<main>`-private global slots must keep their values after
    /// `<main>` returns.
    ///
    /// `true` when an embedding environment captures the program globals after execution (the
    /// REPL copies every global of a chunk into the session environment; `eval` restores the
    /// caller's environment). `false` for scripts, AOT binaries and module initializers, whose
    /// globals are dead once `<main>` returns.
    ///
    /// This is exactly what decides whether the Perceus pass may transfer a private global's
    /// ownership out of its slot (`MoveGlobal`) at its last use — the difference between
    /// `let x = …; f(x)` reusing `x`'s buffer in place and cloning it.
    pub preserve_globals_at_exit: bool,
}

impl ControlProgram {
    /// Fetch function by [`FnId`].
    pub fn func(&self, id: FnId) -> &ControlFunction {
        &self.functions[id.0 as usize]
    }
}

/// Structurally verify CFG well-formedness, register bounds, block-argument arity,
/// and SSA dominance invariants across an entire [`ControlProgram`].
pub fn verify_program(prog: &ControlProgram) -> MoraResult<()> {
    if (prog.entry.0 as usize) >= prog.functions.len() {
        return Err(MoraError::Parse(format!(
            "ControlProgram entry {:?} out of range (len {})",
            prog.entry,
            prog.functions.len()
        )));
    }
    // P6-1 Perceus/FBIP: the `<main>`-private globals whose ownership may be transferred out
    // of their slot, and the subset that must survive `<main>` because the embedding
    // environment captures program globals after execution.
    let private_main_globals = crate::mir::control::liveness::compute_private_main_globals(prog);
    let exit_globals: HashSet<GlobalSlot> = if prog.preserve_globals_at_exit {
        private_main_globals.clone()
    } else {
        HashSet::new()
    };

    for (idx, func) in prog.functions.iter().enumerate() {
        if func.id.0 as usize != idx {
            return Err(MoraError::Parse(format!(
                "Function slot {idx} has mismatched id {:?}",
                func.id
            )));
        }
        verify_function(
            func,
            &prog.functions,
            &prog.symbols,
            prog.globals.len(),
            func.id == prog.entry,
            &private_main_globals,
            &exit_globals,
        )?;
    }
    Ok(())
}

fn verify_function(
    func: &ControlFunction,
    all_funcs: &[ControlFunction],
    symbols: &SymbolTable,
    n_globals: usize,
    is_main: bool,
    private_main_globals: &HashSet<GlobalSlot>,
    exit_globals: &HashSet<GlobalSlot>,
) -> MoraResult<()> {
    let n_funcs = all_funcs.len();
    let n_blocks = func.blocks.len();
    if (func.entry.0 as usize) >= n_blocks {
        return Err(MoraError::Parse(format!(
            "fn {:?}: entry block {:?} >= n_blocks {n_blocks}",
            func.id, func.entry
        )));
    }

    // Map each VReg definition to (BlockId, inst_position: Option<usize>) where None = BlockParam.
    let mut defs: HashMap<VReg, (BlockId, Option<usize>)> = HashMap::new();
    for (bidx, block) in func.blocks.iter().enumerate() {
        if block.id.0 as usize != bidx {
            return Err(MoraError::Parse(format!(
                "fn {:?}: block index {bidx} has id {:?}",
                func.id, block.id
            )));
        }
        for &p in &block.params {
            if p.0 >= func.n_regs {
                return Err(MoraError::Parse(format!(
                    "fn {:?} {:?}: param reg {:?} >= n_regs {}",
                    func.id, block.id, p, func.n_regs
                )));
            }
            if defs.insert(p, (block.id, None)).is_some() {
                return Err(MoraError::Parse(format!(
                    "fn {:?} {:?}: duplicate SSA definition of {:?}",
                    func.id, block.id, p
                )));
            }
        }
        for (iidx, inst) in block.insts.iter().enumerate() {
            if let Some(d) = inst.dst() {
                if d.0 >= func.n_regs {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?}: dst reg {:?} >= n_regs {}",
                        func.id, block.id, d, func.n_regs
                    )));
                }
                if defs.insert(d, (block.id, Some(iidx))).is_some() {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?}: duplicate SSA definition of {:?}",
                        func.id, block.id, d
                    )));
                }
            }
            verify_inst_slots(inst, func, n_funcs, n_globals)?;
        }
        // Check terminator block targets and block-argument arity
        match &block.terminator {
            ControlTerminator::Jump { target, args } => {
                check_edge_args(func, block.id, *target, args)?;
            }
            ControlTerminator::Branch {
                then_bb,
                then_args,
                else_bb,
                else_args,
                ..
            } => {
                check_edge_args(func, block.id, *then_bb, then_args)?;
                check_edge_args(func, block.id, *else_bb, else_args)?;
            }
            ControlTerminator::Perform { resume_bb, .. } => {
                let target_bb = func.blocks.get(resume_bb.0 as usize).ok_or_else(|| {
                    MoraError::Parse(format!(
                        "fn {:?} {:?}: perform target {:?} OOB",
                        func.id, block.id, resume_bb
                    ))
                })?;
                if target_bb.params.len() != 1 {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?}: perform resume_bb {:?} must accept 1 reply param, got {}",
                        func.id,
                        block.id,
                        resume_bb,
                        target_bb.params.len()
                    )));
                }
            }
            ControlTerminator::Return(_)
            | ControlTerminator::TailCall { .. }
            | ControlTerminator::Halt(_)
            | ControlTerminator::Unreachable => {}
        }
    }

    // Verify dominance over reachable blocks.
    let idom = func.compute_idom();
    let rpo = func.rpo_order();
    let reachable: HashSet<BlockId> = rpo.into_iter().collect();

    // Queue reachability double check vs rpo
    let mut seen = HashSet::new();
    let mut q = VecDeque::from([func.entry]);
    seen.insert(func.entry);
    while let Some(b) = q.pop_front() {
        for s in func.blocks[b.0 as usize].terminator.successors() {
            if seen.insert(s) {
                q.push_back(s);
            }
        }
    }
    if seen.len() != reachable.len() {
        return Err(MoraError::Parse(format!(
            "fn {:?}: RPO/BFS reachability mismatch",
            func.id
        )));
    }

    for &bid in &reachable {
        let block = &func.blocks[bid.0 as usize];
        if !block.inst_kill_masks.is_empty() && block.inst_kill_masks.len() != block.insts.len() {
            return Err(MoraError::Parse(format!(
                "fn {:?} {:?}: inst_kill_masks len {} != insts len {}",
                func.id,
                bid,
                block.inst_kill_masks.len(),
                block.insts.len()
            )));
        }
        for (iidx, inst) in block.insts.iter().enumerate() {
            if let ControlInst::DropReg(r) = inst
                && r.0 >= func.n_regs
            {
                return Err(MoraError::Parse(format!(
                    "fn {:?} {:?}: DropReg {:?} >= n_regs {}",
                    func.id, bid, r, func.n_regs
                )));
            }
            for used in inst.input_regs() {
                check_dominance(func, &idom, &defs, used, bid, Some(iidx))?;
            }
        }
        for used in block.terminator.input_regs() {
            check_dominance(func, &idom, &defs, used, bid, None)?;
        }
    }

    verify_perceus_kills(func, &reachable)?;
    verify_perceus_project_fields(func, &reachable)?;
    verify_perceus_slot_moves(
        func,
        all_funcs,
        symbols,
        &reachable,
        is_main,
        private_main_globals,
        exit_globals,
    )?;
    Ok(())
}

/// P6-1 Perceus/FBIP soundness verifier for destructive in-place `ProjectField` reads.
///
/// `VmEngine` extracts nominal fields out of a uniquely owned `StructInstance` in place even
/// before the receiver's last use so coalesced sibling projections (`p.a`, `p.b`) remain $O(1)$
/// in any field order. That mutation is sound iff a `ProjectField` whose `receiver` stays live
/// after `pc` never escapes the basic block and is only followed in the same block by sibling
/// `ProjectField`s projecting strictly distinct fields.
fn verify_perceus_project_fields(
    func: &ControlFunction,
    reachable: &HashSet<BlockId>,
) -> MoraResult<()> {
    use crate::mir::control::liveness;

    let has_project = func.blocks.iter().any(|b| {
        b.insts
            .iter()
            .any(|i| matches!(i, ControlInst::ProjectField { .. }))
    });
    if !has_project {
        return Ok(());
    }

    let live_in = liveness::compute_vreg_live_in(func, reachable);
    for &bid in reachable {
        let block = &func.blocks[bid.0 as usize];
        let mut live_out: HashSet<VReg> = HashSet::new();
        for succ in block.terminator.successors() {
            if reachable.contains(&succ) {
                let sblk = &func.blocks[succ.0 as usize];
                for &r in &live_in[succ.0 as usize] {
                    if !sblk.params.contains(&r) {
                        live_out.insert(r);
                    }
                }
            }
        }
        let term_inputs = block.terminator.input_regs();
        let mut live = live_out.clone();
        for &r in &term_inputs {
            live.insert(r);
        }

        for (pc, inst) in block.insts.iter().enumerate().rev() {
            if let ControlInst::DropReg(r) = inst {
                live.remove(r);
                continue;
            }
            if let Some(d) = inst.dst() {
                live.remove(&d);
            }
            if let ControlInst::ProjectField {
                receiver, field, ..
            } = inst
                && live.contains(receiver)
            {
                if live_out.contains(receiver) || term_inputs.contains(receiver) {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?} pc {pc}: ProjectField receiver {:?} escapes block after destructive projection",
                        func.id, bid, receiver
                    )));
                }
                for (next_pc, later) in block.insts.iter().enumerate().skip(pc + 1) {
                    if matches!(later, ControlInst::DropReg(r) if r == receiver) {
                        break;
                    }
                    if !later.input_regs().contains(receiver) {
                        continue;
                    }
                    match later {
                        ControlInst::ProjectField {
                            receiver: r2,
                            field: f2,
                            ..
                        } if r2 == receiver && f2 != field => {}
                        ControlInst::ProjectField { field: f2, .. } if f2 == field => {
                            return Err(MoraError::Parse(format!(
                                "fn {:?} {:?} pc {pc}: duplicate ProjectField of field {:?} on receiver {:?} at pc {next_pc}",
                                func.id, bid, field, receiver
                            )));
                        }
                        _ => {
                            return Err(MoraError::Parse(format!(
                                "fn {:?} {:?} pc {pc}: ProjectField receiver {:?} used by non-projection instruction at pc {next_pc}",
                                func.id, bid, receiver
                            )));
                        }
                    }
                }
            }
            for r in inst.input_regs() {
                live.insert(r);
            }
        }
    }
    Ok(())
}

/// P6-1 Perceus/FBIP soundness verifier for storage-slot ownership transfers.
///
/// A `MoveLocal` / `MoveGlobal` destructively clears the slot it reads, and a `DropLocal`
/// clears it outright — so each of them may only fire on a slot that is dead on every reachable
/// path. The liveness is re-derived here with the very same analysis the optimizer used
/// (`liveness::compute_slot_liveness`), which makes an unsound transfer a compile-time error
/// instead of a silently dropped value at runtime.
fn verify_perceus_slot_moves(
    func: &ControlFunction,
    all_funcs: &[ControlFunction],
    symbols: &SymbolTable,
    reachable: &HashSet<BlockId>,
    is_main: bool,
    private_main_globals: &HashSet<GlobalSlot>,
    exit_globals: &HashSet<GlobalSlot>,
) -> MoraResult<()> {
    use crate::mir::control::liveness;

    let has_slot_move = func.blocks.iter().any(|b| {
        b.insts.iter().any(|i| {
            matches!(
                i,
                ControlInst::MoveLocal(..)
                    | ControlInst::BorrowLocal(..)
                    | ControlInst::MoveGlobal(..)
                    | ControlInst::DropLocal(_)
            )
        })
    });
    if !has_slot_move {
        return Ok(());
    }

    let eligible_local = |s: LocalSlot| -> bool {
        (s.0 as usize) < (func.n_locals as usize)
            && !func
                .shared_locals
                .get(s.0 as usize)
                .copied()
                .unwrap_or(false)
            && !func
                .param_borrows
                .get(s.0 as usize)
                .copied()
                .unwrap_or(false)
    };
    // Same exit seed as the optimizer: only `<main>` can own a `<main>`-private global.
    let no_exit_globals: HashSet<GlobalSlot> = HashSet::new();
    let exit_seed: &HashSet<GlobalSlot> = if is_main {
        exit_globals
    } else {
        &no_exit_globals
    };
    let live =
        liveness::compute_slot_liveness(func, &eligible_local, private_main_globals, exit_seed);

    for &bid in reachable {
        let block = &func.blocks[bid.0 as usize];
        let local_out = &live.local_live_out[bid.0 as usize];
        let global_out = &live.global_live_out[bid.0 as usize];
        for (pc, inst) in block.insts.iter().enumerate() {
            match inst {
                ControlInst::BorrowLocal(dst, s) => {
                    // Find every use of `dst` across the function: all must live at a single
                    // borrowing consumer (`Call`, `MethodCall`, or `TailCall` terminator) strictly
                    // after `pc` in `block`, validated by `liveness::is_valid_borrow_*`.
                    let mut consumer_pc: Option<usize> = None;
                    for &ubid in reachable {
                        let ub = &func.blocks[ubid.0 as usize];
                        if ub.terminator.input_regs().contains(dst) {
                            if ubid != bid
                                || !liveness::is_valid_borrow_terminator(
                                    &ub.terminator,
                                    *dst,
                                    all_funcs,
                                )
                            {
                                return Err(MoraError::Parse(format!(
                                    "fn {:?} {:?} pc {pc}: BorrowLocal reg {:?} escapes into non-borrowing terminator",
                                    func.id, bid, dst
                                )));
                            }
                            if consumer_pc.replace(ub.insts.len()).is_some() {
                                return Err(MoraError::Parse(format!(
                                    "fn {:?} {:?} pc {pc}: BorrowLocal reg {:?} used by multiple consumers",
                                    func.id, bid, dst
                                )));
                            }
                        }
                        for (upc, uinst) in ub.insts.iter().enumerate() {
                            if !uinst.input_regs().contains(dst) {
                                continue;
                            }
                            if ubid != bid || upc <= pc {
                                return Err(MoraError::Parse(format!(
                                    "fn {:?} {:?} pc {pc}: BorrowLocal reg {:?} used outside following block consumer",
                                    func.id, bid, dst
                                )));
                            }
                            if consumer_pc.replace(upc).is_some_and(|prev| prev != upc) {
                                return Err(MoraError::Parse(format!(
                                    "fn {:?} {:?} pc {pc}: BorrowLocal reg {:?} used by multiple instructions",
                                    func.id, bid, dst
                                )));
                            }
                            if !liveness::is_valid_borrow_inst(uinst, *dst, all_funcs, symbols) {
                                return Err(MoraError::Parse(format!(
                                    "fn {:?} {:?} pc {pc}: BorrowLocal reg {:?} passed to non-borrowing consumer",
                                    func.id, bid, dst
                                )));
                            }
                        }
                    }
                    let Some(upc) = consumer_pc else {
                        return Err(MoraError::Parse(format!(
                            "fn {:?} {:?} pc {pc}: unused BorrowLocal reg {:?}",
                            func.id, bid, dst
                        )));
                    };
                    let end_excl = upc.saturating_add(1).min(block.insts.len());
                    for inner in &block.insts[pc + 1..end_excl] {
                        if liveness::inst_clobbers_local(inner, *s) {
                            return Err(MoraError::Parse(format!(
                                "fn {:?} {:?} pc {pc}: slot {:?} clobbered before BorrowLocal consumer at pc {upc}",
                                func.id, bid, s
                            )));
                        }
                    }
                }
                ControlInst::MoveLocal(_, s) => {
                    let after = liveness::local_live_after(block, pc, local_out, &eligible_local);
                    if after.contains(s) {
                        return Err(MoraError::Parse(format!(
                            "fn {:?} {:?} pc {pc}: MoveLocal on still-live local slot {:?}",
                            func.id, bid, s
                        )));
                    }
                }
                ControlInst::MoveGlobal(_, g) => {
                    if !is_main {
                        return Err(MoraError::Parse(format!(
                            "fn {:?} {:?} pc {pc}: MoveGlobal is only allowed in <main>",
                            func.id, bid
                        )));
                    }
                    if !private_main_globals.contains(g) {
                        return Err(MoraError::Parse(format!(
                            "fn {:?} {:?} pc {pc}: MoveGlobal on non-private global {:?}",
                            func.id, bid, g
                        )));
                    }
                    let after =
                        liveness::global_live_after(block, pc, global_out, private_main_globals);
                    if after.contains(g) {
                        return Err(MoraError::Parse(format!(
                            "fn {:?} {:?} pc {pc}: MoveGlobal on still-live global {:?}",
                            func.id, bid, g
                        )));
                    }
                }
                ControlInst::DropLocal(s)
                    if liveness::local_live_after(block, pc, local_out, &eligible_local)
                        .contains(s) =>
                {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?} pc {pc}: DropLocal on still-live local slot {:?}",
                        func.id, bid, s
                    )));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// P6-1 Perceus/FBIP soundness verifier: ensures no `inst_kill_masks` / `term_kill_mask` bit kills
/// a `VReg` that is still live on any reachable path, and no `DropReg` drops a live `VReg`.
fn verify_perceus_kills(func: &ControlFunction, reachable: &HashSet<BlockId>) -> MoraResult<()> {
    use crate::mir::control::liveness;

    let any_annotated = func.blocks.iter().any(|b| {
        !b.inst_kill_masks.is_empty()
            || !b.term_kill_mask.is_empty()
            || b.insts
                .iter()
                .any(|inst| matches!(inst, ControlInst::DropReg(_)))
    });
    if !any_annotated {
        return Ok(());
    }

    let live_in = liveness::compute_vreg_live_in(func, reachable);

    for &bid in reachable {
        let block = &func.blocks[bid.0 as usize];
        let mut live: HashSet<VReg> = HashSet::new();
        for succ in block.terminator.successors() {
            if reachable.contains(&succ) {
                let sblk = &func.blocks[succ.0 as usize];
                for &r in &live_in[succ.0 as usize] {
                    if !sblk.params.contains(&r) {
                        live.insert(r);
                    }
                }
            }
        }

        // Verify terminator kill mask against the exact shared `compute_terminator_kill_mask` oracle.
        let tmask = &block.term_kill_mask;
        if !tmask.is_empty() {
            let max_valid =
                liveness::compute_terminator_kill_mask(func, bid, reachable, &live_in, &live);
            let t_inputs = block.terminator.input_regs();
            if tmask.has_bits_at_or_above(t_inputs.len()) {
                return Err(MoraError::Parse(format!(
                    "fn {:?} {:?}: term_kill_mask has out-of-range bits (len {})",
                    func.id,
                    bid,
                    t_inputs.len()
                )));
            }
            for (i, &r) in t_inputs.iter().enumerate() {
                if tmask.test(i) && !max_valid.test(i) {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?}: terminator reg {:?} (operand {i}) killed while still live",
                        func.id, bid, r
                    )));
                }
            }
        }

        for r in block.terminator.input_regs() {
            live.insert(r);
        }

        for (pc, inst) in block.insts.iter().enumerate().rev() {
            let imask = block.inst_kill_masks.get(pc);
            if let ControlInst::DropReg(r) = inst {
                if imask.is_some_and(|m| !m.is_empty()) {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?} pc {pc}: DropReg must have empty kill_mask",
                        func.id, bid
                    )));
                }
                if live.contains(r) {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?} pc {pc}: DropReg on live reg {:?}",
                        func.id, bid, r
                    )));
                }
                live.remove(r);
                continue;
            }
            if let Some(d) = inst.dst() {
                live.remove(&d);
            }
            let inputs = inst.input_regs();
            if let Some(m) = imask
                && m.has_bits_at_or_above(inputs.len())
            {
                return Err(MoraError::Parse(format!(
                    "fn {:?} {:?} pc {pc}: inst_kill_mask has out-of-range bits",
                    func.id, bid
                )));
            }
            for (k, &r) in inputs.iter().enumerate().rev() {
                if imask.is_some_and(|m| m.test(k)) && live.contains(&r) {
                    return Err(MoraError::Parse(format!(
                        "fn {:?} {:?} pc {pc}: Perceus use-after-move on reg {:?}",
                        func.id, bid, r
                    )));
                }
                live.insert(r);
            }
        }
    }
    Ok(())
}

fn check_edge_args(
    func: &ControlFunction,
    from: BlockId,
    target: BlockId,
    args: &[VReg],
) -> MoraResult<()> {
    let target_bb = func.blocks.get(target.0 as usize).ok_or_else(|| {
        MoraError::Parse(format!(
            "fn {:?} {:?}: jump target {:?} OOB",
            func.id, from, target
        ))
    })?;
    if args.len() != target_bb.params.len() {
        return Err(MoraError::Parse(format!(
            "fn {:?} {:?} -> {:?}: edge passes {} args, block expects {}",
            func.id,
            from,
            target,
            args.len(),
            target_bb.params.len()
        )));
    }
    Ok(())
}

fn check_dominance(
    func: &ControlFunction,
    idom: &[Option<BlockId>],
    defs: &HashMap<VReg, (BlockId, Option<usize>)>,
    reg: VReg,
    use_bb: BlockId,
    use_inst: Option<usize>,
) -> MoraResult<()> {
    let &(def_bb, def_inst) = defs.get(&reg).ok_or_else(|| {
        MoraError::Parse(format!(
            "fn {:?} {:?}: use of undefined reg {:?}",
            func.id, use_bb, reg
        ))
    })?;
    if def_bb == use_bb {
        match (def_inst, use_inst) {
            (None, _) => Ok(()),
            (Some(di), Some(ui)) if di < ui => Ok(()),
            (Some(_), None) => Ok(()),
            (Some(di), Some(ui)) => Err(MoraError::Parse(format!(
                "fn {:?} {:?}: reg {:?} used at inst {ui} before definition at inst {di}",
                func.id, use_bb, reg
            ))),
        }
    } else if func.dominates(idom, def_bb, use_bb) {
        Ok(())
    } else {
        Err(MoraError::Parse(format!(
            "fn {:?}: def of {:?} in {:?} does not dominate use in {:?}",
            func.id, reg, def_bb, use_bb
        )))
    }
}

fn verify_inst_slots(
    inst: &ControlInst,
    func: &ControlFunction,
    n_funcs: usize,
    n_globals: usize,
) -> MoraResult<()> {
    match inst {
        ControlInst::LoadLocal(_, l)
        | ControlInst::BorrowLocal(_, l)
        | ControlInst::MoveLocal(_, l)
        | ControlInst::DropLocal(l)
        | ControlInst::FreshLocalCell(l)
        | ControlInst::IsMissingArg(_, l)
        | ControlInst::StoreLocal(l, _) => {
            if l.0 >= func.n_locals {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: local slot {:?} >= n_locals {}",
                    func.id, l, func.n_locals
                )));
            }
            if matches!(
                inst,
                ControlInst::MoveLocal(_, _)
                    | ControlInst::BorrowLocal(_, _)
                    | ControlInst::DropLocal(_)
            ) && func
                .shared_locals
                .get(l.0 as usize)
                .copied()
                .unwrap_or(false)
            {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: MoveLocal/BorrowLocal/DropLocal forbidden on shared local {:?}",
                    func.id, l
                )));
            }
            if matches!(
                inst,
                ControlInst::MoveLocal(_, _)
                    | ControlInst::DropLocal(_)
                    | ControlInst::StoreLocal(_, _)
                    | ControlInst::FreshLocalCell(_)
            ) && func
                .param_borrows
                .get(l.0 as usize)
                .copied()
                .unwrap_or(false)
            {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: MoveLocal/DropLocal/StoreLocal/FreshLocalCell forbidden on borrowed parameter {:?}",
                    func.id, l
                )));
            }
        }
        ControlInst::MatchPattern { pattern, .. } => {
            for (idx, &borrowed) in func.param_borrows.iter().enumerate() {
                if borrowed
                    && crate::mir::control::liveness::pattern_mentions_local(
                        pattern,
                        LocalSlot(idx as u16),
                    )
                {
                    return Err(MoraError::Parse(format!(
                        "fn {:?}: MatchPattern binding forbidden on borrowed parameter LocalSlot({idx})",
                        func.id
                    )));
                }
            }
        }
        ControlInst::LoadUpvalue(_, u) | ControlInst::StoreUpvalue(u, _) => {
            if (u.0 as usize) >= func.upvalues.len() {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: upvalue {:?} >= upvalues {}",
                    func.id,
                    u,
                    func.upvalues.len()
                )));
            }
        }
        ControlInst::LoadGlobal(_, g)
        | ControlInst::MoveGlobal(_, g)
        | ControlInst::StoreGlobal(g, _)
        | ControlInst::ExportGlobal(g) => {
            if (g.0 as usize) >= n_globals {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: global {:?} >= globals {n_globals}",
                    func.id, g
                )));
            }
        }
        ControlInst::MakeClosure { fn_id, .. } => {
            if (fn_id.0 as usize) >= n_funcs {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: closure fn {:?} OOB",
                    func.id, fn_id
                )));
            }
        }
        ControlInst::Handle {
            body_fn,
            handler_fn,
            ..
        } => {
            if (body_fn.0 as usize) >= n_funcs || (handler_fn.0 as usize) >= n_funcs {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: handle sub-function OOB",
                    func.id
                )));
            }
        }
        ControlInst::Transaction {
            body_fn, comp_fn, ..
        } => {
            if (body_fn.0 as usize) >= n_funcs || (comp_fn.0 as usize) >= n_funcs {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: transaction sub-function OOB",
                    func.id
                )));
            }
        }
        ControlInst::RegisterTask { fn_id, .. } if (fn_id.0 as usize) >= n_funcs => {
            return Err(MoraError::Parse(format!(
                "fn {:?}: task fn {:?} OOB",
                func.id, fn_id
            )));
        }
        ControlInst::NoGrad { body_fn, .. } => {
            if (body_fn.0 as usize) >= n_funcs {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: no_grad body fn {:?} OOB",
                    func.id, body_fn
                )));
            }
        }
        ControlInst::PushDefer { fn_id, .. } => {
            if (fn_id.0 as usize) >= n_funcs {
                return Err(MoraError::Parse(format!(
                    "fn {:?}: defer fn {:?} OOB",
                    func.id, fn_id
                )));
            }
        }
        ControlInst::RegisterStruct { fields, .. } => {
            for f in fields {
                if let Some(df) = f.default_fn
                    && (df.0 as usize) >= n_funcs
                {
                    return Err(MoraError::Parse(format!(
                        "fn {:?}: struct field default fn {:?} OOB",
                        func.id, df
                    )));
                }
            }
        }
        ControlInst::RegisterTrait { methods, .. } => {
            for m in methods {
                if let Some(df) = m.default_fn
                    && (df.0 as usize) >= n_funcs
                {
                    return Err(MoraError::Parse(format!(
                        "fn {:?}: trait default fn {:?} OOB",
                        func.id, df
                    )));
                }
            }
        }
        ControlInst::RegisterImpl { methods, .. } => {
            for m in methods {
                if (m.fn_id.0 as usize) >= n_funcs {
                    return Err(MoraError::Parse(format!(
                        "fn {:?}: impl method fn {:?} OOB",
                        func.id, m.fn_id
                    )));
                }
            }
        }
        ControlInst::Select { arms, .. } => {
            for arm in arms {
                let body_fn = match arm {
                    ControlSelectArm::Recv { body_fn, .. }
                    | ControlSelectArm::Send { body_fn, .. }
                    | ControlSelectArm::Timeout { body_fn, .. }
                    | ControlSelectArm::Default { body_fn, .. } => *body_fn,
                };
                if (body_fn.0 as usize) >= n_funcs {
                    return Err(MoraError::Parse(format!(
                        "fn {:?}: select arm fn {:?} OOB",
                        func.id, body_fn
                    )));
                }
            }
        }
        _ => {}
    }
    Ok(())
}
