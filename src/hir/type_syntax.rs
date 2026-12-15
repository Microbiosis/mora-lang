//! CST 类型语法解析器：把 `TypeRef` 子树解析为可验证的 [`TypeAst`]。
//!
//! `TypeAst` 是源码类型语法进入语义类型系统的边界：它保留原始文本与 source-aware
//! 字节区间，并且只携带不含 `Unknown` / `Error` 的语义类型。残缺语法、额外 token、
//! 空泛型参数与恢复关键字都在这里拒绝，不能借用 `Type::Unknown` 继续下游。

use std::collections::HashSet;

use crate::common::ids::SourceId;
use crate::common::span::SourceSpan;
use crate::common::types::{DeviceType, DimExpr, DimOp, EffectRow, ShapeType, Type, TypeVarId};
use crate::common::{DType, Device, Literal, Span};
use crate::syntax::SyntaxKind;
use crate::syntax::green::{GreenChild, GreenNode};

/// 已通过恢复值检查的类型语法树。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeAst {
    text: String,
    span: SourceSpan,
    ty: Type,
}

impl TypeAst {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn span(&self) -> SourceSpan {
        self.span
    }

    pub fn ty(&self) -> &Type {
        &self.ty
    }

    pub fn into_type(self) -> Type {
        self.ty
    }
}

/// 类型语法边界错误；`code` 是稳定的生产诊断码。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSyntaxError {
    pub code: &'static str,
    pub message: String,
    pub span: SourceSpan,
}

fn empty_string_set() -> &'static HashSet<String> {
    static EMPTY: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(HashSet::new)
}

/// 类型解析上下文：泛型参数、同文件已声明类型名与 effect 标签。
pub struct TypeCtx<'a> {
    pub generic_params: &'a [String],
    pub declared_types: &'a HashSet<String>,
    pub effect_labels: &'a HashSet<String>,
}

impl<'a> TypeCtx<'a> {
    pub fn new(generic_params: &'a [String], declared_types: &'a HashSet<String>) -> Self {
        Self {
            generic_params,
            declared_types,
            effect_labels: empty_string_set(),
        }
    }

    pub fn with_effects(mut self, effect_labels: &'a HashSet<String>) -> Self {
        self.effect_labels = effect_labels;
        self
    }

    pub fn empty() -> Self {
        Self {
            generic_params: &[],
            declared_types: empty_string_set(),
            effect_labels: empty_string_set(),
        }
    }
}

/// 解析一个 `TypeRef` 子树，拒绝恢复值与未消费的语法。
pub fn parse_type_ast(node: &GreenNode, ctx: &TypeCtx<'_>) -> Result<TypeAst, TypeSyntaxError> {
    parse_type_ast_with_metadata(node, ctx, false)
}

/// 解析字段类型前缀；仅在调用方明确证明 `#[tag]` 属于字段元数据时剥离它。
pub fn parse_type_ast_with_metadata(
    node: &GreenNode,
    ctx: &TypeCtx<'_>,
    allow_field_metadata: bool,
) -> Result<TypeAst, TypeSyntaxError> {
    let mut tokens = Vec::new();
    let mut offset = 0usize;
    flatten(node, &mut tokens, &mut offset);
    let (tokens, text) = strip_field_metadata(tokens, node.to_text(), allow_field_metadata);
    parse_type_ast_tokens(tokens, ctx, node.source_id(), 0, text)
}

/// 红树入口：直接消费 `SyntaxNode` 的 token 流，并保留绝对字节偏移。
pub fn parse_type_ast_syntax(
    node: &crate::syntax::red::SyntaxNode,
    ctx: &TypeCtx<'_>,
) -> Result<TypeAst, TypeSyntaxError> {
    let allow_field_metadata = node.parent().is_some_and(|parent| {
        matches!(parent.kind(), SyntaxKind::FieldDef | SyntaxKind::VariantDef)
    });
    parse_type_ast_syntax_with_metadata(node, ctx, allow_field_metadata)
}

/// 带显式元数据上下文的红树入口；普通注解必须传 `false`。
pub fn parse_type_ast_syntax_with_metadata(
    node: &crate::syntax::red::SyntaxNode,
    ctx: &TypeCtx<'_>,
    allow_field_metadata: bool,
) -> Result<TypeAst, TypeSyntaxError> {
    let base = node.offset() as usize;
    let tokens = node
        .descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .map(|token| {
            (
                token.kind(),
                token.text().to_string(),
                token.offset() as usize - base,
            )
        })
        .collect();
    let (tokens, text) = strip_field_metadata(tokens, node.to_text(), allow_field_metadata);
    parse_type_ast_tokens(tokens, ctx, node.green().source_id(), base, text)
}

pub(crate) fn parse_type_ast_tokens(
    tokens: Vec<(SyntaxKind, String)>,
    ctx: &TypeCtx<'_>,
    source_id: SourceId,
    base: usize,
    text: String,
) -> Result<TypeAst, TypeSyntaxError> {
    let end = base + text.len();
    let span = SourceSpan::new(source_id, base, end);
    let mut cursor = Cursor {
        tokens,
        pos: 0,
        ctx,
        invalid: false,
        code: "E2001",
        message: String::new(),
    };
    let ty = cursor.union_type();
    let consumed = cursor.pos == cursor.tokens.len();
    if cursor.invalid || !consumed || contains_recovery(&ty) {
        let code = if cursor.invalid { cursor.code } else { "E2001" };
        let message = if cursor.invalid {
            cursor.message
        } else if !consumed {
            "type syntax contains unexpected trailing tokens".to_string()
        } else {
            "type syntax contains a recovery value".to_string()
        };
        return Err(TypeSyntaxError {
            code,
            message,
            span,
        });
    }
    Ok(TypeAst { text, span, ty })
}

fn flatten(node: &GreenNode, out: &mut Vec<(SyntaxKind, String, usize)>, offset: &mut usize) {
    for child in node.children() {
        match child {
            GreenChild::Token(token) => {
                if !token.kind().is_trivia() {
                    out.push((token.kind(), token.text().to_string(), *offset));
                }
                *offset += token.text_len() as usize;
            }
            GreenChild::Node(inner) => flatten(inner, out, offset),
        }
    }
}

fn strip_field_metadata(
    mut tokens: Vec<(SyntaxKind, String, usize)>,
    mut text: String,
    allow_field_metadata: bool,
) -> (Vec<(SyntaxKind, String)>, String) {
    if allow_field_metadata
        && let Some(hash) = tokens
            .iter()
            .position(|(kind, _, _)| *kind == SyntaxKind::Hash)
        && tokens
            .get(hash + 1)
            .is_some_and(|(kind, _, _)| *kind == SyntaxKind::LBracket)
        && tokens
            .get(hash + 2)
            .is_some_and(|(kind, name, _)| *kind == SyntaxKind::Ident && name == "tag")
        && field_metadata_suffix_is_valid(&tokens[hash..])
    {
        let cut = tokens[hash].2;
        tokens.truncate(hash);
        text.truncate(cut);
    }
    (
        tokens
            .into_iter()
            .map(|(kind, text, _)| (kind, text))
            .collect(),
        text,
    )
}

fn field_metadata_suffix_is_valid(tokens: &[(SyntaxKind, String, usize)]) -> bool {
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index].0 != SyntaxKind::Hash
            || tokens.get(index + 1).map(|token| token.0) != Some(SyntaxKind::LBracket)
            || !tokens
                .get(index + 2)
                .is_some_and(|(kind, name, _)| *kind == SyntaxKind::Ident && name == "tag")
            || tokens.get(index + 3).map(|token| token.0) != Some(SyntaxKind::LParen)
        {
            return false;
        }
        index += 4;
        let mut depth = 1usize;
        while index < tokens.len() && depth > 0 {
            match tokens[index].0 {
                SyntaxKind::LParen => depth += 1,
                SyntaxKind::RParen => depth -= 1,
                _ => {}
            }
            index += 1;
        }
        if depth != 0 || tokens.get(index).map(|token| token.0) != Some(SyntaxKind::RBracket) {
            return false;
        }
        index += 1;
    }
    true
}

struct Cursor<'a, 'c> {
    tokens: Vec<(SyntaxKind, String)>,
    pos: usize,
    ctx: &'c TypeCtx<'a>,
    invalid: bool,
    code: &'static str,
    message: String,
}

impl<'a, 'c> Cursor<'a, 'c> {
    fn invalid(&mut self, message: impl Into<String>) {
        self.invalid_with_code("E2001", message);
    }

    fn invalid_with_code(&mut self, code: &'static str, message: impl Into<String>) {
        if !self.invalid {
            self.invalid = true;
            self.code = code;
            self.message = message.into();
        }
    }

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
                let name = self.trait_name();
                let generics = if self.peek() == Some(SyntaxKind::Less) {
                    self.generic_args()
                } else {
                    Vec::new()
                };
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
                Type::ConstInt(self.integer_literal())
            }
            Some(SyntaxKind::Ident) => self.named_type(),
            Some(SyntaxKind::FnKw) => self.function_type(),
            Some(SyntaxKind::LParen) => self.parenthesized_or_tuple_type(),
            Some(SyntaxKind::Amp) | Some(SyntaxKind::AmpMut) => {
                self.bump();
                self.single_type()
            }
            // 结构体/impl 头部的前置 const 泛型参数表：`<const IN: int, const OUT: int> Linear<IN, OUT>`。
            Some(SyntaxKind::Less) => {
                self.const_param_list();
                self.single_type()
            }
            _ => {
                self.invalid("expected a type");
                if self.peek().is_some() {
                    self.bump();
                }
                Type::Unknown
            }
        }
    }

    fn parenthesized_or_tuple_type(&mut self) -> Type {
        self.bump(); // '('
        if self.eat(SyntaxKind::RParen) {
            return Type::Tuple(Vec::new());
        }
        let mut items = vec![self.union_type()];
        while self.eat(SyntaxKind::Comma) {
            if self.peek() == Some(SyntaxKind::RParen) {
                self.invalid("tuple type must not end with a comma");
                self.bump();
                break;
            }
            items.push(self.union_type());
        }
        if !self.eat(SyntaxKind::RParen) {
            self.invalid("expected ')' after parenthesized type");
        }
        if items.len() == 1 {
            items.remove(0)
        } else {
            Type::Tuple(items.into_iter().map(Box::new).collect())
        }
    }

    fn function_type(&mut self) -> Type {
        self.bump(); // 'fn'
        if !self.eat(SyntaxKind::LParen) {
            self.invalid("expected '(' after 'fn' in function type");
            return Type::Unknown;
        }
        let mut params = Vec::new();
        if !self.eat(SyntaxKind::RParen) {
            loop {
                params.push(self.union_type());
                if self.eat(SyntaxKind::Comma) {
                    if self.peek() == Some(SyntaxKind::RParen) {
                        self.invalid("function type parameters must not end with a comma");
                        self.bump();
                        break;
                    }
                    continue;
                }
                if !self.eat(SyntaxKind::RParen) {
                    self.invalid("expected ')' after function type parameters");
                }
                break;
            }
        }
        if !self.eat(SyntaxKind::Arrow) {
            self.invalid("expected '->' in function type");
            return Type::Unknown;
        }
        let ret = self.union_type();
        let row = self.function_type_effect_row();
        Type::curried_arrow(&params, ret, &row)
    }

    fn function_type_effect_row(&mut self) -> EffectRow {
        let Some(first) = self.current_effect_label() else {
            return EffectRow::Empty;
        };
        if first == "pure" {
            self.bump();
            if self.peek() == Some(SyntaxKind::Comma) {
                self.invalid("pure 不能与其他 effect 标签同时出现");
            }
            return EffectRow::Empty;
        }
        let mut labels = vec![first];
        self.bump();
        while self.peek() == Some(SyntaxKind::Comma) && self.next_after_comma_is_effect_label() {
            self.bump(); // ','
            let Some(label) = self.current_effect_label() else {
                break;
            };
            if label == "pure" {
                self.invalid("pure 不能与其他 effect 标签同时出现");
                return EffectRow::Empty;
            }
            if !labels.iter().any(|seen| seen == &label) {
                labels.push(label);
            }
            self.bump();
        }
        let mut row = EffectRow::Empty;
        for label in labels.into_iter().rev() {
            row = EffectRow::Cons(label, Box::new(row));
        }
        row
    }

    fn current_effect_label(&self) -> Option<String> {
        if self.peek() != Some(SyntaxKind::Ident) {
            return None;
        }
        let label = self.text();
        self.is_effect_label_text(label).then(|| label.to_string())
    }

    fn next_after_comma_is_effect_label(&self) -> bool {
        match self.tokens.get(self.pos + 1) {
            Some((SyntaxKind::Ident, text)) => self.is_effect_label_text(text),
            _ => false,
        }
    }

    fn is_effect_label_text(&self, text: &str) -> bool {
        matches!(text, "pure" | "io" | "async" | "stm") || self.ctx.effect_labels.contains(text)
    }

    /// 跳过前置的 `<const N: int, ...>` 参数表，返回后仍处于被声明类型名处。
    fn const_param_list(&mut self) {
        if !self.eat(SyntaxKind::Less) {
            self.invalid("expected '<' before const generic parameters");
            return;
        }
        if self.eat_greater() {
            self.invalid("const generic parameter list must not be empty");
            return;
        }
        loop {
            let mut requires_type = false;
            if self.peek() == Some(SyntaxKind::Ident)
                && matches!(self.text(), "const" | "dtype" | "device")
            {
                requires_type = self.text() == "const";
                self.bump();
            }
            if self.peek() != Some(SyntaxKind::Ident) {
                self.invalid("expected a const generic parameter name");
            } else {
                self.bump();
            }
            if self.eat(SyntaxKind::Colon) {
                self.single_type();
            } else if requires_type {
                self.invalid("expected ':' after const generic parameter name");
            }
            if self.eat(SyntaxKind::Comma) {
                if matches!(self.peek(), Some(SyntaxKind::Greater | SyntaxKind::Shr)) {
                    self.invalid("const generic parameter list must not end with a comma");
                    self.eat_greater();
                    return;
                }
                continue;
            }
            if !self.eat_greater() {
                self.invalid("expected '>' after const generic parameters");
            }
            return;
        }
    }

    fn ident_text(&mut self) -> String {
        let text = self.text().to_string();
        self.bump();
        text
    }

    fn integer_literal(&mut self) -> i64 {
        let kind = self.peek().expect("integer literal token");
        let text = self.text().to_string();
        self.bump();
        match crate::hir::literal_syntax::parse_literal(kind, &text, Span::new(0, 0)) {
            Ok(Literal::Int(value, _)) | Ok(Literal::TypedInt(value, _, _)) => value,
            Ok(other) => {
                self.invalid(format!("expected an integer literal, got {other:?}"));
                0
            }
            Err(error) => {
                self.invalid(format!("invalid integer literal: {error}"));
                0
            }
        }
    }

    fn trait_name(&mut self) -> String {
        if self.peek() != Some(SyntaxKind::Ident) {
            self.invalid("expected a trait name after 'dyn'");
            return String::new();
        }
        let name = self.ident_text();
        if let Some(message) = validate_trait_name(&name) {
            self.invalid(message);
        }
        name
    }

    fn generic_args(&mut self) -> Vec<Type> {
        if !self.eat(SyntaxKind::Less) {
            self.invalid("expected '<' before generic arguments");
            return Vec::new();
        }
        if self.eat_greater() {
            self.invalid("generic argument list must not be empty");
            return Vec::new();
        }
        let mut args = Vec::new();
        loop {
            args.push(self.union_type());
            if self.eat(SyntaxKind::Comma) {
                if matches!(self.peek(), Some(SyntaxKind::Greater | SyntaxKind::Shr)) {
                    self.invalid("generic argument list must not end with a comma");
                }
                continue;
            }
            break;
        }
        if !self.eat_greater() {
            self.invalid("expected '>' after generic arguments");
        }
        args
    }

    fn named_type(&mut self) -> Type {
        let name = self.text().to_string();
        let lower = name.to_lowercase();
        if is_recovery_name(&name) {
            self.bump();
            self.invalid(format!("'{name}' is a recovery value, not a source type"));
            return Type::Unknown;
        }
        let has_generics = matches!(
            self.tokens.get(self.pos + 1).map(|(kind, _)| *kind),
            Some(SyntaxKind::Less)
        );
        if lower == "fin" {
            if has_generics {
                return self.fin_type();
            }
            self.bump();
            self.invalid("'fin' requires a dimension bound (e.g. fin<4>)");
            return Type::Unknown;
        }
        if has_generics && lower == "tensor" {
            return self.tensor_type();
        }
        if has_generics {
            self.bump();
            let args = self.generic_args();
            let arity = match lower.as_str() {
                "list" | "channel" | "task_handle" | "taskhandle" => Some(1),
                "dict" | "result" => Some(2),
                _ => None,
            };
            if arity.is_some_and(|expected| expected != args.len()) {
                self.invalid(format!(
                    "'{name}' expects {} generic arguments, got {}",
                    arity.expect("checked above"),
                    args.len()
                ));
            }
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

    fn primitive(&mut self, name: &str, lower: &str) -> Type {
        match lower {
            "int" => Type::Int,
            "number" => Type::Union(vec![Type::Int, Type::Float]),
            "float" => Type::Float,
            "string" => Type::String,
            "bytes" => Type::Bytes,
            "char" => Type::Char,
            "bool" => Type::Bool,
            "nil" => Type::Nil,
            "casterror" => Type::CastError,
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
            "channel" | "task_handle" | "taskhandle" => {
                self.invalid_with_code(
                    "E2002",
                    format!("'{name}' requires 1 generic type argument (e.g. '{name}<T>')"),
                );
                Type::Unknown
            }
            "tensor" => Type::any_tensor(),
            "dyntensor" | "dyn_tensor" => Type::DynTensor,
            "any" => Type::Any,
            _ => self.concrete_or_trait(name.to_string(), Vec::new()),
        }
    }

    fn fin_type(&mut self) -> Type {
        self.bump(); // fin
        if !self.eat(SyntaxKind::Less) {
            self.invalid("expected '<' after 'fin'");
            return Type::Unknown;
        }
        if matches!(self.peek(), Some(SyntaxKind::Greater | SyntaxKind::Shr)) {
            self.invalid("fin<N> requires a dimension bound");
            self.eat_greater();
            return Type::Unknown;
        }
        let dim = self.dim_expr();
        if !self.eat_greater() {
            self.invalid("expected '>' after fin<N> bound");
        }
        Type::Fin(dim)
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
        if !self.eat_greater() {
            self.invalid("expected '>' after tensor type arguments");
        }
        Type::Tensor {
            dtype: Box::new(dtype),
            shape,
            device,
        }
    }

    fn shape(&mut self) -> ShapeType {
        if self.eat(SyntaxKind::LBracket) {
            let mut dims = Vec::new();
            if self.eat(SyntaxKind::RBracket) {
                return ShapeType::Ranked(dims);
            }
            loop {
                if matches!(
                    self.peek(),
                    None | Some(SyntaxKind::Comma | SyntaxKind::RBracket)
                ) {
                    self.invalid("expected a tensor dimension");
                    if self.peek().is_some() {
                        self.bump();
                    }
                    break;
                }
                dims.push(self.dim_expr());
                if !self.eat(SyntaxKind::Comma) {
                    if !self.eat(SyntaxKind::RBracket) {
                        self.invalid("expected ']' after tensor shape");
                    }
                    break;
                }
                if self.peek() == Some(SyntaxKind::RBracket) {
                    self.invalid("tensor shape must not end with a comma");
                    self.bump();
                    break;
                }
            }
            return ShapeType::Ranked(dims);
        }
        if self.peek() == Some(SyntaxKind::Ident) {
            let name = self.ident_text();
            if is_recovery_name(&name) {
                self.invalid(format!("'{name}' is a recovery value, not a tensor shape"));
                return ShapeType::Unranked(None);
            }
            if name == "_" {
                return ShapeType::Unranked(None);
            }
            return ShapeType::Unranked(Some(TypeVarId::Rigid(name)));
        }
        self.invalid("expected a tensor shape");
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
            if !self.eat(SyntaxKind::RParen) {
                self.invalid("expected ')' after tensor dimension expression");
            }
            return inner;
        }
        match self.peek() {
            Some(SyntaxKind::IntLit) | Some(SyntaxKind::TypedIntLit) => {
                let value = self.integer_literal();
                match usize::try_from(value) {
                    Ok(value) => DimExpr::Known(value),
                    Err(_) => {
                        self.invalid("tensor dimension must be a non-negative integer");
                        DimExpr::Symbolic("_".to_string())
                    }
                }
            }
            Some(SyntaxKind::Ident) => {
                let name = self.text().to_string();
                self.bump();
                if is_recovery_name(&name) {
                    self.invalid(format!(
                        "'{name}' is a recovery value, not a tensor dimension"
                    ));
                    DimExpr::Symbolic("_".to_string())
                } else {
                    DimExpr::Symbolic(name)
                }
            }
            _ => {
                self.invalid("expected a tensor dimension");
                DimExpr::Symbolic("_".to_string())
            }
        }
    }

    fn device(&mut self) -> DeviceType {
        let name = if self.peek() == Some(SyntaxKind::Ident) {
            self.ident_text()
        } else {
            self.invalid("expected a tensor device");
            return DeviceType::Var(TypeVarId::Rigid("<error>".to_string()));
        };
        if is_recovery_name(&name) {
            self.invalid(format!("'{name}' is a recovery value, not a tensor device"));
            return DeviceType::Var(TypeVarId::Rigid("<error>".to_string()));
        }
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
        let value = self.text().parse().unwrap_or_else(|_| {
            self.invalid("expected an integer device index");
            0
        });
        self.bump();
        value
    }
}

pub(crate) fn validate_trait_name(name: &str) -> Option<String> {
    if is_recovery_name(name) {
        Some(format!("'{name}' is a recovery value, not a source type"))
    } else {
        None
    }
}

fn is_recovery_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("unknown") || name.eq_ignore_ascii_case("error")
}

fn first_or_unknown(mut args: Vec<Type>) -> Type {
    if args.is_empty() {
        Type::Unknown
    } else {
        args.remove(0)
    }
}

fn contains_recovery(ty: &Type) -> bool {
    match ty {
        Type::Unknown | Type::Error => true,
        Type::List(inner) | Type::Channel(inner) | Type::TaskHandle(inner) => {
            contains_recovery(inner)
        }
        Type::Cons(head, tail) | Type::Arrow(head, tail, _) => {
            contains_recovery(head) || contains_recovery(tail)
        }
        Type::Dict(key, value) | Type::Result_(key, value) => {
            contains_recovery(key) || contains_recovery(value)
        }
        Type::Tuple(items) => items.iter().any(|item| contains_recovery(item)),
        Type::Union(items) => items.iter().any(contains_recovery),
        Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
            generics.iter().any(contains_recovery)
        }
        Type::Concrete {
            generics, traits, ..
        } => generics.iter().any(contains_recovery) || traits.iter().any(contains_recovery),
        Type::ForAll(_, inner) => contains_recovery(inner),
        Type::Tensor { dtype, .. } => contains_recovery(dtype),
        _ => false,
    }
}
