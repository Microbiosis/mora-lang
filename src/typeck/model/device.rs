//! DeviceType 的设备兼容判定与显示。

use crate::common::types::{DeviceType, TypeVarId};

impl DeviceType {
    pub fn compatible_with(&self, other: &DeviceType) -> bool {
        match (self, other) {
            (DeviceType::Any, _) | (_, DeviceType::Any) => true,
            (DeviceType::Var(TypeVarId::Meta(_)), _) | (_, DeviceType::Var(TypeVarId::Meta(_))) => {
                true
            }
            (DeviceType::Var(TypeVarId::Rigid(a)), DeviceType::Var(TypeVarId::Rigid(b))) => a == b,
            (DeviceType::Concrete(a), DeviceType::Concrete(b)) => a == b,
            _ => false,
        }
    }
}

impl std::fmt::Display for DeviceType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeviceType::Concrete(d) => write!(f, "{d}"),
            DeviceType::Var(v) => write!(f, "{v}"),
            DeviceType::Any => write!(f, "_"),
        }
    }
}
