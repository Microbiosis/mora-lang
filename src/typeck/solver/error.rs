//! v0.110.0: HM Inference Error Types

use crate::common::Span;

///  Hindley-Milner Type Inference Errors
/// 名义类型种类 —— 仅用于重名诊断（三者共用同一名义命名空间）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NominalKind {
    Struct,
    Enum,
    Trait,
}

impl NominalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Trait => "trait",
        }
    }
}

#[derive(Debug, Clone)]
pub enum TypeError {
    UnboundVariable {
        name: String,
        span: Span,
    },

    /// v0.113.0: 同一编译单元内出现两个同名名义类型声明（`struct` / `enum` / `trait`）。
    ///
    /// Mora 的名义类型共用单一符号命名空间（`imports.rs` 按裸名合并，SSA 全局亦按
    /// 裸名分配）。静默后写覆盖会让 `lower_typed` 按错误的结构体布局分配全局与
    /// 字段 —— 属于规范 §3.6「装不下就报错，不静默降级」禁止的隐式语义，
    /// 故在类型检查期直接拒绝，而不是留到 lowering 或运行期。
    DuplicateNominalType {
        kind: NominalKind,
        name: String,
        /// 首次声明位置（跨模块合并场景下不可用）。
        first: Option<Span>,
        /// 重复声明位置（跨模块合并场景下不可用）。
        duplicate: Option<Span>,
    },

    ArityMismatch {
        expected: usize,
        actual: usize,
        span: Span,
    },

    NotAClosure {
        found: String,
        span: Span,
    },

    UnificationFailure {
        expected: String,
        got: String,
        span: Option<Span>,
    },

    /// A match over a statically known scrutinee does not cover every possible value.
    NonExhaustiveMatch {
        span: Option<Span>,
    },

    /// occurs check failure
    OccursCheck {
        var: crate::common::types::TypeVarId,
        with_ty: String,
        span: Option<Span>,
    },

    GeneralizationFailed {
        reason: String,
        span: Option<Span>,
    },

    /// v0.75.24: 内置参数的字面量非法值（编译期校验）。
    /// 例：`merge_with("x", "bogus")` — 非法策略名在 typeck 阶段拦截，
    /// 不再留到运行时。
    InvalidLiteral {
        what: String,
        value: String,
        span: Option<Span>,
    },

    /// v0.80: Effect row unification failure (algebraic effects).
    /// Two effect rows could not be unified (e.g. different labels, or
    /// concrete row vs empty).
    EffectRowMismatch {
        expected: String,
        got: String,
        span: Option<Span>,
    },

    /// v0.104.6 D124：dict **字面量**的各个值类型不一致。
    ///
    /// 单列一个变体而不是复用 `UnificationFailure`：
    /// - 那条消息是通用类型不匹配，**没说清「为什么这里必须是同一种类型」**
    ///   ——而 dict 字面量同质是 HM 推断（`dict<K, V>` 需要单一 V）的硬约束，
    ///   挡住 `{status: 200, body: "…"}` 这类自然写法，用户极难自行猜到。
    /// - `span` 指向**出问题的那个值**而非整个 dict（旧的实现指向 `{`），
    ///   且带上键名，定位直接可用。
    DictValueTypeMismatch {
        key: String,
        expected: String,
        got: String,
        span: Option<Span>,
    },

    /// v0.104.6 D125：`list` **字面量**的元素类型不一致（`infer_list` 的姊妹约束）。
    ///
    /// 与 [`TypeError::DictValueTypeMismatch`] 同源同因：`list<T>` 需要单一
    /// `T`，而通用的 `UnificationFailure` 消息既不说明约束、span 又指向整个
    /// 列表的 `[`。此处带上**下标**，并把 span 指向出错的那个元素。
    ListElementTypeMismatch {
        index: usize,
        expected: String,
        got: String,
        span: Option<Span>,
    },

    /// P6-3: Presburger dimension / static index constraint could not be satisfied.
    UnsatisfiedDimConstraint {
        constraint: String,
        context: String,
        span: Option<Span>,
    },

    /// P6-4: two impls of one trait overlap on the input head `(Self, non-out params)`
    /// while synthesizing different `out` arguments.
    ConflictingTraitOutParamImpl {
        trait_name: String,
        first_out: String,
        second_out: String,
        span: Option<Span>,
    },

    /// P6-5: malformed or inconsistent compile-time `einsum` specification.
    InvalidEinsumSpec {
        spec: String,
        reason: String,
        span: Option<Span>,
    },

    /// Contextual hint attached by a constraint origin.
    WithHint {
        inner: Box<TypeError>,
        hint: String,
    },
}

impl TypeError {
    pub fn with_hint(self, hint: impl Into<String>) -> Self {
        Self::WithHint {
            inner: Box::new(self),
            hint: hint.into(),
        }
    }

    /// Primary source position carried by this solver error.
    pub fn span(&self) -> Option<Span> {
        match self {
            Self::UnboundVariable { span, .. }
            | Self::ArityMismatch { span, .. }
            | Self::NotAClosure { span, .. } => Some(*span),
            Self::UnificationFailure { span, .. }
            | Self::NonExhaustiveMatch { span }
            | Self::OccursCheck { span, .. }
            | Self::GeneralizationFailed { span, .. }
            | Self::InvalidLiteral { span, .. }
            | Self::EffectRowMismatch { span, .. }
            | Self::DictValueTypeMismatch { span, .. }
            | Self::ListElementTypeMismatch { span, .. }
            | Self::UnsatisfiedDimConstraint { span, .. }
            | Self::ConflictingTraitOutParamImpl { span, .. }
            | Self::InvalidEinsumSpec { span, .. } => *span,
            Self::DuplicateNominalType {
                first, duplicate, ..
            } => duplicate.or(*first),
            Self::WithHint { inner, .. } => inner.span(),
        }
    }

    /// Stable diagnostic code shared with [`crate::typeck::core::CoreError`].
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnboundVariable { .. } => "E3002",
            Self::ArityMismatch { .. } | Self::NotAClosure { .. } => "E3003",
            Self::WithHint { inner, .. } => inner.code(),
            _ => "E3001",
        }
    }
}

impl std::fmt::Display for TypeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TypeError::UnboundVariable { name, span } => {
                write!(f, "Unbound variable '{}'", name)?;
                format_location(f, &Some(*span))
            }
            TypeError::ArityMismatch {
                expected,
                actual,
                span,
            } => {
                write!(f, "Expected {} arguments, got {}", expected, actual)?;
                format_location(f, &Some(*span))
            }
            TypeError::NotAClosure { found, span } => {
                write!(f, "Expected closure, found '{}'", found)?;
                format_location(f, &Some(*span))
            }
            TypeError::UnificationFailure {
                expected,
                got,
                span,
            } => {
                write!(f, "Type mismatch: expected {}, got {}", expected, got)?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::NonExhaustiveMatch { span } => {
                write!(
                    f,
                    "non-exhaustive match: every possible value must be covered"
                )?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::DictValueTypeMismatch {
                key,
                expected,
                got,
                span: _,
            } => {
                // ⚠ **不**在这里附 `at line/column`：对外的 `format_error`
                //   会用结构体的 `line`/`column` 字段渲染位置（`Type error at
                //   line L:C`），HM 侧再带一遍就是重复。本分支只给消息文本。
                //   （旧的 `UnificationFailure` 分支确实重复，但那是既有行为，
                //   改动面超出本轮范围。）
                write!(
                    f,
                    "Dict 字面量的值必须同质（`dict<K, V>` 需要单一 V 类型）: \
                     键 '{key}' 的值是 {got}，而前面的值是 {expected}"
                )
            }
            TypeError::ListElementTypeMismatch {
                index,
                expected,
                got,
                span: _,
            } => {
                // 同上：位置由对外 `format_error` 用结构体字段渲染，这里不带。
                //
                // `index` 是 **0-based 下标**（与 `list[idx]` 写法一致）。
                // 两种编号都给：只给下标时「第 0 个元素」读着别扭，只给序数时
                // 用户又会拿它去 `list[n]` 里取下标而错位一个。
                write!(
                    f,
                    "List 字面量的元素必须同质（`list<T>` 需要单一 T 类型）: \
                     下标 {index}（第 {} 个元素）是 {got}，而前面的元素是 {expected}",
                    index + 1
                )
            }
            TypeError::OccursCheck { var, with_ty, span } => {
                write!(
                    f,
                    "Cannot unify type variable '{}' with type containing itself: {}",
                    var, with_ty
                )?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::GeneralizationFailed { reason, span } => {
                write!(f, "Generalization failed: {}", reason)?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::InvalidLiteral { what, value, span } => {
                write!(f, "Invalid {} literal '{}'", what, value)?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::EffectRowMismatch {
                expected,
                got,
                span,
            } => {
                write!(f, "Effect row mismatch: expected {}, got {}", expected, got)?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::UnsatisfiedDimConstraint {
                constraint,
                context,
                span,
            } => {
                write!(
                    f,
                    "Unsatisfied dimension constraint '{}': {}",
                    constraint, context
                )?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::ConflictingTraitOutParamImpl {
                trait_name,
                first_out,
                second_out,
                span,
            } => {
                write!(
                    f,
                    "ConflictingTraitOutParamImpl: overlapping impls of trait `{trait_name}` \
                     disagree on out parameters ({first_out} vs {second_out})"
                )?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::InvalidEinsumSpec { spec, reason, span } => {
                write!(f, "InvalidEinsumSpec '{spec}': {reason}")?;
                if let Some(s) = span {
                    write!(f, " at line {}, column {}", s.line, s.column)
                } else {
                    Ok(())
                }
            }
            TypeError::DuplicateNominalType {
                kind,
                name,
                first,
                duplicate,
            } => {
                write!(f, "{} `{}` 只能声明一次", kind.as_str(), name)?;
                if let Some(s) = duplicate {
                    write!(f, "（重复声明于 line {}, column {}", s.line, s.column)?;
                    match first {
                        Some(f0) => {
                            write!(f, "；首次声明于 line {}, column {}", f0.line, f0.column)
                        }
                        None => Ok(()),
                    }?;
                    write!(f, "）")
                } else {
                    Ok(())
                }
            }
            TypeError::WithHint { inner, hint: _ } => std::fmt::Display::fmt(inner, f),
        }
    }
}

fn format_location(f: &mut std::fmt::Formatter<'_>, span: &Option<Span>) -> std::fmt::Result {
    if let Some(s) = span {
        write!(f, " at line {}, column {}", s.line, s.column)
    } else {
        Ok(())
    }
}

impl std::error::Error for TypeError {}

/// 内部 HM 错误 → 对外 `common::type_error::TypeError`（CLI 诊断 / LSP diagnostics 的公共形状）。
///
/// 每个变体的结构化字段映射到最有用的 expected/actual 对；WithHint 递归后再补 hint。
pub fn to_external(err: TypeError) -> crate::common::type_error::TypeError {
    use crate::common::type_error::TypeError as ExternalError;
    if let TypeError::WithHint { inner, hint } = err {
        let mut external = to_external(*inner);
        external.hint = Some(hint);
        return external;
    }
    let (line, column, expected, actual) = match &err {
        TypeError::UnboundVariable { span, .. } | TypeError::NotAClosure { span, .. } => {
            (span.line, span.column, None, None)
        }
        TypeError::ArityMismatch {
            expected: exp,
            actual: act,
            span,
        } => (
            span.line,
            span.column,
            Some(exp.to_string()),
            Some(act.to_string()),
        ),
        TypeError::UnificationFailure {
            expected: exp,
            got,
            span,
        } => match span {
            Some(s) => (s.line, s.column, Some(exp.clone()), Some(got.clone())),
            None => (0, 0, Some(exp.clone()), Some(got.clone())),
        },
        TypeError::NonExhaustiveMatch { span } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (l, c, Some("exhaustive match".to_string()), None)
        }
        TypeError::DictValueTypeMismatch {
            key,
            expected: exp,
            got,
            span,
        } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (
                l,
                c,
                Some(format!("{}（为保持同质，键 '{key}' 的值需与之相同）", exp)),
                Some(got.clone()),
            )
        }
        TypeError::ListElementTypeMismatch {
            index,
            expected: exp,
            got,
            span,
        } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (
                l,
                c,
                Some(format!(
                    "{}（为保持同质，下标 {index} 的元素需与之相同）",
                    exp
                )),
                Some(got.clone()),
            )
        }
        TypeError::DuplicateNominalType {
            kind,
            name,
            first,
            duplicate,
        } => {
            let (l, c) = duplicate
                .or(*first)
                .map(|s| (s.line, s.column))
                .unwrap_or((0, 0));
            (
                l,
                c,
                Some(format!("{} `{}` 只能声明一次", kind.as_str(), name)),
                first.map(|s| format!("首次声明于 line {}, column {}", s.line, s.column)),
            )
        }
        TypeError::OccursCheck { var, with_ty, span } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (
                l,
                c,
                Some(format!("type variable `{}`", var)),
                Some(with_ty.clone()),
            )
        }
        TypeError::GeneralizationFailed { reason, span } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (l, c, Some(reason.clone()), None)
        }
        TypeError::InvalidLiteral { what, value, span } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (
                l,
                c,
                Some(format!("valid {} literal", what)),
                Some(value.clone()),
            )
        }
        TypeError::EffectRowMismatch {
            expected,
            got,
            span,
        } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (l, c, Some(expected.clone()), Some(got.clone()))
        }
        TypeError::UnsatisfiedDimConstraint {
            constraint,
            context,
            span,
        } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (l, c, Some(constraint.clone()), Some(context.clone()))
        }
        TypeError::ConflictingTraitOutParamImpl {
            trait_name,
            first_out,
            second_out,
            span,
        } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (
                l,
                c,
                Some(format!(
                    "consistent out parameters for trait `{trait_name}` (first: {first_out})"
                )),
                Some(second_out.clone()),
            )
        }
        TypeError::InvalidEinsumSpec { spec, reason, span } => {
            let (l, c) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
            (l, c, Some(spec.clone()), Some(reason.clone()))
        }
        TypeError::WithHint { .. } => unreachable!("WithHint 已在函数开头处理"),
    };
    let message = err.to_string();
    let mut external = ExternalError::new(line, message);
    external.column = column;
    external.expected = expected;
    external.actual = actual;
    external
}
