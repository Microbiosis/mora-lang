//! ShapeType 的形状兼容判定与显示。

use crate::common::types::{ShapeType, TypeVarId};

impl ShapeType {
    pub fn compatible_with(&self, other: &ShapeType) -> bool {
        match (self, other) {
            (ShapeType::Unranked(None), _) | (_, ShapeType::Unranked(None)) => true,
            (ShapeType::Unranked(Some(TypeVarId::Meta(_))), _)
            | (_, ShapeType::Unranked(Some(TypeVarId::Meta(_)))) => true,
            (
                ShapeType::Unranked(Some(TypeVarId::Rigid(a))),
                ShapeType::Unranked(Some(TypeVarId::Rigid(b))),
            ) => a == b,
            (ShapeType::Ranked(a), ShapeType::Ranked(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.compatible_with(y))
            }
            _ => false,
        }
    }
}

impl std::fmt::Display for ShapeType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShapeType::Ranked(dims) => {
                let parts: Vec<String> = dims.iter().map(|d| d.to_string()).collect();
                write!(f, "[{}]", parts.join(", "))
            }
            ShapeType::Unranked(Some(var)) => write!(f, "{var}"),
            ShapeType::Unranked(None) => write!(f, "_"),
        }
    }
}
