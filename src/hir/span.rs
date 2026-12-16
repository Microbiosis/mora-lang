//! 溯源：单一日志位置 + 可回溯的宏展开链。

use crate::common::Span;
use crate::common::ids::SourceId;
use crate::common::span::SourceSpan;

use std::num::NonZeroU32;

/// 一次宏展开的帧身份。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExpansionId(NonZeroU32);

impl ExpansionId {
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// 一帧展开信息：调用点、模板定义点、宏名、外层帧。
///
/// 调用点与定义点都是 source-aware 锚点（来源身份 + 字节区间）：中立结论层据此
/// 就能把宏溯源映射回具体源文本，无需再回到 HIR 树或重新解析。
#[derive(Debug, Clone)]
pub struct ExpansionFrame {
    pub call_site: SourceSpan,
    pub def_site: SourceSpan,
    pub macro_name: String,
    pub parent: Option<ExpansionId>,
}

/// 展开帧表：帧只增不改，`backtrace` 由外向内回溯。
#[derive(Debug, Default)]
pub struct ExpansionTable {
    frames: Vec<ExpansionFrame>,
}

impl ExpansionTable {
    pub fn push(&mut self, frame: ExpansionFrame) -> ExpansionId {
        self.frames.push(frame);
        let raw = u32::try_from(self.frames.len()).expect("expansion table overflow");
        ExpansionId(NonZeroU32::new(raw).expect("expansions are 1-based"))
    }

    pub fn get(&self, id: ExpansionId) -> Option<&ExpansionFrame> {
        self.frames.get(id.0.get() as usize - 1)
    }

    /// Iterate over frames in deterministic expansion order.
    pub fn iter(&self) -> impl Iterator<Item = (ExpansionId, &ExpansionFrame)> {
        self.frames.iter().enumerate().map(|(index, frame)| {
            (
                ExpansionId(
                    NonZeroU32::new((index + 1) as u32).expect("expansion ids are 1-based"),
                ),
                frame,
            )
        })
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// 由外向内枚举展开链。
    pub fn backtrace(&self, id: ExpansionId) -> Vec<&ExpansionFrame> {
        let mut out = Vec::new();
        let mut cur = Some(id);
        while let Some(frame) = cur.and_then(|i| self.get(i)) {
            out.push(frame);
            cur = frame.parent;
        }
        out.reverse();
        out
    }
}

/// 挂在每个 HIR 节点上的溯源标记。
///
/// `span` 是该节点**文本自身**所在位置（模板内节点指向模板），`expansion` 说明它来自哪一次展开；
/// 调用点由 `ExpansionTable::backtrace` 给出。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HirSpan {
    /// 既有实现的 0 基行列锚点；cutover 后由 `source_span` 取代。
    pub span: Span,
    /// v2 中立来源身份与字节锚点。
    pub source_span: SourceSpan,
    pub expansion: Option<ExpansionId>,
}

impl HirSpan {
    pub fn new(span: Span) -> Self {
        Self {
            span,
            source_span: SourceSpan::new(SourceId::new(0), 0, 0),
            expansion: None,
        }
    }

    /// 为真实 CST 节点建立 source-aware 锚点。
    pub fn at(source_id: SourceId, offset: usize, span: Span) -> Self {
        Self {
            span,
            source_span: SourceSpan::new(source_id, offset, offset),
            expansion: None,
        }
    }

    /// 为真实 CST token 建立覆盖其完整标识符范围的 source-aware 锚点。
    pub fn at_range(source_id: SourceId, start: usize, end: usize, span: Span) -> Self {
        Self {
            span,
            source_span: SourceSpan::new(source_id, start, end),
            expansion: None,
        }
    }

    pub fn expanded(span: Span, expansion: ExpansionId) -> Self {
        Self {
            span,
            source_span: SourceSpan::new(SourceId::new(0), 0, 0),
            expansion: Some(expansion),
        }
    }

    /// 保留原始 source span，只替换展开帧。
    pub fn with_expansion(self, expansion: ExpansionId) -> Self {
        Self {
            expansion: Some(expansion),
            ..self
        }
    }

    /// Fill in an expansion frame only when the node does not already carry a
    /// more precise frame from a nested macro expansion.
    pub fn with_expansion_if_none(self, expansion: ExpansionId) -> Self {
        if self.expansion.is_some() {
            self
        } else {
            self.with_expansion(expansion)
        }
    }

    pub fn is_macro_generated(self) -> bool {
        self.expansion.is_some()
    }
}
