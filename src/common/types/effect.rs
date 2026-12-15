//! Effect row 类型与 ambient 效果标签（类型层与运行时的共享事实源）。
//!
//! EffectRow 是代数效应（algebraic effect）的类型表示：Empty / Var / Cons。
//! row unification 位于 crate::typeck::solver::row，与本文件只共享数据形状。
//! ambient 标签是运行时根 handler 兜底、类型层行传播的效果标签，由 typeck
//! 与 runtime 共同消费，因此放在中立层（避免 typeck 与 runtime 的反向依赖）。

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum EffectRow {
    #[default]
    Empty,
    /// Row-polymorphic 变量。name 是用户可见字符串（如 "e" / "ρ"），
    /// 用于 `forall e. ...` 的多态实例化。
    Var(String),
    /// Cons(head, tail)：head 是具体 effect 标签（如 "Ai"、"Fs"），tail 可以是 Empty / Var / Cons。
    /// 具名标签在语义上构成无序集合；Cons 链仅是可序列化的表示，统一与包含判断不得依赖顺序。
    /// tail 用 Box`<EffectRow>` 与 Type::List(Box`<Type>`) 同样形态。
    Cons(String, Box<EffectRow>),
}

// ─── v0.99: ambient effect 标签（单一事实源）────────────────────────
//
// ambient effect = 运行时**根 handler 兜底**、类型层**行传播**的效果。
// 典型对象是隐式全局状态机（v0.99 前的 `random`：进程级
// `static Mutex<Xoshiro256>`）—— 副作用真实存在，但用户从未声明。
// 数据流化之后：状态线性持有在根 handler 对象内（每运行时一份、无锁、
// worker 克隆天然独立），类型层把 `random.*` 方法调用记入效果行，
// 程序根边界的残差行断言放行 ambient 标签（根 handler 即其处理者）。
//
// 本模块是 typeck（签名预置 / 行分类 / 边界豁免）与 runtime（根 handler
// 安装 / 方法分派）共用的标签事实源 —— 标签即 `EffectRow::Cons` 的 head
// 字符串，放 mir 层避免 typeck→runtime 反向依赖。
pub mod ambient {
    /// `random` 模块各方法对应的 ambient effect 标签。
    /// 命名规则：`random_` + 方法名（系统化、可 grep、无特例）。
    pub const RANDOM_LABELS: [&str; 6] = [
        "random_random",
        "random_rand_int",
        "random_rand_float",
        "random_rand_choice",
        "random_seed",
        "random_shuffle",
    ];

    /// Stage 3B: Ambient effect label for in-place tensor storage mutation (`fill_`, `add_`, `mul_`).
    pub const TENSOR_MUTATE_LABEL: &str = "tensor_mutate";

    /// Stage 3C: Ambient effect label for automatic differentiation (`grad`, `value_and_grad`, `jvp`).
    pub const AUTOGRAD_LABEL: &str = "autograd";

    /// Ambient effect label for filesystem / process / network I/O (`file.*`, `exec.*`, `tcp_*`, `tls_*`).
    pub const IO_LABEL: &str = "io";

    /// Ambient effect label for cooperative concurrency & async suspension (`spawn`, `select`, `sleep`, `channel`, `join`, `process_group`).
    pub const ASYNC_LABEL: &str = "async";

    /// Ambient effect label for standard-library software transactional memory (`transaction` / `rollback`).
    pub const STM_LABEL: &str = "stm";

    /// `random.<method>(...)` 调用对应的 ambient effect 标签。
    /// 未知方法返回 None（调用方报 unknown method）。
    pub fn random_label_for_method(method: &str) -> Option<&'static str> {
        match method {
            "random" => Some("random_random"),
            "rand_int" => Some("random_rand_int"),
            "rand_float" => Some("random_rand_float"),
            "rand_choice" => Some("random_rand_choice"),
            "seed" => Some("random_seed"),
            "shuffle" => Some("random_shuffle"),
            _ => None,
        }
    }

    /// 标签是否属于 ambient 集合（运行时根 handler 已兜底）。
    pub fn is_ambient_label(label: &str) -> bool {
        RANDOM_LABELS.contains(&label)
            || label == TENSOR_MUTATE_LABEL
            || label == AUTOGRAD_LABEL
            || label == IO_LABEL
            || label == ASYNC_LABEL
            || label == STM_LABEL
    }
}
