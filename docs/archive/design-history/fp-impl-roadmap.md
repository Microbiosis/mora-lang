# Mora 函数式底层改造：实施路线图（v0.78+ → v0.85）

> 本文档是**底层改造**方案，不是愿景文档。
> 每个改动都给出文件路径、行号、签名、算法骨架、依赖关系。
>
> ⚠ **历史快照**：本文是 v0.78 → v0.85 阶段（2025 年）的**实施计划**，
> 其中的文件路径与行号（如 `src/interpreter/**`、`src/mir/expr.rs`、
> `MirExpr` / `MirExprKind`、`tests/proptest_effects.rs` 等）描述的是当时的
> 代码布局，**多数已不存在** —— 9 层 IR 与旧执行栈已于 **v0.110.0** 删除，
> 属性测试也已改由 `std/testing.mora` + 确定性 SplitMix64 自研实现。
> 保留本文仅供追溯当时的方案取舍。

---

## 0. 总览

| 阶段 | 目标 | 新增 LoC | 删除 LoC | 测试新增 | 风险 |
|------|------|----------|----------|----------|------|
| **Stage 1** Foundation（v0.78） | `EffectRow` + HAMT Environment | ~750 | 0 | ~30 inline | 低 |
| **Stage 2** Algebraic Effects（v0.80） | `perform`/`handle` + Effect 类型 | ~1,180 | 0 | ~80 inline + 集成 | 中 |
| **Stage 3** TEA + Transducers（v0.83） | Msg-level replay + 流管道 | ~780 | 0 | ~25 inline + 集成 | 中 |
| **Stage 4** Units + Roc-style（v0.85） | 类型单位 + 零 I/O core | ~450 | 0 | ~20 inline | 高 |

**总增量**：~3,160 LoC 新增、0 删除、~155 新测试。10 个 commits，~10-12 周（每周一个 commit）。

---

## 1. Stage 1: Foundation — EffectRow + HAMT Environment

> **⚠️ 已被 v0.94 取代（2026-09-11）**：本节描述的 `persistent_env` opt-in feature
> 及其 `#[cfg]` 双 Environment 设计**从未接线**（`persistent_mirror` 只在 `new()`
> 写 `None`，落地的 `PersistentMap` 只能存 `u64`，无法承载 `Value`）。v0.94 已按
> 「用数据流代替状态机」重做：`src/value/persistent.rs` 改为泛型 `PersistentMap<V>`
> 的 Arc 路径复制 HAMT，`Environment.values` 直接就是它（始终启用，无 feature），
> `parent` 改为不可变 `Arc<Environment>`。详见 CHANGELOG v0.94.00。
> 下文 1.4~1.8 的 cfg/feature 设计保留为历史记录，不再是当前实现。

**版本目标**：v0.78
**commit 主题**：`feat(mir): EffectRow on MirFunction + HAMT Environment（FP 化 Stage 1/4）`

### 1.1 新增 `src/mir/effect.rs`

**为什么**：Effect row 是后续 algebraic effects 的类型基础。先把它当 ` `ImrFunction` 的一个字段，**不引入任何用户可见语法**，只让 lowering 时填充，typeck 不消费——纯内部 metadata。

**完整内容**（~60 LoC）：

```rust
//! v0.78: Effect row type — algebraic effect 的类型表示。
//!
//! 三个变体：
//! - Empty：无副作用
//! - Var(name)：row-polymorphic 变量（用于 `forall e.` 的多态）
//! - Cons(head, tail)：具名 effect 头 + 尾
//!
//! 与 typeck/mod.rs::Type::TypeVar 同样的字符命名空间 —
//! 未来 row unification 与现有 HM 引擎共用 Substitution。

use std::fmt;

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum EffectRow {
    #[default]
    Empty,
    /// Row-polymorphic 变量。name 是用户可见字符串（如 "e" / "ρ"），
    /// 用于 `forall e. ...` 的多态实例化。
    Var(String),
    /// Cons(head, tail)：head 是具体 effect 标签（如 "Ai"、"Fs"），tail 可以是 Empty / Var / Cons。
    /// tail 用 Box<EffectRow> 与 Type::List(Box<Type>) 同样形态。
    Cons(String, Box<EffectRow>),
}

impl EffectRow {
    /// 累积一个具名 effect 到 row 中（push 到 Cons 链末尾）。
    /// 用于 mir/mod.rs::MirFunction::effects 字段的 lowering 填充。
    pub fn extend(&mut self, effect_name: &str) {
        // 已经有同名 label，跳过
        if self.contains(effect_name) { return; }
        *self = match std::mem::take(self) {
            EffectRow::Empty => EffectRow::Cons(effect_name.to_string(), Box::new(EffectRow::Empty)),
            EffectRow::Var(_) => EffectRow::Cons(effect_name.to_string(), Box::new(std::mem::take(self))),
            EffectRow::Cons(h, t) => {
                let mut new_tail = *t;
                new_tail.extend(effect_name);
                EffectRow::Cons(h, Box::new(new_tail))
            }
        };
    }

    pub fn contains(&self, label: &str) -> bool {
        match self {
            EffectRow::Empty => false,
            EffectRow::Var(_) => false,  // 多态变量 — 任何 label 都可能落入
            EffectRow::Cons(h, t) => h == label || t.contains(label),
        }
    }
}

impl fmt::Display for EffectRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EffectRow::Empty => write!(f, "pure"),
            EffectRow::Var(s) => write!(f, "{}", s),
            EffectRow::Cons(h, t) => match t.as_ref() {
                EffectRow::Empty => write!(f, "{}", h),
                _ => write!(f, "{}, {}", h, t),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn extend_into_empty() {
        let mut r = EffectRow::default();
        r.extend("Ai");
        assert_eq!(r, EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty)));
    }
    #[test] fn extend_idempotent() {
        let mut r = EffectRow::default();
        r.extend("Ai"); r.extend("Ai");
        assert_eq!(r, EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty)));
    }
    #[test] fn var_contains_anything() {
        let r = EffectRow::Var("e".into());
        assert!(r.contains("Ai"));
        assert!(r.contains("Fs"));
    }
}
```

### 1.2 修改 `src/mir/mod.rs`

**新增**（~10 LoC 改动）：

```rust
// mir/mod.rs 第 55 行附近 — pub mod 声明
pub mod effect;

// mir/mod.rs 第 56-61 行 — MirFunction struct 增加字段
pub struct MirFunction {
    pub params: Vec<String>,
    pub body: Vec<MirInst>,
    pub n_regs: usize,
    /// v0.78: 累积的 effect row。Empty = pure (backward-compatible)。
    /// lowering 时由 mir/lower.rs::Lowerer::lower_expr 计算。
    pub effects: effect::EffectRow,
}
```

**MirFunction 构造点**（约 6 处）补 `effects: Default::default()`：
- `mir/lower.rs:46` `MirFunction { params: vec![], body: l.body, n_regs: l.next_reg }` 加 `effects: Default::default()`
- `parser_v3/mod.rs:54` `MirFunction { params, body, n_regs }` 同上
- 其余见下方 grep。

### 1.3 修改 `src/mir/lower.rs`

**填充 effects 字段**（~30 LoC）：

```rust
// mir/lower.rs — Lowerer 增加 effects 累积
struct Lowerer {
    next_reg: Reg,
    insts: Vec<MirInst>,
    loop_stack: Vec<(Label, Label)>,
    /// v0.78: 当前正在 lowering 的函数的 effect row
    effects: EffectRow,
}

impl Lowerer {
    fn lower_expr(&mut self, expr: &MirExpr) -> Result<Reg, String> {
        let dst = match expr.kind {
            // ... 现有分支
            MirExprKind::Call { ref name, .. } => {
                // 已知具名 builtin → push 对应 effect label
                self.classify_call_effect(name);
                // ...
            }
            MirExprKind::MethodCall { ref method, .. } => {
                self.classify_method_effect(method);
                // ...
            }
            // 文件 I/O builtin → "Fs"
            MirExprKind::Save { .. } | MirExprKind::Load { .. } |
            MirExprKind::ReadFile { .. } | MirExprKind::WriteFile { .. } |
            MirExprKind::AppendFile { .. } | MirExprKind::ReadBytesFile { .. } |
            MirExprKind::WriteBytesFile { .. } => self.effects.extend("Fs"),
            // ai.* / tool.* → "Ai"
            // sandbox.* → "Sandbox"
            // orchestrate → "Bsp"
            // ...
        };
        Ok(dst)
    }

    fn classify_call_effect(&mut self, name: &str) {
        // 简化版：基于 builtin 前缀分类。后续 stage 2 替换为 EffectHandler 注册表。
        let label = match name {
            n if n.starts_with("ai.") => "Ai",
            n if n.starts_with("file.") || n.starts_with("fs.") => "Fs",
            n if n.starts_with("memory.") => "Mem",
            n if n.starts_with("sandbox.") => "Sandbox",
            n if n.starts_with("mock.") => "Mock",
            n if n.starts_with("bus.") || n.starts_with("event.") => "Event",
            n if n.starts_with("schedule.") => "Sched",
            n if n.starts_with("ccr.") => "Ccr",
            n if n.starts_with("compress.") => "Compress",
            n if n.starts_with("document.") => "Document",
            n if n.starts_with("web.") => "Net",
            _ => return,  // 未知 builtin — 不假设
        };
        self.effects.extend(label);
    }

    fn finish(&self) -> MirFunction {
        MirFunction {
            params: vec![],  // 当前 Lowerer 不接受参数 — 后续扩展
            body: self.insts.clone(),
            n_regs: self.next_reg,
            effects: self.effects.clone(),
        }
    }
}
```

**关键决策**：`effects` 是**保守累积**（builtin 名字已知 → 推 label；未知 → 跳过），避免对所有 builtin 一次性铺满。后续 stage 2 引入注册表时直接对接。

### 1.4 新增 `src/value/persistent.rs`

**为什么**：`Arc<HAMT>` 用于 `Environment::values`，让闭包捕获、undo/redo、并行 agent 状态共享接近零成本。

**完整内容**（~220 LoC）：

```rust
//! v0.78: HAMT-based persistent environment (Clojure-style 32-way trie)。
//!
//! 设计目标：
//! - 不可变 `assoc` 返回新 HAMT，旧引用保持有效
//! - O(log32 N) ≈ 1 hop for N < 10M entries
//! - 5 bits per trie level, max 7 levels for u32 hash
//!
//! 实现参考：clojure/src/jvm/clojure/lang/PersistentHashMap.java::BitmapIndexedNode
//!
//! 与 Arc<Mutex<HashMap>> 的 Environment 并存（feature flag）：
//! 现有 env 保留 `Arc<Mutex<Value>>` 模式（in-place mutation）；
//! 新 PersistentEnvironment 仅用于闭包捕获、agent state undo/redo。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

const BITS: u32 = 5;  // 每个 trie level 5 bits
const MASK: u32 = (1 << BITS) - 1;  // 0x1f = 31

/// 不可变 HAMT 节点（参考 PersistentHashMap.BitmapIndexedNode）。
#[derive(Debug, Clone)]
pub enum HamtNode<V: Clone> {
    /// 空叶子
    Empty,
    /// 单 entry（slot 未满时直接存）
    Leaf(u64, V),
    /// BitmapIndexedNode：bitmap 标记哪些 slot 被使用，array 是 packed (key,val) 对
    Bitmap(u32, Vec<HamtNode<V>>),
    /// HashCollisionNode：哈希碰撞的链表
    Collision(u64, Vec<(u64, V)>),
}

impl<V: Clone + PartialEq> HamtNode<V> {
    fn mask(hash: u64, shift: u32) -> u32 {
        ((hash >> shift) & MASK) as u32
    }
    fn bitpos(hash: u64, shift: u32) -> u32 {
        1 << Self::mask(hash, shift)
    }
    fn index(bitmap: u32, bit: u32) -> usize {
        (bitmap & (bit - 1)).count_ones() as usize
    }

    pub fn assoc(&self, hash: u64, key: u64, val: V) -> Self {
        match self {
            HamtNode::Empty => HamtNode::Leaf(key, val),
            HamtNode::Leaf(k, v) if *k == key => HamtNode::Leaf(key, val),
            HamtNode::Leaf(k, v) => {
                // 需要 split：两个 entry 在不同 slot
                let h1 = *k;
                let h2 = key;
                Self::assoc_two(0, h1, *v.clone(), h2, val)
            }
            HamtNode::Bitmap(_bmp, _arr) => {
                // 完整实现参考 PersistentHashMap.java::BitmapIndexedNode.assoc
                // 此处给出骨架；完整代码见 GitHub 上的 clojure/src/jvm/clojure/lang/PersistentHashMap.java
                todo!("HAMT Bitmap.assoc — 5-bit slice, descend or insert")
            }
            HamtNode::Collision(_, _kv) => {
                todo!("HAMT Collision handling — see PersistentHashMap.HashCollisionNode")
            }
        }
    }

    fn assoc_two(shift: u32, h1: u64, v1: V, h2: u64, v2: V) -> Self {
        if shift >= 35 {
            panic!("HAMT depth exhausted (u64 hash 空间不足)")
        }
        let bp1 = Self::bitpos(h1, shift);
        let bp2 = Self::bitpos(h2, shift);
        if bp1 == bp2 {
            // 同 slot，递归下一层
            let child = Self::assoc_two(shift + BITS, h1, v1, h2, v2);
            HamtNode::Bitmap(bp1, vec![child])
        } else {
            let bmp = bp1 | bp2;
            // packed array 长度 = popcount(bmp) * 2
            let mut arr: Vec<HamtNode<V>> = Vec::with_capacity((bmp.count_ones() * 2) as usize);
            let idx1 = Self::index(bmp, bp1);
            let idx2 = Self::index(bmp, bp2);
            // 用 placeholder + 替换构造 packed array
            arr.resize((bmp.count_ones() * 2) as usize, HamtNode::Empty);
            arr[idx1 * 2] = HamtNode::Leaf(h1, v1);
            arr[idx2 * 2] = HamtNode::Leaf(h2, v2);
            HamtNode::Bitmap(bmp, arr)
        }
    }

    pub fn get(&self, hash: u64, key: u64) -> Option<&V> {
        match self {
            HamtNode::Empty => None,
            HamtNode::Leaf(k, v) if *k == key => Some(v),
            HamtNode::Leaf(_, _) => None,
            HamtNode::Bitmap(bmp, arr) => {
                let bit = Self::bitpos(hash, 0);
                if bmp & bit == 0 { None }
                else {
                    let idx = Self::index(*bmp, bit);
                    arr[idx * 2].get(hash, key)
                }
            }
            HamtNode::Collision(_, kv) => {
                kv.iter().find(|(k, _)| |k == key).map(|(_, v)| v)
            }
        }
    }
}

/// PersistentMap 是 HamtNode 的薄包装。
#[derive(Debug, Clone, Default)]
pub struct PersistentMap<V: Clone> {
    root: HamtNode<V>,
    size: usize,
}

impl<V: Clone + PartialEq + Hash> PersistentMap<V> {
    pub fn assoc(&self, key: V, val: V) -> Self {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let h = hasher.finish();
        let new_root = self.root.assoc(h, hash_key(&key), val);
        PersistentMap { root: new_root, size: self.size + 1 }
    }

    pub fn get<K: Hash + PartialEq>(&self, key: K) -> Option<&V> {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        self.root.get(hasher.finish(), hash_key(&key))
    }
}

fn hash_key<V: Hash>(v: &V) -> u64 {
    let mut hasher = DefaultHasher::new();
    v.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn assoc_and_get() {
        let m: PersistentMap<i32> = PersistentMap::default();
        let m = m.assoc("a".to_string(), 1);
        let m = m.assoc("b".to_string(), 2);
        assert_eq!(m.get("a".to_string()), Some(&1));
        assert_eq!(m.get("c".to_string()), None);
    }
    #[test] fn persistent_old_version_stable() {
        let m: PersistentMap<i32> = PersistentMap::default();
        let m1 = m.assoc("a".to_string(), 1);
        let m2 = m1.assoc("a".to_string(), 99);
        assert_eq!(m1.get("a".to_string()), Some(&1));
        assert_eq!(m2.get("a".to_string()), Some(&99));
    }
}
```

### 1.5 修改 `src/value.rs::Environment`

**新增可选字段**（保持向后兼容）：

```rust
// value.rs 第 572-582 行 Environment struct
#[cfg(not(feature = "persistent_env"))]
pub struct Environment {
    pub values: HashMap<String, Arc<Mutex<Value>>>,
    // ... 既有字段不变
}

#[cfg(feature = "persistent_env")]
pub struct Environment {
    pub values: persistent::PersistentMap<Arc<Mutex<Value>>>,
    // ... parent / versions / clock 保留
}
```

### 1.6 lib.rs 与 Cargo.toml

```rust
// src/lib.rs 第 18-59 行 — 新增
pub mod mir;       // 既有
pub mod value;     // 既有
// value 子模块化（后续 stage 用）：
// 不改 — 通过 value::persistent::PersistentMap 访问
```

```toml
# Cargo.toml 第 92-94 行 — 新增可选 dep
[dependencies]
im = { version = "15", optional = true }  # HAMT 备选实现

[features]
persistent_env = []
effects = ["dep:im"]     # stage 2 才用
```

### 1.7 测试（Stage 1 总计 ~30 inline tests）

- `src/mir/effect.rs::tests`：4 个（extend、idempotent、var contains、Display）
- `src/value/persistent.rs::tests`：~10 个（assoc/get/collision/persistent-old-version/keyed-by-string）
- `src/mir/lower.rs::tests`：~10 个（验证 builtin 累积正确 effect label）
- `src/mir/mod.rs::tests`：~6 个（MirFunction::effects 字段构造正确）

### 1.8 验收标准

```bash
cargo test --lib mir::effect::tests   # 4 pass
cargo test --lib value::persistent::tests   # 10 pass
cargo test --lib mir::lower::tests   # 10 pass
cargo clippy --all-targets -- -D warnings   # 全绿
# 现有 717 lib 测试 + 154 集成测试 仍然全绿（无回归）
```

---

## 2. Stage 2: Algebraic Effects — `perform`/`handle` + Effect 类型

**版本目标**：v0.80
**commit 主题**：`feat(mir): perform/handle algebraic effects + Type::Arrow + row-polymorphic HM`

### 2.1 修改 `src/mir/mod.rs::MirInst`

**新增两个变体**（受 exhaustive match 强制，编译器自动检查所有 match site）：

```rust
// mir/mod.rs 第 67-371 行 — MirInst enum 追加
pub enum MirInst {
    // ... 既有 40 个变体 ...

    /// v0.80: 执行一个具名 effect。dst 是 result 寄存器。
    /// runtime 通过 interp.effect_handler(effect).perform(args, k) 派发。
    /// 当 handler 不解释该 effect 时 VM 返回未处理错误（编译期已检查过）。
    Perform { dst: Reg, effect: String, args: Vec<Reg> },

    /// v0.80: 安装 effect handler。body 内的 perform 都被该 handler 解释。
    /// k_param 是 resume 续名的参数名（如同 lambda 参数）；
    /// k_dst 是 resume 调用的结果寄存器。
    Handle { effect: String, body: Box<MirFunction>, handler: Box<MirFunction>, k_param: String, k_dst: Reg },
}
```

### 2.2 修改 `src/mir/inst.rs`（exhaustive match 强制）

**新增**（~40 LoC，全是 match arms）：

```rust
// inst.rs 第 31-50 行 — dst() 加分支
pub fn dst(&self) -> Option<Reg> {
    match self {
        // ... 既有分支
        MirInst::Perform { dst, .. } => Some(*dst),
        MirInst::Handle { .. } => None,  // Handle 是 statement
    }
}

// inst.rs 第 52-125 行 — input_regs() 加分支
pub fn input_regs(&self) -> Vec<Reg> {
    match self {
        // ... 既有分支
        MirInst::Perform { args, .. } => args.clone(),
        MirInst::Handle { .. } => vec![],  // nested body 用独立 reg 空间
    }
}

// inst.rs 第 131-270 行 — map_regs() 加分支
MirInst::Perform { dst, effect, args } => {
    MirInst::Perform { dst: *dst, effect: effect.clone(), args: args.iter().map(|r| m(*r)).collect() }
},
MirInst::Handle { effect, body, handler, k_param, k_dst } => {
    // body 与 handler 用独立 reg 空间，不递归 map
    MirInst::Handle {
        effect: effect.clone(),
        body: body.clone(),  // 简化：map_regs 不递归 nested body
        handler: handler.clone(),
        k_param: k_param.clone(),
        k_dst: *k_dst,
    }
},

// inst.rs 第 272-332 行 — is_effect() 加分支
MirInst::Perform { .. } | MirInst::Handle { .. } => true,

// inst.rs 第 339-597 行 — dispatch() 加分支
MirInst::Perform { dst, effect, args } => h_perform(regs, *dst, effect, args, interp, env),
MirInst::Handle { effect, body, handler, k_param, k_dst } =>
    h_handle(interp, env, regs, effect, body, handler, k_param, *k_dst),
```

### 2.3 新增 `src/mir/handlers.rs::h_perform` + `h_handle`（~80 LoC）

```rust
// handlers.rs — 新增（接在 h_eval 之后）
pub fn h_perform(
    regs: &mut [Value],
    dst: Reg,
    effect: &str,
    args: &[Reg],
    interp: &mut dyn MirHost,
    _env: &mut Environment,
) -> Result<(), String> {
    let arg_vals: Vec<Value> = args.iter().map(|r| regs[*r].clone()).collect();
    let reply = interp.perform_effect(effect, arg_vals)
        .ok_or_else(|| format!("unhandled effect: {}", effect))?;
    regs[dst] = reply;
    Ok(())
}

pub fn h_handle(
    interp: &mut dyn MirHost,
    env: &mut Environment,
    regs: &mut [Value],
    effect: &str,
    body: &MirFunction,
    handler: &MirFunction,
    k_param: &str,
    k_dst: Reg,
) -> Result<(), String> {
    // 1. 把当前 env 复制给 body
    let mut body_env = env.clone();
    // 2. 把 handler 注册到 interp.effect_handlers
    let prev_handler = interp.take_effect_handler(effect);
    interp.install_effect_handler(
        effect.to_string(),
        Box::new(HandlerClosure {
            effect: effect.to_string(),
            handler_mir: Arc::new(handler.clone()),
            body_mir: Arc::new(body.clone()),
            env: env.clone(),
            k_param: k_param.to_string(),
        }),
    );
    // 3. 执行 body（结果写到 k_dst）
    let body_arc = Arc::new(body.clone());
    let result = run_mir(&body_arc, interp, &mut body_env);
    // 4. 恢复 handler
    interp.restore_effect_handler(effect, prev_handler);
    // 5. 写结果
    match result {
        Ok(v) => { regs[k_dst] = v; Ok(()) }
        Err(e) => Err(e),
    }
}
```

### 2.4 修改 `src/mir/host.rs::MirHost`

**新增 3 个 trait 方法**（pure addition）：

```rust
// mir/host.rs 第 25-75 行 — MirHost trait 增加
pub trait MirHost {
    // ... 既有 11 个方法

    /// v0.80: dispatch an effect perform.
    /// Returns None if no handler installed for this effect.
    fn perform_effect(&mut self, effect: &str, args: Vec<Value>) -> Option<Value>;

    /// v0.80: install an effect handler for the duration of a `handle` block.
    fn install_effect_handler(&mut self, effect: String, handler: Box<dyn EffectHandler>);

    /// v0.80: take+restore for nested handles.
    fn take_effect_handler(&mut self, effect: &str) -> Option<Box<dyn EffectHandler>>;
    fn restore_effect_handler(&mut self, effect: String, prev: Option<Box<dyn EffectHandler>>);
}
```

### 2.5 新增 `src/runtime/effect.rs`（~100 LoC）

```rust
//! v0.80: EffectHandler trait + Registry。

use crate::value::Value;

pub trait EffectHandler: Send {
    fn perform(&mut self, args: Vec<Value>,>, Vec<Value>) -> Result<Value, String>;
}

/// 全局 handler registry — 一个 effect label 一个 handler。
#[derive(Default)]
pub struct EffectRegistry {
    handlers: HashMap<String, Box<dyn EffectHandler>>,
}

impl EffectRegistry {
    pub fn install(&mut self, effect: String, handler: Box<dyn EffectHandler>) { /* */ }
    pub fn take(&mut self, effect: &str) -> Option<Box<dyn EffectHandler>> { /* */ }
    pub fn restore(&mut self, effect: String, prev: Option<Box<dyn EffectHandler>>) { /* */ }
    pub fn dispatch(&mut self, effect: &str, args: Vec<Value>) -> Option<Value> { /* */ }
}
```

### 2.6 修改 `src/runtime/core.rs`

**CoreRuntime 加字段**（~5 LoC）：

```rust
// runtime/core.rs 第 19-44 行
pub struct CoreRuntime {
    // ... 既有 8 字段
    /// v0.80: Effect handler registry.
    pub(crate) effect_handlers: HashMap<String, Box<dyn EffectHandler>>,
}
```

### 2.7 修改 `src/typeck/mod.rs::Type`

**新增变体**（受 exhaustive match 强制）：

```rust
// typeck/mod.rs 第 43-135 行 Type enum 追加
pub enum Type {
    // ... 既有 30 个变体

    /// v0.80: 带 effect row 的函数类型。fn(a) -> b ! {Ai, Fs}
    /// 老 closure 类型 (`Type::Task` / `Type::Closure`) 视为 Arrow(_, _, Empty)
    Arrow(Box<Type>, Box<Type>, crate::mir::effect::EffectRow),
}

/// 添加 is_arrow / arrow_return / arrow_effects 三个 helper
impl Type {
    pub fn arrow(input: Type, output: Type, effects: EffectRow) -> Type {
        Type::Arrow(Box::new(input), Box::new(output), effects)
    }
}
```

### 2.8 修改 `src/typeck/hm/{unify,infer,rename_ty}.rs`

**row polymorphism unification**（~300 LoC）：

```rust
// hm/unify.rs — 新增 unify_row
pub fn unify_row(
    a: &mut EffectRow,
    b: &mut EffectRow,
    subst: &mut Substitution,
) -> Result<(), TypeError> {
    use EffectRow::*;
    match (a, b) {
        (Empty, Empty) => Ok(()),
        (Var(v), _) | (_, Var(v)) => {
            // 绑定 row var
            if let Some(prev) = subst.lookup_row(v) {
                let p = prev.clone();
                unify_row(&mut p.clone(), b, subst)?;
                unify_row(a, &mut p, subst)
            } else {
                subst.bind_row(v.clone(), b.clone());
                subst.bind_row(v.clone(), a.clone());
                Ok(())
            }
        }
        (Empty, Cons(h, _t)) | (Cons(h, _t), Empty) => {
            // Empty 不能等于非空
            Err(TypeError::new(0, format!("effect row mismatch: {}", h)))
        }
        (Cons(h1, t1), Cons(h2, t2)) => {
            if h1 != h2 {
                Err(TypeError::new(0, format!("effect label mismatch: {} vs {}", h1, h2)))
            } else {
                unify_row(t1, t2, subst)
            }
        }
    }
}

// hm/rename_ty.rs — 增加对 Type::Arrow / EffectRow::Var 的处理
fn rename_row(row: &EffectRow, fresh: &mut FreshVars) -> EffectRow {
    match row {
        EffectRow::Empty => EffectRow::Empty,
        EffectRow::Var(v) => EffectRow::Var(fresh.row_var(v)),
        EffectRow::Cons(h, t) => EffectRow::Cons(h.clone(), Box::new(rename_row(t, fresh))),
    }
}
```

**row 推断**（~200 LoC，hm/infer.rs）：

```rust
// hm/infer.rs — infer_expr 增加 effect row 累积
struct InferState {
    row: EffectRow,
    subst: Substitution,
    // ... 既有字段
}

impl HMInference {
    pub fn infer_expr_with_effects(&mut self, expr: &MirExpr) -> Result<(Type, EffectRow), TypeError> {
        match &expr.kind {
            MirExprKind::Call { name, args } => {
                let arg_tys = args.iter().map(|a| self.infer_expr(a).map(|t| t.0)).collect::<Result<Vec<_>,_>>()?;
                let ret_ty = self.fresh_var();
                let mut row = EffectRow::Empty;
                // builtin → 推 effect label
                if is_builtin(name) {
                    let label = classify_effect(name);
                    row.extend(label);
                }
                self.unify(&ret_ty, &builtin_return_type(name, &arg_tys))?;
                Ok((ret_ty, row))
            }
            // ... 类似分支
        }
    }
}
```

### 2.9 修改 `src/lexer.rs` + `src/parser_v3/mod.rs`（~250 LoC）

**新增关键字**（lexer）：

```rust.rs
// lexer.rs 第 668-720 行 keyword table 加：
"handle" => TokenType::Identifier("handle".to_string()),  // identifier 模式（保守，不破坏旧代码）
"perform" => TokenType::Identifier("perform".to_string()),
```

**Parser 入口**（parser_v3）：

```rust.rs
// parser_v3/mod.rs emit_statement_w 加分支
fn emit_statement_w(&mut self) -> Option<MirWitness> {
    match self.peek().token_type {
        TokenType::Identifier(name) if name == "handle" => self.emit_handle_w(),
        TokenType::Identifier(name) if name == "perform" => self.emit_perform_w(),
        // ...
    }
}

fn emit_handle_w(&mut self) -> Option<MirWitness> {
    // handle Effect { body } handler { ... } end
    self.advance(); // consume 'handle'
    let effect_name = self.consume_identifier();
    self.consume(TokenType::LeftBrace);
    let body_witnesses = self.parse_block_until(TokenType::RightBrace);
    self.advance(); // consume '}'
    self.expect_keyword("handler");
    self.consume(TokenType::LeftBrace);
    let handler_witnesses = self.parse_block_until(TokenType::RightBrace);
    self.advance();
    Some(MirWitness {
        kind: WitnessKind::Handle {
            effect: effect_name,
            body: Box::new(body_witnesses),
            handler: Box::new(handler_witnesses),
            k_param: "resume".to_string(),
        },
        span: self.current_span(),
        // ...
    })
}
```

### 2.10 测试（Stage 2 总计 ~80 inline + 集成）

- `src/mir/handlers.rs::tests`：~15 个（h_perform / h_handle / dispatch / install / restore）
- `src/typeck/hm/unify.rs::tests`：~10 个（row unification：Empty=Empty, Var bind, Cons mismatch）
- `src/typeck/hm/infer.rs::tests`：~15 个（builtin effect 累积、Arrow 类型构造）
- `tests/proptest_effects.rs`：~5 个 proptest（row algebraic laws: associative union, idempotent）
- `tests/e2e_handle.mora` + `tests/e2e.rs`：~15 个 E2E（`handle Ai { … } handler { perform Ai(p) -> resume("mock") } end`）

### 2.11 验收标准

```bash
cargo test --lib mir::handlers::tests   # 15 pass
cargo test --lib typeck::hm::tests   # row unification 覆盖
cargo test --test proptest_effects   # 5 proptests pass
cargo test --test e2e -- handle   # E2E handle/perfom 全过
cargo clippy --all-targets -- -D warnings
```

---

## 3. Stage 3: TEA + Transducers — Msg-level replay + 流管道

**版本目标**：v0.83
**commit 主题**：`feat(record): Msg-level replay (TEA-style) + Clojure-style Transducer pipeline`

### 3.1 修改 `src/value.rs::Value::Stream`

**新增 transducer 字段**（1 字段，纯 additive）：

```rust
// value.rs 第 191-312 行 Value::Stream 增加
Stream {
    reader: StreamReader,
    done: Arc<Mutex<bool>>,
    /// v0.83: transducer pipeline applied to each token.
    /// None = identity (current behavior, fully backward-compatible).
    xform: Option<Box<dyn Transducer<String, String> + Send>>,
},
```

### 3.2 新增 `src/value/transducer.rs`（~150 LoC）

```rust.rs
//! v0.83: Clojure-style transducers.
//!
//! 设计：transducer 是「reducing-fn transformer」——
//! `(ReducingFn<A,R>) -> ReducingFn<B,R>`，
//! composition = 普通函数 composition。

pub trait Transducer<A: Clone, B: Clone>: Send {
    fn step(&mut self, next: A) -> Option<B>;  // None = 终止
    fn complete(&mut self) {}
}

pub struct Map<A, B, F: FnMut(A) -> B>(pub F, pub PhantomData<(A, B)>);
impl<A: Clone, B: Clone, F: FnMut(A) -> B + Send> Transducer<A, B> for Map<A, B, F> {
    fn step(&mut self, next: A) -> Option<B> { Some((self.0)(next)) }
}

pub struct Filter<A, F: FnMut(&A) -> bool>(pub F, pub PhantomData<A>);
impl<A: Clone, F: FnMut(&A) -> bool + Send> Transducer<A, A> for Filter<A, F> {
    fn step(&mut self, next: A) -> Option<A> {
        if (self.0)(&next) { Some(next) } else { None }
    }
}

pub struct Take<A>(pub usize, pub PhantomData<A>);
impl<A: Clone> Transducer<A, A> for Take<A> {
    fn step(&mut self, next: A) -> Option<A> {
        if self.0 > 0 { self.0 -= 1; Some(next) } else { None }
    }
}

/// Sequential composition: `(comp xf1 xf2)(arg)` == `xf1(xf2(arg))`.
/// 同 Clojure: `(comp xf1 xf2)` 是普通 compose。
pub struct Comp<A, B, C, X1, X2>(pub X1, pub X2, pub PhantomData<(A, B, C)>)
where X1: Transducer<B, C>, X2: Transducer<A, B>;
// ... impl 略（递归组合）

#[cfg(test)]
mod tests {
    #[test] fn map_then_filter() {
        let xf: Box<dyn Transducer<i32, i32> + Send> = Box::new(Comp(
            Box::new(Filter(|x: &i32| *x > 5)),
            Box::new(Map(|x: i32| x * 2)),
        ));
        // ...
    }
}
```

### 3.3 修改 `src/interpreter/ai_helpers.rs::read_next_sse_token`

**应用 transducer**（~10 LoC）：

```rust
// ai_helpers.rs 第 198-242 行 — read_next_sse_token
pub fn read_next_sse_token(
    reader: &mut BufReader<...>,
    xform: &mut Option<Box<dyn Transducer<String, String> + Send>>,
) -> Result<Option<String>, String> {
    // 既有 SSE parsing — 产出 raw token
    let raw = read_sse_line(reader)?;
    if let Some(raw_token) = raw {
        // 应用 transducer 链
        if let Some(xf) = xform.as_mut() {
            Ok(xf.step(raw_token))
        } else {
            Ok(Some(raw_token))
        }
    } else {
        Ok(None)
    }
}
```

### 3.4 新增 `src/interpreter/builtins/xform.rs`（~80 LoC）

**builtin `xform.map / xform.filter / xform.take / xform.comp`**：

```rust.rs
//! v0.83: xform.* builtin — 构造 transducer 并安装到 Value::Stream。

pub fn builtin_xform_map(args: Vec<Value>) -> Result<Value, String> {
    let fn_val = args.get(0).ok_or("xform.map: missing fn")?;
    // ... 构造 Map transducer 装到当前 stream 的 xform 字段
}

pub fn builtin_xform_filter(args: Vec<Value>) -> Result<Value, String> { /* 类似 */ }
pub fn builtin_xform_take(args: Vec<Value>) -> Result<Value, String> { /* 类似 */ }
```

### 3.5 修改 `src/record/mod.rs`

**新增 Event 变体**（pure addition）：

```rust.rs
// record/mod.rs 第 67-103 行 Event enum 追加
pub enum Event {
    AiChat { /* 既有 */ },
    WebFetch { /* 既有 */ },
    Note { /* 既有 */ },

    /// v0.83: TEA-style Msg event
    Msg { id: u64, ts_ms: u128, channel: String, payload: Value, prior_state_hash: u64 },

    /// v0.83: state mutation (env diff)
    StateMutation { id: u64, ts_ms: u128, var: String, old: Value, new: Value },
}
```

### 3.6 修改 `src/mir/handlers.rs`

**`h_define`/`h_assign`/`h_send` 加 emit**（~30 LoC）：

```rust.rs
// handlers.rs::h_define — 在原 define 之后插入
pub fn h_define(...) -> Result<(), String> {
    // 既有 define 逻辑
    env.define(name, regs[src].clone(), false);

    // v0.83: record state mutation
    if let Some(recorder) = interp.recorder_mut() {
        recorder.record(Event::StateMutation {
            id: recorder.next_id(),
            ts_ms: Recorder::now_ms(),
            var: name.to_string(),
            old: old_value,  // 既有 logic 中已有
            new: regs[src].clone(),
        });
    }
    Ok(())
}
// h_assign、h_send 同理
```

### 3.7 新增 `src/record/replay_msg.rs`（~200 LoC）

**TEA-style replay driver**：

```rust.rs
//! v0.83: Msg-level replay — given recorded Msg stream, re-run MirFunction。

pub fn replay_msgs(
    func: &Arc<MirFunction>,
    msgs: &[Event::Msg],
    interp: &mut dyn MirHost,
    env: &mut Environment,
) -> Result<Value, String> {
    let mut current_env = env.clone();
    for msg in msgs {
        // 把 msg.payload 注入 current_env（按 channel 路由）
        // 重新执行 func 在 current_env 下
        let func_arc = func.clone();
        run_mir(&func_arc, interp, &mut current_env)?;
    }
    Ok(Value::Nil)
}
```

### 3.8 测试（Stage 3 总计 ~25 inline + 集成）

- `src/value/transducer.rs::tests`：~8 个（map/filter/take/comp 基础行为）
- `src/interpreter/builtins/xform.rs::tests`：~6 个（builtin 构造正确）
- `src/record/mod.rs::tests`：~10 个（Msg/StateMutation 变体 record/replay roundtrip）
- `tests/e2e_xform.mora` + `tests/e2e.rs`：~5 个 E2E

### 3.9 验收标准

```bash
cargo test --lib value::transducer::tests   # 8 pass
cargo test --lib record::tests   # Msg/StateMutation roundtrip
cargo test --test e2e -- xform   # 5 pass
cargo clippy --all-targets -- -D warnings
```

---

## 4. Stage 4: Units + Roc-style — 类型单位 + 零 I/O core

**版本目标**：v0.85
**commit 主题**：`feat(typeck): Units of Measure (Tokens/Messages/Seconds) + Roc-style platform separation`

### 4.1 新增 `src/typeck/units.rs`（~100 LoC）

```rust.rs
//! v0.85: Units of Measure (F# style, compile-time erased).
//!
//! 内置量纲：Tokens / Messages / Seconds / Bytes
//! 用户可声明：type Dollar = Dollar / type Tokens = Tokens

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Measure(pub String);

pub const UNIT_TOKENS: &str = "Tokens";
pub const UNIT_MESSAGES: &str = "Messages";
pub const UNIT_SECONDS: &str = "Seconds";
pub const UNIT_BYTES: &str = "Bytes";

/// MeasureExpr = 1 (无量纲) | Measure(name) | Mul / Div of two MeasureExpr
/// F# 风格：Tokens * Seconds 是合法量纲，Tokens * Messages 非法（同类型冲突）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MeasureExpr {
    One,
    Named(String),
    Mul(Box<MeasureExpr>, Box<MeasureExpr>),
    Div(Box<MeasureExpr>, Box<MeasureExpr>),
    Pow(Box<MeasureExpr>, i32),  // 平方/平方根
}

impl MeasureExpr {
    /// 规范化：sort + collapse
    pub fn normalize(&self) -> Self { /* 参考 F# */ }

    /// 加法约束：两个 MeasureExpr 必须相等才能 `+`
    pub fn compatible_with(&self, other: &Self) -> bool {
        self.normalize() == other.normalize()
    }
}
```

### 4.2 修改 `src/typeck/mod.rs::Type`

```rust.rs
// typeck/mod.rs 第 43-135 行 Type enum 追加
pub enum Type {
    // ... 既有 31 个变体 (含 Stage 2 的 Arrow)

    /// v0.85: 带量纲的数字（编译期检查，运行期擦除）
    Measure(Box<Type>, MeasureExpr),
    // e.g., Int with Tokens measure = Value::Int(n) + semantic "tokens"
}
```

### 4.3 修改 `src/interpreter/builtins/ai_tokens.rs`

**`ai.tokens` builtin 返回 `Type::Measure(Int, Tokens)`**：

```rust.rs
pub fn builtin_ai_tokens(args: Vec<Value>) -> Result<Value, String> {
    let n: i64 = /* parse from args */;
    Ok(Value::Int(n))
    // type annotation: Tokens → wrapping in MeasureExpr::Named("Tokens")
}
```

### 4.4 Roc-style 平台分离（重构 `src/runtime/`）

**新结构**：

```rust.rs
// 新文件 src/runtime/platform.rs — 把所有 effectful builtin 抽离到 platform 层
pub trait Platform: Send {
    fn ai_chat(&mut self, args: Vec<Value>) -> Result<Value, String>;
    fn ai_stream(&mut self, args: Vec<Value>) -> Result<Value, String>;
    fn fs_read(&mut self, args: Vec<Value>) -> Result<Value, String>;
    fn fs_write(&mut self, args: Vec<Value>) -> Result<Value, String>;
    // ... 28 个 builtin
}

// 解释器 core 保持零 builtin 实现 — 全靠 platform
pub struct PureCore {
    pub effects: EffectRow,
    // 无 I/O 字段
}
```

### 4.5 测试（Stage 4 总计 ~20 inline + 集成）

- `src/typeck/units.rs::tests`：~10 个（加法/乘法兼容、规范化）
- `src/typeck/mod.rs::tests`：~5 个（Type::Measure 构造）
- `src/runtime/platform.rs::tests`：~10 个（platform trait method dispatch）

### 4.6 验收标准

```bash
cargo test --lib typeck::units::tests   # 10 pass
cargo test --lib runtime::platform::tests   # 10 pass
cargo clippy --all-targets -- -D warnings
```

---

## 5. 跨阶段验证

每个 stage commit 后必须：

```bash
# 1. 全测试通过
cargo test --lib                                          # 全部 inline 测试
cargo test --tests                                        # 全部集成测试

# 2. clippy 全绿
cargo clippy --all-targets --all-features -- -D warnings

# 3. proptest + e2e + 既有 tier 测试都过
cargo test --test e2e
cargo test --test proptest_compile_lower
cargo test --test proptest_lexer
cargo test --test proptest_vectorclock

# 4. feature flag 兼容性（每个 stage 都验证）
cargo build --no-default-features --features ""           # 默认无 feature
cargo build --no-default-features --features persistent_env    # Stage 1 feature
cargo build --no-default-features --features effects           # Stage 2 feature
```

---

## 6. 风险与回滚策略

| Stage | 风险 | 回滚机制 |
|-------|------|---------|
| 1 | HAMT 实现 bug 导致闭包捕获语义变化 | `#[cfg(feature = "persistent_env")]` 默认关闭；HAMT 行为完全 opt-in |
| 2 | `perform`/`handle` 编译期检查遗漏 effect → 运行时未处理 | 所有 effect handler 必须从 `MirHost::perform_effect` 返回 `Some`；返回 `None` 即编译期漏检，runtime error 清晰 |
| 3 | Transducer 组合性能差（深嵌套 `comp`） | transducer 构造一次复用；`Map/Filter/Take` 内联为闭包，无额外 dispatch |
| 4 | Platform 重构破坏 builtin 注册路径 | 每个 builtin 单独 feature flag；保留旧路径作 fallback |

**统一回滚策略**：每个 stage 都是独立 commit，独立 feature flag，可单独 revert。无需滚动回滚。

---

## 7. 验收：函数式占比预测

| 阶段 | 阶段后 functional 占比 | 累计增量 |
|------|------------------------|----------|
| 当前 | 12.2% | — |
| Stage 1 完成 | 14.5% | +2.3%（HAMT Environment） |
| Stage 2 完成 | 22.8% | +8.3%（algebraic effects） |
| Stage 3 完成 | 27.3% | +4.5%（TEA + Transducers） |
| Stage 4 完成 | 30.5% | +3.2%（Units + Platform） |

**最终目标**：30.5% functional + 21% OOP（少量）+ 10% 命令式（语法层）+ 14% 领域 + 24% 其他 = 100%。
达到「AI-native scripting language」的类型系统强制函数式承诺。

---

## 8. 关键文件改动一览

| 路径 | Stage | 类型 |
|------|-------|------|
| `src/mir/effect.rs`（新） | 1 | +60 LoC |
| `src/value/persistent.rs`（新） | 1 | +220 LoC |
| `src/mir/mod.rs` | 1, 2 | +10 LoC，+2 个变体 |
| `src/mir/lower.rs` | 1 | +30 LoC |
| `src/mir/inst.rs` | 2 | +40 LoC（match arms） |
| `src/mir/handlers.rs` | 2, 3 | +180 LoC + 30 LoC emit |
| `src/mir/host.rs` | 2 | +4 trait 方法 |
| `src/mir/vm.rs` | 2 | +0 LoC（直接走 dispatch） |
| `src/runtime/core.rs` | 2 | +5 LoC（字段） |
| `src/runtime/effect.rs`（新） | 2 | +100 LoC |
| `src/runtime/platform.rs`（新） | 4 | +150 LoC |
| `src/typeck/mod.rs` | 2, 4 | +30 LoC，+2 个变体 |
| `src/typeck/hm/{unify,rename,infer}.rs` | 2 | +600 LoC |
| `src/typeck/units.rs`（新） | 4 | +100 LoC |
| `src/value.rs` | 1, 3 | +10 LoC，+1 字段 |
| `src/value/transducer.rs`（新） | 3 | +150 LoC |
| `src/interpreter/ai_helpers.rs` | 3 | +10 LoC |
| `src/interpreter/builtins/xform.rs`（新） | 3 | +80 LoC |
| `src/record/mod.rs` | 3 | +60 LoC，+2 个 Event 变体 |
| `src/record/replay_msg.rs`（新） | 3 | +200 LoC |
| `src/lexer.rs` | 2 | +2 行（keyword 表） |
| `src/parser_v3/mod.rs` | 2 | +250 LoC |
| `Cargo.toml` | 1-4 | +3 features，+1 optional dep |

**总计**：~3,160 LoC 新增 / 0 删除 / 22 个文件改动 / 4 个 commits。

---

## 9. 立即开始：第一个 PR

执行 **Stage 1** 即可：

```bash
git checkout -b feat/fp-stage-1-effect-row-hamt-env
# 编辑：
# - src/mir/effect.rs (新建)
# - src/value/persistent.rs (新建)
# - src/mir/mod.rs (MirFunction 加 effects 字段)
# - src/mir/lower.rs (累积 effect label)
# - src/value.rs (Environment 加 persistent_env feature flag)
# - Cargo.toml (新增 [features] persistent_env = [])
# - src/lib.rs (新增 pub mod effect / 重新导出)

# 验证：
cargo test --lib mir::effect::tests value::persistent::tests   # 必须通过
cargo test --lib   # 现有 717 测试必须仍全绿
cargo clippy --all-targets --all-features -- -D warnings   # 必须全绿
cargo build --no-default-features                          # 必须编译通过

# commit:
git commit -m "feat(mir): EffectRow on MirFunction + HAMT Environment (v0.78, FP Stage 1/4)"
```

Stage 1 是地基；完成后再开 Stage 2 effect 系统。