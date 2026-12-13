//! Lexical hygiene for instantiated HIR templates.
//!
//! The checker and lowering consume names directly, so scope stamps alone are
//! not enough. This pass gives every template-local binder a source-unspellable
//! gensym and rewrites only references resolved to that binder. Call-site
//! arguments are spliced afterwards and therefore retain caller identity.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::hir::{
    HirCallee, HirExpr, HirExprKind, HirImplMethod, HirMatchArm, HirParam, HirPattern, HirPlace,
    HirSelectArm, HirSliceAxis, HirSpawnTarget, HirStmt, HirStmtKind, HirTraitMethod, MacroScopeId,
    NodeIdRef,
};

pub(super) const MAX_TEMPLATE_DEPTH: usize = 512;

const PARAM_PREFIX: &str = "$mora_param_";

#[derive(Debug, Clone)]
enum Binding {
    Local(String),
    Param(usize),
    Global(String),
}

pub(super) struct Hygiene {
    scopes: Vec<HashMap<String, Binding>>,
    scope: MacroScopeId,
    next: u32,
    definition_bindings: HashSet<String>,
    macro_names: HashSet<String>,
    caller_mode: bool,
    top_level_renames: HashSet<String>,
}

impl Hygiene {
    pub(super) fn new(
        params: &[String],
        scope: MacroScopeId,
        definition_bindings: HashSet<String>,
        binding_renames: BTreeMap<String, String>,
        macro_names: HashSet<String>,
    ) -> Self {
        let mut base = HashMap::new();
        for name in &definition_bindings {
            let target = binding_renames
                .get(name)
                .cloned()
                .unwrap_or_else(|| name.clone());
            base.insert(name.clone(), Binding::Global(target));
        }
        for (index, param) in params.iter().enumerate() {
            base.insert(param.clone(), Binding::Param(index));
        }
        Self {
            scopes: vec![base],
            scope,
            next: 0,
            definition_bindings,
            macro_names,
            caller_mode: false,
            top_level_renames: HashSet::new(),
        }
    }

    fn new_caller(
        scope: MacroScopeId,
        protected: HashSet<String>,
        top_level_renames: HashSet<String>,
    ) -> Self {
        let mut base = HashMap::new();
        for name in &top_level_renames {
            base.insert(name.clone(), Binding::Global(name.clone()));
        }
        Self {
            scopes: vec![base],
            scope,
            next: 0,
            definition_bindings: protected,
            macro_names: HashSet::new(),
            caller_mode: true,
            top_level_renames,
        }
    }

    fn fresh(&mut self, original: &str) -> String {
        let prefix = if self.caller_mode {
            "$mora_caller"
        } else {
            "$mora_macro"
        };
        let name = format!("{prefix}_{}_{}_{}", self.scope.get(), self.next, original);
        self.next += 1;
        name
    }

    fn param_name(index: usize) -> String {
        format!("{PARAM_PREFIX}{index}")
    }

    pub(super) fn param_index(name: &str) -> Option<usize> {
        name.strip_prefix(PARAM_PREFIX)?.parse().ok()
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }

    fn bind(&mut self, original: &str) -> String {
        let at_top_level = self.scopes.len() == 1;
        let shadows_top_level = at_top_level && self.scopes[0].contains_key(original);
        let rename = !self.caller_mode
            || shadows_top_level
            || (self.definition_bindings.contains(original)
                && (!at_top_level || self.top_level_renames.contains(original)));
        let fresh = if rename {
            self.fresh(original)
        } else {
            original.to_string()
        };
        self.scopes
            .last_mut()
            .expect("hygiene always has a base scope")
            .insert(original.to_string(), Binding::Local(fresh.clone()));
        fresh
    }

    fn reference(&mut self, name: &str) -> String {
        match self.lookup(name) {
            Some(Binding::Local(fresh)) => fresh,
            Some(Binding::Param(index)) => Self::param_name(index),
            Some(Binding::Global(target)) => target,
            None if self.caller_mode => name.to_string(),
            None => self.fresh(name),
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn is_global_callee(&self, name: &str) -> bool {
        self.macro_names.contains(name) || crate::common::builtins::lookup_builtin(name).is_some()
    }

    pub(super) fn stmt(&mut self, stmt: &mut HirStmt) {
        match &mut stmt.kind {
            HirStmtKind::Block(stmts) => {
                self.push_scope();
                for stmt in stmts {
                    self.stmt(stmt);
                }
                self.pop_scope();
            }
            HirStmtKind::Let {
                mutable: _,
                name,
                value,
                init_body,
                ..
            } => {
                if let Some(value) = value {
                    self.expr(value);
                }
                let fresh = self.bind(name);
                *name = fresh;
                if let Some(body) = init_body {
                    self.stmt(body);
                }
            }
            HirStmtKind::Assign { target, value } => {
                self.place(target);
                self.expr(value);
            }
            HirStmtKind::FnDef {
                name, params, body, ..
            } => {
                let fresh = self.bind(name);
                *name = fresh;
                self.push_scope();
                self.params_list(params);
                self.stmt(body);
                self.pop_scope();
            }
            HirStmtKind::Loop {
                var,
                iterable,
                body,
                ..
            } => {
                self.expr(iterable);
                self.push_scope();
                *var = self.bind(var);
                self.stmt(body);
                self.pop_scope();
            }
            HirStmtKind::While { cond, body, .. } => {
                self.expr(cond);
                self.stmt(body);
            }
            HirStmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            HirStmtKind::StructDef { fields, .. } => {
                for field in fields {
                    if let Some(default) = &mut field.default {
                        self.expr(default);
                    }
                }
            }
            HirStmtKind::TraitDef { methods, .. } => {
                for method in methods {
                    self.trait_method(method);
                }
            }
            HirStmtKind::ImplDef { methods, .. } => {
                for method in methods {
                    self.impl_method(method);
                }
            }
            HirStmtKind::KernelDef {
                params,
                shared,
                body,
                ..
            } => {
                self.push_scope();
                for param in params {
                    param.name = self.bind(&param.name);
                }
                for shared in shared {
                    shared.name = self.bind(&shared.name);
                }
                for stmt in body {
                    self.stmt(stmt);
                }
                self.pop_scope();
            }
            HirStmtKind::NoGrad { body }
            | HirStmtKind::Defer { body }
            | HirStmtKind::Parallel { body }
            | HirStmtKind::Worker { body, .. } => self.stmt(body),
            HirStmtKind::Public { decl, .. } => self.stmt(decl),
            HirStmtKind::Transaction { body, compensation } => {
                self.push_scope();
                self.stmt(body);
                self.stmt(compensation);
                self.pop_scope();
            }
            HirStmtKind::Eval { given, expects, .. } => {
                self.expr(given);
                for expected in expects {
                    self.expr(expected);
                }
            }
            HirStmtKind::Aggregate { value, .. } => self.expr(value),
            HirStmtKind::Select { arms } => {
                for arm in arms {
                    self.select_arm(arm);
                }
            }
            HirStmtKind::Expr(expr) => self.expr(expr),
            HirStmtKind::Break { .. }
            | HirStmtKind::Continue { .. }
            | HirStmtKind::TypeAlias { .. }
            | HirStmtKind::EnumDef { .. }
            | HirStmtKind::Module(_)
            | HirStmtKind::Use(_)
            | HirStmtKind::MacroDef { .. }
            | HirStmtKind::EffectSig { .. }
            | HirStmtKind::Commit
            | HirStmtKind::Rollback => {}
        }
    }

    fn params_list(&mut self, params: &mut [HirParam]) {
        for param in params {
            if let Some(default) = &mut param.default {
                self.expr(default);
            }
            param.name = self.bind(&param.name);
        }
    }

    fn trait_method(&mut self, method: &mut HirTraitMethod) {
        self.push_scope();
        self.params_list(&mut method.params);
        if let Some(body) = &mut method.default_body {
            self.stmt(body);
        }
        self.pop_scope();
    }

    fn impl_method(&mut self, method: &mut HirImplMethod) {
        self.push_scope();
        self.params_list(&mut method.params);
        self.stmt(&mut method.body);
        self.pop_scope();
    }

    fn select_arm(&mut self, arm: &mut HirSelectArm) {
        match arm {
            HirSelectArm::Recv {
                binding,
                channel,
                body,
                ..
            } => {
                self.expr(channel);
                self.push_scope();
                if let Some(binding) = binding {
                    *binding = self.bind(binding);
                }
                self.stmt(body);
                self.pop_scope();
            }
            HirSelectArm::Send {
                channel,
                value,
                body,
                ..
            } => {
                self.expr(channel);
                self.expr(value);
                self.stmt(body);
            }
            HirSelectArm::Timeout { ms, body, .. } => {
                self.expr(ms);
                self.stmt(body);
            }
            HirSelectArm::Default { body, .. } => self.stmt(body),
        }
    }

    fn place(&mut self, place: &mut HirPlace) {
        match place {
            HirPlace::Local(name) => *name = self.reference(name),
            HirPlace::Field { object, .. } => self.place(object),
            HirPlace::Index { object, index } => {
                self.place(object);
                self.expr(index);
            }
        }
    }

    fn expr(&mut self, expr: &mut HirExpr) {
        match &mut expr.kind {
            HirExprKind::Literal(_) => {}
            HirExprKind::Variable(name) => *name = self.reference(name),
            HirExprKind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => {
                self.callee(callee);
                for arg in args {
                    self.expr(arg);
                }
                for (_, arg) in named_args {
                    self.expr(arg);
                }
            }
            HirExprKind::MethodCall {
                receiver,
                args,
                named_args,
                ..
            } => {
                self.expr(receiver);
                for arg in args {
                    self.expr(arg);
                }
                for (_, arg) in named_args {
                    self.expr(arg);
                }
            }
            HirExprKind::Closure { params, body, .. } => {
                self.push_scope();
                self.params_list(params);
                self.stmt(body);
                self.pop_scope();
            }
            HirExprKind::Match { scrutinee, arms } => {
                self.expr(scrutinee);
                for arm in arms {
                    self.match_arm(arm);
                }
            }
            HirExprKind::Unpack {
                bindings,
                body,
                else_branch,
            } => {
                for binding in &mut *bindings {
                    self.expr(&mut binding.scrutinee);
                }
                self.push_scope();
                for binding in bindings {
                    binding.var = self.bind(&binding.var);
                }
                self.stmt(body);
                if let Some(branch) = else_branch {
                    self.stmt(branch);
                }
                self.pop_scope();
            }
            HirExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.expr(cond);
                self.stmt(then_branch);
                if let Some(branch) = else_branch {
                    self.stmt(branch);
                }
            }
            HirExprKind::Or { left, right }
            | HirExprKind::And { left, right }
            | HirExprKind::Pipe { left, right } => {
                self.expr(left);
                self.expr(right);
            }
            HirExprKind::List(items) | HirExprKind::Tuple(items) => {
                for item in items {
                    self.expr(item);
                }
            }
            HirExprKind::Dict(entries) => {
                for (key, value) in entries {
                    self.expr(key);
                    self.expr(value);
                }
            }
            HirExprKind::Index { object, index } => {
                self.expr(object);
                self.expr(index);
            }
            HirExprKind::Field { object, .. } => self.expr(object),
            HirExprKind::DynTrait { expr, .. }
            | HirExprKind::NumericCast { expr, .. }
            | HirExprKind::Try { expr } => self.expr(expr),
            HirExprKind::TensorSlice { target, axes } => {
                self.expr(target);
                for axis in axes {
                    match axis {
                        HirSliceAxis::Index(index) => self.expr(index),
                        HirSliceAxis::Range { start, stop, step } => {
                            if let Some(start) = start {
                                self.expr(start);
                            }
                            if let Some(stop) = stop {
                                self.expr(stop);
                            }
                            if let Some(step) = step {
                                self.expr(step);
                            }
                        }
                        HirSliceAxis::Ellipsis | HirSliceAxis::NewAxis => {}
                    }
                }
            }
            HirExprKind::Perform { args, .. } => {
                for arg in args {
                    self.expr(arg);
                }
            }
            HirExprKind::Handle {
                body,
                handler,
                k_param,
                ..
            } => {
                self.stmt(body);
                self.push_scope();
                *k_param = self.bind(k_param);
                self.stmt(handler);
                self.pop_scope();
            }
            HirExprKind::Quasiquote { segments } => {
                for segment in segments {
                    self.expr(segment);
                }
            }
            HirExprKind::Spawn { target } => match target {
                HirSpawnTarget::Call {
                    callee,
                    args,
                    named_args,
                } => {
                    self.callee(callee);
                    for arg in args {
                        self.expr(arg);
                    }
                    for (_, arg) in named_args {
                        self.expr(arg);
                    }
                }
                HirSpawnTarget::MethodCall {
                    receiver,
                    args,
                    named_args,
                    ..
                } => {
                    self.expr(receiver);
                    for arg in args {
                        self.expr(arg);
                    }
                    for (_, arg) in named_args {
                        self.expr(arg);
                    }
                }
                HirSpawnTarget::Expr(expr) => self.expr(expr),
            },
            HirExprKind::Block(body) => self.stmt(body),
        }
    }

    fn callee(&mut self, callee: &mut HirCallee) {
        match callee {
            HirCallee::Name(name) | HirCallee::GenericName { name, .. } => {
                match self.lookup(name) {
                    Some(Binding::Local(fresh)) => *name = fresh.clone(),
                    Some(Binding::Param(index)) => *name = Self::param_name(index),
                    Some(Binding::Global(target)) => *name = target.clone(),
                    None if self.caller_mode => {}
                    None if self.is_global_callee(name) => {}
                    None => *name = self.fresh(name),
                }
            }
            HirCallee::Var(name) => *name = self.reference(name),
            HirCallee::Method(_, _) => {}
            HirCallee::Evaluated(expr) => self.expr(expr),
            HirCallee::Builtin(_) => {}
        }
    }

    fn match_arm(&mut self, arm: &mut HirMatchArm) {
        self.push_scope();
        self.pattern(&mut arm.pattern);
        if let Some(guard) = &mut arm.guard {
            self.expr(guard);
        }
        self.stmt(&mut arm.body);
        self.pop_scope();
    }

    fn pattern(&mut self, pattern: &mut HirPattern) {
        match pattern {
            HirPattern::Wildcard | HirPattern::Literal(_) => {}
            HirPattern::Variable(name) => *name = self.bind(name),
            HirPattern::Tuple(patterns) => {
                for pattern in patterns {
                    self.pattern(pattern);
                }
            }
            HirPattern::List { head, tail } => {
                self.pattern(head);
                self.pattern(tail);
            }
            HirPattern::ListVec { elements, rest } => {
                for pattern in elements {
                    self.pattern(pattern);
                }
                if let Some(rest) = rest {
                    self.pattern(rest);
                }
            }
            HirPattern::Dict { required, .. } => {
                for (_, pattern) in required {
                    self.pattern(pattern);
                }
            }
            HirPattern::TypeAscription { name, pattern, .. } => {
                *name = self.bind(name);
                self.pattern(pattern);
            }
            HirPattern::Variant { fields, .. } => {
                for field in fields {
                    self.pattern(field);
                }
            }
            HirPattern::Struct { fields, .. } => {
                for (_, field) in fields {
                    self.pattern(field);
                }
            }
        }
    }
}

pub(super) struct CallerDeconfliction {
    pub export_aliases: BTreeMap<String, String>,
    pub binding_renames: BTreeMap<NodeIdRef, (String, String)>,
}

pub(super) fn deconflict_caller(
    stmts: &mut [HirStmt],
    protected: HashSet<String>,
    top_level_renames: HashSet<String>,
    scope: MacroScopeId,
) -> CallerDeconfliction {
    let mut hygiene = Hygiene::new_caller(scope, protected, top_level_renames);
    let mut export_aliases = BTreeMap::new();
    let mut binding_renames = BTreeMap::new();
    for stmt in stmts {
        let previous = declaration_name(stmt).map(str::to_string);
        let previous_id = stmt.id();
        let public_names = export_names(stmt);
        hygiene.stmt(stmt);
        if let Some(previous) = previous
            && let Some(current) = declaration_name(stmt)
        {
            let renamed = previous != current;
            binding_renames.insert(previous_id, (previous, current.to_string()));
            if renamed && let Some(public) = public_names.into_iter().next() {
                export_aliases.insert(current.to_string(), public);
            }
        }
    }
    CallerDeconfliction {
        export_aliases,
        binding_renames,
    }
}

fn declaration_name(stmt: &HirStmt) -> Option<&str> {
    match &stmt.kind {
        HirStmtKind::Public { decl, .. } => declaration_name(decl),
        HirStmtKind::Let { name, .. }
        | HirStmtKind::FnDef { name, .. }
        | HirStmtKind::StructDef { name, .. }
        | HirStmtKind::EnumDef { name, .. }
        | HirStmtKind::TraitDef { name, .. }
        | HirStmtKind::TypeAlias { name, .. }
        | HirStmtKind::EffectSig { name, .. }
        | HirStmtKind::Worker { name, .. }
        | HirStmtKind::KernelDef { name, .. }
        | HirStmtKind::MacroDef { name, .. } => Some(name),
        _ => None,
    }
}

fn export_names(stmt: &HirStmt) -> Vec<String> {
    match &stmt.kind {
        HirStmtKind::Public { names, .. } => names.clone(),
        _ => Vec::new(),
    }
}
