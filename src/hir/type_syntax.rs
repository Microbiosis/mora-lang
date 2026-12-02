//! CST 类型语法解析器：把 `TypeRef` 子树解析为 `Type`。
//!
//! 这是 Stage B 前端的类型语法唯一入口（`旧前端/syntax.rs` 的实现将随 B5 退役）。规则与
//! 现有实现逐条对齐，因此迁移期新旧两条前端对同一注解给出同一 `Type`：
//!
//! - 单类型 + `|` 联合（单成员不包装 `Union`）
//! - `list<T>` / `dict<K,V>` / `result<T,E>` / `channel<T>` / `task_handle<T>`
//! - `Tensor<dtype, shape, device>`（dtype、形状维度表达式、设备三元组）
//! - `dyn Trait<...>`、`nil`、`self`、常量整数实参、小写 dtype 名、泛型参数
//! - 未知标识符：已声明类型名 → `Trait`（与旧实现一致），否则 → `Concrete`（保留名字）
//!
//! 与旧实现的差异：语法残缺不再返回 `None` 中断整份解析，而是产出 `Type::Unknown` ——
//! 容错职责在 CST（`ErrorNode`）与后续诊断层，类型解析器不制造第二条失败路径。

use std::collections::HashSet;

use crate::common::types::{DeviceType, DimExpr, DimOp, ShapeType, Type, TypeVarId};
use crate::common::{DType, Device};
use crate::syntax::SyntaxKind;
use crate::syntax::green::{GreenChild, GreenNode};

/// 类型解析上下文：泛型参数与同文件已声明类型名。
pub struct TypeCtx<'a> {
    pub generic_params: &'a [String],
    pub declared_types: &'a HashSet<String>,
}

impl<'a> TypeCtx<'a> {
    pub fn new(generic_params: &'a [String], declared_types: &'a HashSet<String>) -> Self {
        Self {
            generic_params,
            declared_types,
        }
    }

    pub fn empty() -> Self {
        static EMPTY: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
        Self {
            generic_params: &[],
            declared_types: EMPTY.get_or_init(HashSet::new),
        }
    }
}

/// 解析一个 `TypeRef` 子树。
pub fn parse_type_ref(node: &GreenNode, ctx: &TypeCtx<'_>) -> Type {
    let mut tokens = Vec::new();
    flatten(node, &mut tokens);
    let mut cursor = Cursor {
        tokens,
        pos: 0,
        ctx,
    };
    cursor.union_type()
}

/// 红树入口：直接消费 `SyntaxNode` 的 token 流（HIR lowering 的调用点）。
pub fn parse_type_ref_syntax(node: &crate::syntax::red::SyntaxNode, ctx: &TypeCtx<'_>) -> Type {
    let tokens: Vec<(SyntaxKind, String)> = node
        .descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .map(|token| (token.kind(), token.text().to_string()))
        .collect();
    let mut cursor = Cursor {
        tokens,
        pos: 0,
        ctx,
    };
    cursor.union_type()
}

fn flatten(node: &GreenNode, out: &mut Vec<(SyntaxKind, String)>) {
    for child in node.children() {
        match child {
            GreenChild::Token(token) => {
                if !token.kind().is_trivia() {
                    out.push((token.kind(), token.text().to_string()));
                }
            }
            GreenChild::Node(inner) => flatten(inner, out),
        }
    }
}

struct Cursor<'a, 'c> {
    tokens: Vec<(SyntaxKind, String)>,
    pos: usize,
    ctx: &'c TypeCtx<'a>,
}

impl<'a, 'c> Cursor<'a, 'c> {
    fn peek(&self) -> Option<SyntaxKind> {
        self.tokens.get(self.pos).map(|(kind, _)| *kind)
    }

    fn text(&self) -> &str {
        self.tokens
            .get(self.pos)
            .map(|(_, text)| text.as_str())
            .unwrap_or("")
    }

    fn bump(&mut self) {
        self.pos += 1;
    }

    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.peek() == Some(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// 消费一个 `>`：把词法层的 `>>`（Shr）拆成两个单独的 `>`。
    fn eat_greater(&mut self) -> bool {
        match self.peek() {
            Some(SyntaxKind::Greater) => {
                self.bump();
                true
            }
            Some(SyntaxKind::Shr) => {
                if let Some(token) = self.tokens.get_mut(self.pos) {
                    *token = (SyntaxKind::Greater, ">".to_string());
                }
                true
            }
            _ => false,
        }
    }

    fn union_type(&mut self) -> Type {
        let mut members = vec![self.single_type()];
        while self.eat(SyntaxKind::Pipe) {
            members.push(self.single_type());
        }
        if members.len() == 1 {
            members.pop().expect("len == 1")
        } else {
            Type::Union(members)
        }
    }

    fn single_type(&mut self) -> Type {
        match self.peek() {
            Some(SyntaxKind::DynKw) => {
                self.bump();
                let name = self.ident_text();
                let generics = self.generic_args();
                Type::TraitObject {
                    trait_name: name,
                    generics,
                }
            }
            Some(SyntaxKind::NilKw) => {
                self.bump();
                Type::Nil
            }
            Some(SyntaxKind::SelfKw) => {
                self.bump();
                Type::Trait {
                    name: "Self".to_string(),
                    generics: Vec::new(),
                }
            }
            Some(SyntaxKind::IntLit) | Some(SyntaxKind::TypedIntLit) => {
                let value = self.text().parse::<i64>().unwrap_or(0);
                self.bump();
                Type::ConstInt(value)
            }
            Some(SyntaxKind::Ident) => self.named_type(),
            Some(SyntaxKind::LParen) => {
                self.bump();
                let inner = self.union_type();
                self.eat(SyntaxKind::RParen);
                inner
            }
            Some(SyntaxKind::Amp) | Some(SyntaxKind::AmpMut) => {
                self.bump();
                self.single_type()
            }
            // 结构体/impl 头部的前置 const 泛型参数表：`<const IN: int, const OUT: int> Linear<IN, OUT>`。
            Some(SyntaxKind::Less) => {
                self.const_param_list();
                self.single_type()
            }
            _ => Type::Unknown,
        }
    }

    /// 跳过前置的 `<const N: int, ...>` 参数表，返回后仍处于被声明类型名处。
    fn const_param_list(&mut self) {
        if !self.eat(SyntaxKind::Less) {
            return;
        }
        loop {
            if self.eat_greater() {
                break;
            }
            if self.peek() == Some(SyntaxKind::Ident)
                && matches!(self.text(), "const" | "dtype" | "device")
            {
                self.bump();
            }
            if self.peek() == Some(SyntaxKind::Ident) {
                self.bump();
            }
            if self.eat(SyntaxKind::Colon) {
                self.single_type();
            }
            if self.eat(SyntaxKind::Comma) {
                continue;
            }
            self.eat_greater();
            break;
        }
    }

    fn ident_text(&mut self) -> String {
        let text = self.text().to_string();
        self.bump();
        text
    }

    fn generic_args(&mut self) -> Vec<Type> {
        if !self.eat(SyntaxKind::Less) {
            return Vec::new();
        }
        let mut args = Vec::new();
        loop {
            args.push(self.union_type());
            if self.eat(SyntaxKind::Comma) {
                continue;
            }
            break;
        }
        self.eat_greater();
        args
    }

    fn named_type(&mut self) -> Type {
        let name = self.text().to_string();
        let lower = name.to_lowercase();
        let has_generics = matches!(
            self.tokens.get(self.pos + 1).map(|(kind, _)| *kind),
            Some(SyntaxKind::Less)
        );
        if has_generics && lower == "tensor" {
            return self.tensor_type();
        }
        if has_generics {
            self.bump();
            let args = self.generic_args();
            return match lower.as_str() {
                "list" => Type::List(Box::new(first_or_unknown(args))),
                "channel" => Type::Channel(Box::new(first_or_unknown(args))),
                "task_handle" | "taskhandle" => Type::TaskHandle(Box::new(first_or_unknown(args))),
                "dict" => {
                    let mut iter = args.into_iter();
                    let key = iter.next().unwrap_or(Type::Unknown);
                    let value = iter.next().unwrap_or(Type::Unknown);
                    Type::Dict(Box::new(key), Box::new(value))
                }
                "result" => {
                    let mut iter = args.into_iter();
                    let ok = iter.next().unwrap_or(Type::Unknown);
                    let err = iter.next().unwrap_or(Type::String);
                    Type::Result_(Box::new(ok), Box::new(err))
                }
                _ => self.concrete_or_trait(name, args),
            };
        }
        self.bump();
        if let Some(stored) = self.rigid_generic(&name) {
            return Type::TypeVar(TypeVarId::Rigid(stored));
        }
        if let Some(dtype) = DType::from_name(&lower) {
            return Type::from_dtype(dtype);
        }
        match lower.as_str() {
            "cpu" => return Type::Device(Device::Cpu),
            "cuda" => return Type::Device(Device::Cuda(self.device_index())),
            "metal" => return Type::Device(Device::Metal(self.device_index())),
            "vulkan" => return Type::Device(Device::Vulkan(self.device_index())),
            _ => {}
        }
        self.primitive(&name, &lower)
    }

    fn concrete_or_trait(&self, name: String, generics: Vec<Type>) -> Type {
        if self.ctx.declared_types.contains(&name) {
            Type::Trait { name, generics }
        } else {
            Type::Concrete {
                name,
                generics,
                traits: Vec::new(),
            }
        }
    }

    fn rigid_generic(&self, name: &str) -> Option<String> {
        self.ctx
            .generic_params
            .iter()
            .find(|param| param.eq_ignore_ascii_case(name))
            .cloned()
    }

    fn primitive(&self, name: &str, lower: &str) -> Type {
        match lower {
            "int" => Type::Int,
            "number" => Type::Union(vec![Type::Int, Type::Float]),
            "float" => Type::Float,
            "string" => Type::String,
            "bytes" => Type::Bytes,
            "char" => Type::Char,
            "bool" => Type::Bool,
            "nil" => Type::Nil,
            "context" => Type::Context,
            "tcp_listener" | "tcplistener" => Type::TcpListener,
            "tcp_stream" | "tcpstream" => Type::TcpStream,
            "tls_listener" | "tlslistener" => Type::TlsListener,
            "tls_stream" | "tlsstream" => Type::TlsStream,
            "compute_dag" | "computedag" => Type::ComputeDag,
            "kv_allocator" | "kvallocator" => Type::KVAllocator,
            "memory_pool" | "memorypool" => Type::MemoryPool,
            "process_group" | "processgroup" => Type::ProcessGroup,
            "trace_profiler" | "traceprofiler" => Type::TraceProfiler,
            "checked_path" | "checkedpath" => Type::CheckedPath,
            "gpu_kernel" | "gpukernel" => Type::GpuKernel(None),
            "channel" => Type::Channel(Box::new(Type::Any)),
            "task_handle" | "taskhandle" => Type::TaskHandle(Box::new(Type::Any)),
            "tensor" => Type::any_tensor(),
            "dyntensor" | "dyn_tensor" => Type::DynTensor,
            "any" => Type::Any,
            "unknown" => Type::Unknown,
            _ => self.concrete_or_trait(name.to_string(), Vec::new()),
        }
    }

    fn tensor_type(&mut self) -> Type {
        self.bump(); // Tensor
        self.eat(SyntaxKind::Less);
        let dtype = self.union_type();
        let (shape, device) = if self.eat(SyntaxKind::Comma) {
            let shape = self.shape();
            let device = if self.eat(SyntaxKind::Comma) {
                self.device()
            } else {
                DeviceType::Concrete(Device::Cpu)
            };
            (shape, device)
        } else {
            (ShapeType::Unranked(None), DeviceType::Concrete(Device::Cpu))
        };
        self.eat_greater();
        Type::Tensor {
            dtype: Box::new(dtype),
            shape,
            device,
        }
    }

    fn shape(&mut self) -> ShapeType {
        if self.eat(SyntaxKind::LBracket) {
            let mut dims = Vec::new();
            while !self.eat(SyntaxKind::RBracket) {
                dims.push(self.dim_expr());
                if !self.eat(SyntaxKind::Comma) {
                    self.eat(SyntaxKind::RBracket);
                    break;
                }
            }
            return ShapeType::Ranked(dims);
        }
        if self.peek() == Some(SyntaxKind::Ident) {
            let name = self.ident_text();
            if name == "_" {
                return ShapeType::Unranked(None);
            }
            return ShapeType::Unranked(Some(TypeVarId::Rigid(name)));
        }
        ShapeType::Unranked(None)
    }

    fn dim_expr(&mut self) -> DimExpr {
        let mut lhs = self.dim_term();
        loop {
            let op = if self.eat(SyntaxKind::Plus) {
                DimOp::Add
            } else if self.eat(SyntaxKind::Minus) {
                DimOp::Sub
            } else {
                break;
            };
            let rhs = self.dim_term();
            lhs = DimExpr::BinOp(op, Box::new(lhs), Box::new(rhs)).simplify();
        }
        lhs
    }

    fn dim_term(&mut self) -> DimExpr {
        let mut lhs = self.dim_atom();
        loop {
            let op = if self.eat(SyntaxKind::Star) {
                DimOp::Mul
            } else if self.eat(SyntaxKind::Slash) {
                DimOp::Div
            } else {
                break;
            };
            let rhs = self.dim_atom();
            lhs = DimExpr::BinOp(op, Box::new(lhs), Box::new(rhs)).simplify();
        }
        lhs
    }

    fn dim_atom(&mut self) -> DimExpr {
        if self.eat(SyntaxKind::LParen) {
            let inner = self.dim_expr();
            self.eat(SyntaxKind::RParen);
            return inner;
        }
        match self.peek() {
            Some(SyntaxKind::IntLit) | Some(SyntaxKind::TypedIntLit) => {
                let value: i64 = self
                    .text()
                    .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                    .parse()
                    .unwrap_or(0);
                self.bump();
                DimExpr::Known(usize::try_from(value).unwrap_or(0))
            }
            Some(SyntaxKind::Ident) => {
                let name = self.text().to_string();
                self.bump();
                DimExpr::Symbolic(name)
            }
            _ => DimExpr::Symbolic("_".to_string()),
        }
    }

    fn device(&mut self) -> DeviceType {
        let name = if self.peek() == Some(SyntaxKind::Ident) {
            self.ident_text()
        } else {
            return DeviceType::Any;
        };
        let lower = name.to_lowercase();
        match lower.as_str() {
            "_" | "any" => DeviceType::Any,
            "cpu" => DeviceType::Concrete(Device::Cpu),
            "cuda" => DeviceType::Concrete(Device::Cuda(self.device_index())),
            "metal" => DeviceType::Concrete(Device::Metal(self.device_index())),
            "vulkan" => DeviceType::Concrete(Device::Vulkan(self.device_index())),
            _ => DeviceType::Var(TypeVarId::Rigid(name)),
        }
    }

    fn device_index(&mut self) -> u16 {
        if !self.eat(SyntaxKind::Colon) {
            return 0;
        }
        let value: u16 = self.text().parse().unwrap_or(0);
        self.bump();
        value
    }
}

fn first_or_unknown(mut args: Vec<Type>) -> Type {
    if args.is_empty() {
        Type::Unknown
    } else {
        args.remove(0)
    }
}
