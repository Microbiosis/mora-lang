//! v0.110.0: 核心 MIR 子系统（Control SSA）。
//!
//! Effect row 类型已迁至 crate::common::types::EffectRow（数据模型唯一 home），
//! 运行时效应值位于 crate::runtime::effect_data。

pub mod control;
