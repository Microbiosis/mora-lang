//! MORABC02 编码侧：ByteWriter 与全部 write_* 序列化函数。

use super::*;
use crate::mir::control::ir::*;

pub(super) struct ByteWriter {
    pub(super) buf: Vec<u8>,
}

impl ByteWriter {
    pub(super) fn new() -> Self {
        Self {
            buf: Vec::with_capacity(4096),
        }
    }

    #[inline]
    pub(super) fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    #[inline]
    pub(super) fn write_bool(&mut self, v: bool) {
        self.write_u8(u8::from(v));
    }

    #[inline]
    pub(super) fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub(super) fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub(super) fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub(super) fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub(super) fn write_f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    #[inline]
    pub(super) fn write_f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    #[inline]
    pub(super) fn write_var_u32(&mut self, mut v: u32) {
        while v >= 0x80 {
            self.buf.push((v as u8 & 0x7f) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    #[inline]
    pub(super) fn write_var_u64(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push((v as u8 & 0x7f) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    pub(super) fn write_len(&mut self, len: usize) -> MoraResult<()> {
        let v = u32::try_from(len)
            .map_err(|_| MoraError::Serialization("bytecode collection exceeds u32".to_string()))?;
        self.write_var_u32(v);
        Ok(())
    }

    pub(super) fn write_str(&mut self, s: &str) -> MoraResult<()> {
        let bytes = s.as_bytes();
        self.write_len(bytes.len())?;
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    pub(super) fn write_opt_str(&mut self, s: Option<&str>) -> MoraResult<()> {
        match s {
            None => self.write_u8(0),
            Some(v) => {
                self.write_u8(1);
                self.write_str(v)?;
            }
        }
        Ok(())
    }

    pub(super) fn write_sym(&mut self, id: SymId) {
        self.write_var_u32(id.0);
    }

    pub(super) fn write_block(&mut self, id: BlockId) {
        self.write_var_u32(id.0);
    }

    pub(super) fn write_fn(&mut self, id: FnId) {
        self.write_var_u32(id.0);
    }

    pub(super) fn write_reg(&mut self, r: VReg) {
        self.write_var_u32(r.0);
    }

    pub(super) fn write_local(&mut self, s: LocalSlot) {
        self.write_var_u32(u32::from(s.0));
    }

    pub(super) fn write_upvalue(&mut self, s: UpvalueSlot) {
        self.write_var_u32(u32::from(s.0));
    }

    pub(super) fn write_global(&mut self, s: GlobalSlot) {
        self.write_var_u32(u32::from(s.0));
    }

    pub(super) fn write_regs(&mut self, regs: &[VReg]) -> MoraResult<()> {
        self.write_len(regs.len())?;
        for &r in regs {
            self.write_reg(r);
        }
        Ok(())
    }

    pub(super) fn write_named_regs(&mut self, named: &[(SymId, VReg)]) -> MoraResult<()> {
        self.write_len(named.len())?;
        for &(sym, r) in named {
            self.write_sym(sym);
            self.write_reg(r);
        }
        Ok(())
    }

    pub(super) fn write_captures(&mut self, caps: &[CaptureSource]) -> MoraResult<()> {
        self.write_len(caps.len())?;
        for cap in caps {
            match *cap {
                CaptureSource::ParentLocal(s) => {
                    self.write_u8(0);
                    self.write_local(s);
                }
                CaptureSource::ParentUpvalue(s) => {
                    self.write_u8(1);
                    self.write_upvalue(s);
                }
            }
        }
        Ok(())
    }
}

pub(super) fn encode_builtin_fn_id(id: BuiltinFnId) -> u8 {
    match id {
        BuiltinFnId::Apply => 0,
        BuiltinFnId::Atom => 1,
        BuiltinFnId::Bool => 2,
        BuiltinFnId::Car => 3,
        BuiltinFnId::Cdr => 4,
        BuiltinFnId::Channel => 5,
        BuiltinFnId::Compose => 6,
        BuiltinFnId::Cons => 7,
        BuiltinFnId::Context => 8,
        BuiltinFnId::Curry => 9,
        BuiltinFnId::Deref => 10,
        BuiltinFnId::Eval => 11,
        BuiltinFnId::Float => 12,
        BuiltinFnId::Gensym => 13,
        BuiltinFnId::Grad => 14,
        BuiltinFnId::Int => 15,
        BuiltinFnId::Into => 16,
        BuiltinFnId::IsInstance => 17,
        BuiltinFnId::Jvp => 18,
        BuiltinFnId::KvAllocator => 19,
        BuiltinFnId::Len => 20,
        BuiltinFnId::Macroexpand => 21,
        BuiltinFnId::MemoryPool => 22,
        BuiltinFnId::MergeWith => 23,
        BuiltinFnId::MethodsOf => 24,
        BuiltinFnId::Partial => 25,
        BuiltinFnId::Print => 26,
        BuiltinFnId::Quote => 27,
        BuiltinFnId::Range => 28,
        BuiltinFnId::Read => 29,
        BuiltinFnId::Sleep => 30,
        BuiltinFnId::Str => 31,
        BuiltinFnId::Swap => 32,
        BuiltinFnId::Tail => 33,
        BuiltinFnId::TcpConnect => 34,
        BuiltinFnId::TcpListen => 35,
        BuiltinFnId::Tensor => 36,
        BuiltinFnId::TraceDag => 37,
        BuiltinFnId::TypeOf => 38,
        BuiltinFnId::Uncurry => 39,
        BuiltinFnId::ValueAndGrad => 40,
        BuiltinFnId::TlsConnect => 41,
        BuiltinFnId::TlsListen => 42,
        BuiltinFnId::Assert => 43,
        BuiltinFnId::AssertEq => 44,
        BuiltinFnId::ProcessGroup => 45,
        BuiltinFnId::TcpProcessGroup => 46,
        BuiltinFnId::Profiler => 47,
        BuiltinFnId::Ok => 48,
        BuiltinFnId::Err => 49,
        BuiltinFnId::TryCall => 50,
        BuiltinFnId::FbipStats => 51,
        BuiltinFnId::FbipResetStats => 52,
        BuiltinFnId::TraceValueAndGradDag => 53,
        BuiltinFnId::Bytes => 54,
        BuiltinFnId::BytesConcat => 55,
        BuiltinFnId::BytesFromHex => 56,
        BuiltinFnId::TryBytesFromHex => 57,
    }
}

pub(super) fn write_builtin_kind(w: &mut ByteWriter, kind: BuiltinKind) -> MoraResult<()> {
    match kind {
        BuiltinKind::Print => w.write_u8(0),
        BuiltinKind::Range => w.write_u8(1),
        BuiltinKind::Len => w.write_u8(2),
        BuiltinKind::Json => w.write_u8(3),
        BuiltinKind::File => w.write_u8(4),
        BuiltinKind::Exec => w.write_u8(5),
        BuiltinKind::Eval => w.write_u8(6),
        BuiltinKind::Math => w.write_u8(7),
        BuiltinKind::Stats => w.write_u8(8),
        BuiltinKind::Linalg => w.write_u8(9),
        BuiltinKind::Random => w.write_u8(10),
        BuiltinKind::Tail => w.write_u8(11),
        BuiltinKind::FreeFn(name) => {
            let id = BuiltinFnId::from_name(name).ok_or_else(|| {
                MoraError::Serialization(format!("unknown FreeFn builtin '{name}'"))
            })?;
            w.write_u8(12);
            w.write_u8(encode_builtin_fn_id(id));
        }
    }
    Ok(())
}

pub(super) fn write_scalar(w: &mut ByteWriter, s: ScalarValue) {
    match s {
        ScalarValue::F32(v) => {
            w.write_u8(0);
            w.write_f32(v);
        }
        ScalarValue::F16(b) => {
            w.write_u8(1);
            w.write_u16(b);
        }
        ScalarValue::BF16(b) => {
            w.write_u8(2);
            w.write_u16(b);
        }
        ScalarValue::FP8E4M3(b) => {
            w.write_u8(3);
            w.write_u8(b);
        }
        ScalarValue::FP8E5M2(b) => {
            w.write_u8(4);
            w.write_u8(b);
        }
        ScalarValue::I32(v) => {
            w.write_u8(5);
            w.write_u32(v as u32);
        }
        ScalarValue::I16(v) => {
            w.write_u8(6);
            w.write_u16(v as u16);
        }
        ScalarValue::I8(v) => {
            w.write_u8(7);
            w.write_u8(v as u8);
        }
        ScalarValue::I4(v) => {
            w.write_u8(8);
            w.write_u8(v as u8);
        }
        ScalarValue::U64(v) => {
            w.write_u8(9);
            w.write_u64(v);
        }
        ScalarValue::U32(v) => {
            w.write_u8(10);
            w.write_u32(v);
        }
        ScalarValue::U16(v) => {
            w.write_u8(11);
            w.write_u16(v);
        }
        ScalarValue::U8(v) => {
            w.write_u8(12);
            w.write_u8(v);
        }
    }
}

pub(super) fn write_binary_op(w: &mut ByteWriter, op: BinaryOp) {
    let tag = match op {
        BinaryOp::Add => 0,
        BinaryOp::Sub => 1,
        BinaryOp::Mul => 2,
        BinaryOp::Div => 3,
        BinaryOp::Mod => 4,
        BinaryOp::Pow => 5,
        BinaryOp::MatMul => 6,
        BinaryOp::Equal => 7,
        BinaryOp::NotEqual => 8,
        BinaryOp::Greater => 9,
        BinaryOp::Less => 10,
        BinaryOp::GreaterEqual => 11,
        BinaryOp::LessEqual => 12,
        BinaryOp::BitAnd => 13,
        BinaryOp::BitOr => 14,
        BinaryOp::BitXor => 15,
        BinaryOp::Shl => 16,
        BinaryOp::Shr => 17,
    };
    w.write_u8(tag);
}

pub(super) fn write_const(w: &mut ByteWriter, c: &ControlConst) -> MoraResult<()> {
    match c {
        ControlConst::Nil => w.write_u8(0),
        ControlConst::Bool(b) => {
            w.write_u8(1);
            w.write_bool(*b);
        }
        ControlConst::Int(i) => {
            w.write_u8(2);
            w.write_i64(*i);
        }
        ControlConst::Float(f) => {
            w.write_u8(3);
            w.write_f64(*f);
        }
        ControlConst::Scalar(s) => {
            w.write_u8(4);
            write_scalar(w, *s);
        }
        ControlConst::String(s) => {
            w.write_u8(5);
            w.write_str(s)?;
        }
        ControlConst::Char(ch) => {
            w.write_u8(6);
            w.write_u32(u32::from(*ch));
        }
        ControlConst::BuiltinFn(id) => {
            w.write_u8(7);
            w.write_u8(encode_builtin_fn_id(*id));
        }
        ControlConst::BuiltinModule(kind) => {
            w.write_u8(8);
            write_builtin_kind(w, *kind)?;
        }
        ControlConst::MissingArg => w.write_u8(9),
        ControlConst::Bytes(b) => {
            w.write_u8(10);
            w.write_len(b.len())?;
            w.buf.extend_from_slice(b);
        }
    }
    Ok(())
}

pub(super) fn write_callee(w: &mut ByteWriter, target: &CalleeTarget) {
    match *target {
        CalleeTarget::Builtin(id) => {
            w.write_u8(0);
            w.write_u8(encode_builtin_fn_id(id));
        }
        CalleeTarget::Fn(id) => {
            w.write_u8(1);
            w.write_fn(id);
        }
        CalleeTarget::Value(reg) => {
            w.write_u8(2);
            w.write_reg(reg);
        }
        CalleeTarget::DynGlobal(sym) => {
            w.write_u8(3);
            w.write_sym(sym);
        }
    }
}

pub(super) fn write_pattern(
    w: &mut ByteWriter,
    pat: &CompiledPattern,
    depth: usize,
) -> MoraResult<()> {
    if depth > MAX_PATTERN_DEPTH {
        return Err(corrupt("CompiledPattern exceeded maximum nesting depth"));
    }
    match pat {
        CompiledPattern::Wildcard => w.write_u8(0),
        CompiledPattern::Bind(tgt) => {
            w.write_u8(1);
            match *tgt {
                PatternTarget::Local(s) => {
                    w.write_u8(0);
                    w.write_local(s);
                }
                PatternTarget::Global(s) => {
                    w.write_u8(1);
                    w.write_global(s);
                }
                PatternTarget::Dyn(s) => {
                    w.write_u8(2);
                    w.write_sym(s);
                }
                PatternTarget::Discard => w.write_u8(3),
            }
        }
        CompiledPattern::Nil => w.write_u8(2),
        CompiledPattern::Bool(b) => {
            w.write_u8(3);
            w.write_bool(*b);
        }
        CompiledPattern::Int(i) => {
            w.write_u8(4);
            w.write_i64(*i);
        }
        CompiledPattern::Float(f) => {
            w.write_u8(5);
            w.write_f64(*f);
        }
        CompiledPattern::Scalar(s) => {
            w.write_u8(6);
            write_scalar(w, *s);
        }
        CompiledPattern::Char(ch) => {
            w.write_u8(7);
            w.write_u32(u32::from(*ch));
        }
        CompiledPattern::String(s) => {
            w.write_u8(8);
            w.write_str(s)?;
        }
        CompiledPattern::Tuple(elems) => {
            w.write_u8(9);
            w.write_len(elems.len())?;
            for e in elems {
                write_pattern(w, e, depth + 1)?;
            }
        }
        CompiledPattern::ListVec { elements, rest } => {
            w.write_u8(10);
            w.write_len(elements.len())?;
            for e in elements {
                write_pattern(w, e, depth + 1)?;
            }
            match rest {
                None => w.write_u8(0),
                Some(rpat) => {
                    w.write_u8(1);
                    write_pattern(w, rpat, depth + 1)?;
                }
            }
        }
        CompiledPattern::ListCons { head, tail } => {
            w.write_u8(11);
            write_pattern(w, head, depth + 1)?;
            write_pattern(w, tail, depth + 1)?;
        }
        CompiledPattern::Dict { required, rest } => {
            w.write_u8(12);
            w.write_len(required.len())?;
            for (k, vpat) in required {
                w.write_str(k)?;
                write_pattern(w, vpat, depth + 1)?;
            }
            w.write_bool(*rest);
        }
        CompiledPattern::TypeAscription { ty_name, inner } => {
            w.write_u8(13);
            w.write_str(ty_name)?;
            write_pattern(w, inner, depth + 1)?;
        }
        CompiledPattern::Variant {
            enum_name,
            variant,
            fields,
        } => {
            w.write_u8(14);
            w.write_opt_str(enum_name.as_deref())?;
            w.write_str(variant)?;
            w.write_len(fields.len())?;
            for f in fields {
                write_pattern(w, f, depth + 1)?;
            }
        }
        CompiledPattern::Struct { name, fields, rest } => {
            w.write_u8(15);
            w.write_str(name)?;
            w.write_len(fields.len())?;
            for (fname, fpat) in fields {
                w.write_str(fname)?;
                write_pattern(w, fpat, depth + 1)?;
            }
            w.write_bool(*rest);
        }
        CompiledPattern::Bytes(b) => {
            w.write_u8(16);
            w.write_len(b.len())?;
            w.buf.extend_from_slice(b);
        }
    }
    Ok(())
}

pub(super) fn write_opt_global(w: &mut ByteWriter, dst: Option<GlobalSlot>) {
    match dst {
        None => w.write_u8(0),
        Some(g) => {
            w.write_u8(1);
            w.write_global(g);
        }
    }
}

pub(super) fn write_opt_fn(w: &mut ByteWriter, id: Option<FnId>) {
    match id {
        None => w.write_u8(0),
        Some(f) => {
            w.write_u8(1);
            w.write_fn(f);
        }
    }
}

pub(super) fn write_opt_reg(w: &mut ByteWriter, reg: Option<VReg>) {
    match reg {
        None => w.write_u8(0),
        Some(v) => {
            w.write_u8(1);
            w.write_reg(v);
        }
    }
}

pub(super) fn write_inst(w: &mut ByteWriter, inst: &ControlInst) -> MoraResult<()> {
    match inst {
        ControlInst::Const(d, c) => {
            w.write_u8(0);
            w.write_reg(*d);
            write_const(w, c)?;
        }
        ControlInst::Copy(d, s) => {
            w.write_u8(1);
            w.write_reg(*d);
            w.write_reg(*s);
        }
        ControlInst::Unary(d, op, s) => {
            w.write_u8(2);
            w.write_reg(*d);
            w.write_u8(match op {
                UnaryOp::Truthy => 0,
                UnaryOp::Not => 1,
                UnaryOp::Neg => 2,
            });
            w.write_reg(*s);
        }
        ControlInst::Binary(d, l, op, r) => {
            w.write_u8(3);
            w.write_reg(*d);
            w.write_reg(*l);
            write_binary_op(w, *op);
            w.write_reg(*r);
        }
        ControlInst::ListLit(d, items) => {
            w.write_u8(4);
            w.write_reg(*d);
            w.write_regs(items)?;
        }
        ControlInst::DictLit(d, pairs) => {
            w.write_u8(5);
            w.write_reg(*d);
            w.write_named_regs(pairs)?;
        }
        ControlInst::Quasiquote(d, segs) => {
            w.write_u8(6);
            w.write_reg(*d);
            w.write_len(segs.len())?;
            for seg in segs {
                match seg {
                    ControlQqSegment::Quote(s) => {
                        w.write_u8(0);
                        w.write_str(s)?;
                    }
                    ControlQqSegment::Unquote(r) => {
                        w.write_u8(1);
                        w.write_reg(*r);
                    }
                    ControlQqSegment::UnquoteSplice(r) => {
                        w.write_u8(2);
                        w.write_reg(*r);
                    }
                }
            }
        }
        ControlInst::MakeClosure {
            dst,
            fn_id,
            captures,
        } => {
            w.write_u8(7);
            w.write_reg(*dst);
            w.write_fn(*fn_id);
            w.write_captures(captures)?;
        }
        ControlInst::MakeDynTrait {
            dst,
            src,
            trait_name,
            generics,
        } => {
            w.write_u8(8);
            w.write_reg(*dst);
            w.write_reg(*src);
            w.write_sym(*trait_name);
            w.write_len(generics.len())?;
            for g in generics {
                w.write_str(g)?;
            }
        }
        ControlInst::LoadLocal(d, s) => {
            w.write_u8(9);
            w.write_reg(*d);
            w.write_local(*s);
        }
        ControlInst::StoreLocal(s, v) => {
            w.write_u8(10);
            w.write_local(*s);
            w.write_reg(*v);
        }
        ControlInst::IsMissingArg(d, s) => {
            w.write_u8(11);
            w.write_reg(*d);
            w.write_local(*s);
        }
        ControlInst::LoadUpvalue(d, s) => {
            w.write_u8(12);
            w.write_reg(*d);
            w.write_upvalue(*s);
        }
        ControlInst::StoreUpvalue(s, v) => {
            w.write_u8(13);
            w.write_upvalue(*s);
            w.write_reg(*v);
        }
        ControlInst::LoadGlobal(d, s) => {
            w.write_u8(14);
            w.write_reg(*d);
            w.write_global(*s);
        }
        ControlInst::StoreGlobal(s, v) => {
            w.write_u8(15);
            w.write_global(*s);
            w.write_reg(*v);
        }
        ControlInst::LoadDyn(d, sym) => {
            w.write_u8(16);
            w.write_reg(*d);
            w.write_sym(*sym);
        }
        ControlInst::DefineDyn(sym, v, exported) => {
            w.write_u8(17);
            w.write_sym(*sym);
            w.write_reg(*v);
            w.write_bool(*exported);
        }
        ControlInst::AssignDyn(sym, v) => {
            w.write_u8(18);
            w.write_sym(*sym);
            w.write_reg(*v);
        }
        ControlInst::ExportGlobal(s) => {
            w.write_u8(19);
            w.write_global(*s);
        }
        ControlInst::ExportDyn(sym) => {
            w.write_u8(20);
            w.write_sym(*sym);
        }
        ControlInst::Index(d, o, i) => {
            w.write_u8(21);
            w.write_reg(*d);
            w.write_reg(*o);
            w.write_reg(*i);
        }
        ControlInst::IndexAssign(d, o, i, v) => {
            w.write_u8(22);
            w.write_reg(*d);
            w.write_reg(*o);
            w.write_reg(*i);
            w.write_reg(*v);
        }
        ControlInst::TensorSlice { dst, target, axes } => {
            w.write_u8(23);
            w.write_reg(*dst);
            w.write_reg(*target);
            w.write_len(axes.len())?;
            for ax in axes {
                match ax {
                    ControlSliceAxis::Index(r) => {
                        w.write_u8(0);
                        w.write_reg(*r);
                    }
                    ControlSliceAxis::Range { start, stop, step } => {
                        w.write_u8(1);
                        write_opt_reg(w, *start);
                        write_opt_reg(w, *stop);
                        write_opt_reg(w, *step);
                    }
                    ControlSliceAxis::Ellipsis => w.write_u8(2),
                    ControlSliceAxis::NewAxis => w.write_u8(3),
                }
            }
        }
        ControlInst::Call {
            dst,
            target,
            args,
            named_args,
        } => {
            w.write_u8(24);
            w.write_reg(*dst);
            write_callee(w, target);
            w.write_regs(args)?;
            w.write_named_regs(named_args)?;
        }
        ControlInst::ModuleCall {
            dst,
            module,
            method,
            args,
            named_args,
        } => {
            w.write_u8(25);
            w.write_reg(*dst);
            write_builtin_kind(w, *module)?;
            w.write_sym(*method);
            w.write_regs(args)?;
            w.write_named_regs(named_args)?;
        }
        ControlInst::MethodCall {
            dst,
            receiver,
            method,
            args,
            named_args,
        } => {
            w.write_u8(26);
            w.write_reg(*dst);
            w.write_reg(*receiver);
            w.write_sym(*method);
            w.write_regs(args)?;
            w.write_named_regs(named_args)?;
        }
        ControlInst::Pipe { dst, lhs, rhs } => {
            w.write_u8(27);
            w.write_reg(*dst);
            w.write_reg(*lhs);
            w.write_reg(*rhs);
        }
        ControlInst::MatchPattern {
            dst_ok,
            val,
            pattern,
        } => {
            w.write_u8(28);
            w.write_reg(*dst_ok);
            w.write_reg(*val);
            write_pattern(w, pattern, 0)?;
        }
        ControlInst::Handle {
            dst,
            effect,
            body_fn,
            body_captures,
            handler_fn,
            handler_captures,
            auto_resume,
        } => {
            w.write_u8(29);
            w.write_reg(*dst);
            w.write_sym(*effect);
            w.write_fn(*body_fn);
            w.write_captures(body_captures)?;
            w.write_fn(*handler_fn);
            w.write_captures(handler_captures)?;
            w.write_bool(*auto_resume);
        }
        ControlInst::Transaction {
            dst,
            body_fn,
            body_captures,
            comp_fn,
            comp_captures,
        } => {
            w.write_u8(30);
            w.write_reg(*dst);
            w.write_fn(*body_fn);
            w.write_captures(body_captures)?;
            w.write_fn(*comp_fn);
            w.write_captures(comp_captures)?;
        }
        ControlInst::Parallel { dst, segments } => {
            w.write_u8(31);
            w.write_reg(*dst);
            w.write_len(segments.len())?;
            for seg in segments {
                match seg {
                    ParallelSegment::WorkerBatch(workers) => {
                        w.write_u8(0);
                        w.write_len(workers.len())?;
                        for (sym, fid, caps) in workers {
                            w.write_sym(*sym);
                            w.write_fn(*fid);
                            w.write_captures(caps)?;
                        }
                    }
                    ParallelSegment::Sequential(fid, caps) => {
                        w.write_u8(1);
                        w.write_fn(*fid);
                        w.write_captures(caps)?;
                    }
                }
            }
        }
        ControlInst::Spawn { dst, target } => {
            w.write_u8(32);
            w.write_reg(*dst);
            match target {
                ControlSpawnTarget::Call {
                    target,
                    args,
                    named_args,
                } => {
                    w.write_u8(0);
                    write_callee(w, target);
                    w.write_regs(args)?;
                    w.write_named_regs(named_args)?;
                }
                ControlSpawnTarget::MethodCall {
                    receiver,
                    method,
                    args,
                    named_args,
                } => {
                    w.write_u8(1);
                    w.write_reg(*receiver);
                    w.write_sym(*method);
                    w.write_regs(args)?;
                    w.write_named_regs(named_args)?;
                }
                ControlSpawnTarget::Callable(r) => {
                    w.write_u8(2);
                    w.write_reg(*r);
                }
            }
        }
        ControlInst::Select { dst, arms } => {
            w.write_u8(33);
            w.write_reg(*dst);
            w.write_len(arms.len())?;
            for arm in arms {
                match arm {
                    ControlSelectArm::Recv {
                        channel,
                        has_binding,
                        body_fn,
                        captures,
                    } => {
                        w.write_u8(0);
                        w.write_reg(*channel);
                        w.write_bool(*has_binding);
                        w.write_fn(*body_fn);
                        w.write_captures(captures)?;
                    }
                    ControlSelectArm::Send {
                        channel,
                        value,
                        body_fn,
                        captures,
                    } => {
                        w.write_u8(1);
                        w.write_reg(*channel);
                        w.write_reg(*value);
                        w.write_fn(*body_fn);
                        w.write_captures(captures)?;
                    }
                    ControlSelectArm::Timeout {
                        ms,
                        body_fn,
                        captures,
                    } => {
                        w.write_u8(2);
                        w.write_reg(*ms);
                        w.write_fn(*body_fn);
                        w.write_captures(captures)?;
                    }
                    ControlSelectArm::Default { body_fn, captures } => {
                        w.write_u8(3);
                        w.write_fn(*body_fn);
                        w.write_captures(captures)?;
                    }
                }
            }
        }
        ControlInst::NoGrad {
            dst,
            body_fn,
            body_captures,
        } => {
            w.write_u8(34);
            w.write_reg(*dst);
            w.write_fn(*body_fn);
            w.write_captures(body_captures)?;
        }
        ControlInst::Import { path } => {
            w.write_u8(35);
            w.write_str(path)?;
        }
        ControlInst::EvalAssert {
            name,
            given,
            expects,
            tolerance,
            replay_path,
        } => {
            w.write_u8(36);
            w.write_sym(*name);
            w.write_reg(*given);
            w.write_regs(expects)?;
            match tolerance {
                None => w.write_u8(0),
                Some(t) => {
                    w.write_u8(1);
                    w.write_f64(*t);
                }
            }
            w.write_opt_str(replay_path.as_deref())?;
        }
        ControlInst::Assert(d, cond) => {
            w.write_u8(37);
            w.write_reg(*d);
            w.write_reg(*cond);
        }
        ControlInst::Commit => w.write_u8(38),
        ControlInst::Rollback => w.write_u8(39),
        ControlInst::RegisterTypeAlias { name, target, dst } => {
            w.write_u8(40);
            w.write_sym(*name);
            w.write_str(target)?;
            write_opt_global(w, *dst);
        }
        ControlInst::RegisterEnum {
            name,
            type_params,
            const_params,
            const_shape_bindings,
            variants,
            dst,
        } => {
            w.write_u8(41);
            w.write_sym(*name);
            w.write_len(type_params.len())?;
            for &tp in type_params {
                w.write_sym(tp);
            }
            w.write_len(const_params.len())?;
            for &cp in const_params {
                w.write_sym(cp);
            }
            w.write_len(const_shape_bindings.len())?;
            for &(vsym, csym, pidx, aidx) in const_shape_bindings {
                w.write_sym(vsym);
                w.write_sym(csym);
                w.write_var_u32(pidx as u32);
                w.write_var_u32(aidx as u32);
            }
            w.write_len(variants.len())?;
            for (vname, payloads) in variants {
                w.write_sym(*vname);
                w.write_len(payloads.len())?;
                for p in payloads {
                    w.write_str(p)?;
                }
            }
            write_opt_global(w, *dst);
        }
        ControlInst::RegisterStruct {
            name,
            type_params,
            const_params,
            const_shape_bindings,
            fields,
            dst,
        } => {
            w.write_u8(42);
            w.write_sym(*name);
            w.write_len(type_params.len())?;
            for &tp in type_params {
                w.write_sym(tp);
            }
            w.write_len(const_params.len())?;
            for &cp in const_params {
                w.write_sym(cp);
            }
            w.write_len(const_shape_bindings.len())?;
            for &(csym, fidx, aidx) in const_shape_bindings {
                w.write_sym(csym);
                w.write_var_u32(fidx as u32);
                w.write_var_u32(aidx as u32);
            }
            w.write_len(fields.len())?;
            for f in fields {
                w.write_sym(f.name);
                w.write_str(&f.type_name)?;
                write_opt_fn(w, f.default_fn);
                w.write_len(f.tags.len())?;
                for (tk, tv) in &f.tags {
                    w.write_str(tk)?;
                    w.write_str(tv)?;
                }
            }
            write_opt_global(w, *dst);
        }
        ControlInst::RegisterTrait {
            name,
            type_params,
            parents,
            methods,
            dst,
        } => {
            w.write_u8(43);
            w.write_sym(*name);
            w.write_len(type_params.len())?;
            for &tp in type_params {
                w.write_sym(tp);
            }
            w.write_len(parents.len())?;
            for &p in parents {
                w.write_sym(p);
            }
            w.write_len(methods.len())?;
            for m in methods {
                w.write_sym(m.name);
                w.write_len(m.params.len())?;
                for (psym, pty) in &m.params {
                    w.write_sym(*psym);
                    w.write_opt_str(pty.as_deref())?;
                }
                w.write_opt_str(m.return_type.as_deref())?;
                w.write_bool(m.has_self);
                write_opt_fn(w, m.default_fn);
            }
            write_opt_global(w, *dst);
        }
        ControlInst::RegisterImpl {
            trait_name,
            trait_generics,
            target_type,
            target_generics,
            methods,
        } => {
            w.write_u8(44);
            match trait_name {
                None => w.write_u8(0),
                Some(sym) => {
                    w.write_u8(1);
                    w.write_sym(*sym);
                }
            }
            w.write_len(trait_generics.len())?;
            for g in trait_generics {
                w.write_str(g)?;
            }
            w.write_sym(*target_type);
            w.write_len(target_generics.len())?;
            for g in target_generics {
                w.write_str(g)?;
            }
            w.write_len(methods.len())?;
            for m in methods {
                w.write_sym(m.name);
                w.write_fn(m.fn_id);
                w.write_bool(m.has_self);
            }
        }
        ControlInst::RegisterMacro {
            name,
            params,
            body_fn,
            dst,
        } => {
            w.write_u8(45);
            w.write_sym(*name);
            w.write_len(params.len())?;
            for &p in params {
                w.write_sym(p);
            }
            w.write_fn(*body_fn);
            write_opt_global(w, *dst);
        }
        ControlInst::RegisterTask {
            name,
            params,
            fn_id,
            dst,
        } => {
            w.write_u8(46);
            w.write_sym(*name);
            w.write_len(params.len())?;
            for &p in params {
                w.write_sym(p);
            }
            w.write_fn(*fn_id);
            write_opt_global(w, *dst);
        }
        ControlInst::KeepAlive(r) => {
            w.write_u8(47);
            w.write_reg(*r);
        }
        ControlInst::CallGeneric {
            dst,
            target,
            const_args,
            args,
            named_args,
        } => {
            w.write_u8(48);
            w.write_reg(*dst);
            write_callee(w, target);
            w.write_len(const_args.len())?;
            for &(sym, val) in const_args {
                w.write_sym(sym);
                w.write_i64(val);
            }
            w.write_regs(args)?;
            w.write_len(named_args.len())?;
            for &(sym, reg) in named_args {
                w.write_sym(sym);
                w.write_reg(reg);
            }
        }
        ControlInst::GetConstGeneric { dst, src, name } => {
            w.write_u8(49);
            w.write_reg(*dst);
            w.write_reg(*src);
            w.write_sym(*name);
        }
        ControlInst::RegisterKernel { name, program, dst } => {
            w.write_u8(50);
            w.write_sym(*name);
            let encoded = program.encode_bytes();
            w.write_len(encoded.len())?;
            w.buf.extend_from_slice(&encoded);
            write_opt_global(w, *dst);
        }
        ControlInst::FreshLocalCell(slot) => {
            w.write_u8(51);
            w.write_local(*slot);
        }
        ControlInst::TryProbe(dst, src) => {
            w.write_u8(52);
            w.write_reg(*dst);
            w.write_reg(*src);
        }
        ControlInst::TryUnwrap(dst, src) => {
            w.write_u8(53);
            w.write_reg(*dst);
            w.write_reg(*src);
        }
        ControlInst::PushDefer { fn_id, captures } => {
            w.write_u8(54);
            w.write_fn(*fn_id);
            w.write_captures(captures)?;
        }
        ControlInst::MoveLocal(dst, slot) => {
            w.write_u8(55);
            w.write_reg(*dst);
            w.write_local(*slot);
        }
        ControlInst::MoveGlobal(dst, slot) => {
            w.write_u8(56);
            w.write_reg(*dst);
            w.write_global(*slot);
        }
        ControlInst::DropLocal(slot) => {
            w.write_u8(57);
            w.write_local(*slot);
        }
        ControlInst::DropReg(reg) => {
            w.write_u8(58);
            w.write_reg(*reg);
        }
        ControlInst::ProjectField {
            dst,
            receiver,
            field,
            slot,
        } => {
            w.write_u8(59);
            w.write_reg(*dst);
            w.write_reg(*receiver);
            w.write_sym(*field);
            match slot {
                Some(idx) => {
                    w.write_u8(1);
                    w.write_var_u32(*idx);
                }
                None => w.write_u8(0),
            }
        }
        ControlInst::BorrowLocal(dst, slot) => {
            w.write_u8(60);
            w.write_reg(*dst);
            w.write_local(*slot);
        }
    }
    Ok(())
}

pub(super) fn write_terminator(w: &mut ByteWriter, term: &ControlTerminator) -> MoraResult<()> {
    match term {
        ControlTerminator::Jump { target, args } => {
            w.write_u8(0);
            w.write_block(*target);
            w.write_regs(args)?;
        }
        ControlTerminator::Branch {
            cond,
            then_bb,
            then_args,
            else_bb,
            else_args,
        } => {
            w.write_u8(1);
            w.write_reg(*cond);
            w.write_block(*then_bb);
            w.write_regs(then_args)?;
            w.write_block(*else_bb);
            w.write_regs(else_args)?;
        }
        ControlTerminator::Return(reg) => {
            w.write_u8(2);
            write_opt_reg(w, *reg);
        }
        ControlTerminator::Perform {
            effect,
            args,
            resume_bb,
        } => {
            w.write_u8(3);
            w.write_sym(*effect);
            w.write_regs(args)?;
            w.write_block(*resume_bb);
        }
        ControlTerminator::TailCall { target, args } => {
            w.write_u8(4);
            write_callee(w, target);
            w.write_regs(args)?;
        }
        ControlTerminator::Halt(reg) => {
            w.write_u8(5);
            write_opt_reg(w, *reg);
        }
        ControlTerminator::Unreachable => w.write_u8(6),
    }
    Ok(())
}

pub(super) fn write_function_kind(w: &mut ByteWriter, kind: FunctionKind) {
    let tag = match kind {
        FunctionKind::Main => 0,
        FunctionKind::Task => 1,
        FunctionKind::Closure => 2,
        FunctionKind::Macro => 3,
        FunctionKind::HandleBody => 4,
        FunctionKind::HandleHandler => 5,
        FunctionKind::TransactionBody => 6,
        FunctionKind::TransactionComp => 7,
        FunctionKind::Worker => 8,
        FunctionKind::ParallelSeq => 9,
        FunctionKind::SelectArm => 10,
        FunctionKind::NoGradBody => 11,
        FunctionKind::TraitDefault => 12,
        FunctionKind::ImplMethod => 13,
        FunctionKind::DefaultArg => 14,
    };
    w.write_u8(tag);
}

pub(super) fn write_program(w: &mut ByteWriter, prog: &ControlProgram) -> MoraResult<()> {
    // 1. Symbol table
    let syms = prog.symbols.as_slice();
    w.write_len(syms.len())?;
    for s in syms {
        w.write_str(s)?;
    }

    // 2. Entry function ID
    w.write_fn(prog.entry);

    // 2b. P6-1: global ownership policy — whether `<main>`-private globals must keep their
    // value after `<main>` returns (embedding environment capture).
    w.write_bool(prog.preserve_globals_at_exit);

    // 3. Global metadata
    w.write_len(prog.globals.len())?;
    for g in &prog.globals {
        w.write_sym(g.sym);
        w.write_str(&g.name)?;
        w.write_bool(g.exported);
        match g.kind {
            GlobalKind::Var => w.write_u8(0),
            GlobalKind::Task(fid) => {
                w.write_u8(1);
                w.write_fn(fid);
            }
            GlobalKind::Macro(fid) => {
                w.write_u8(2);
                w.write_fn(fid);
            }
            GlobalKind::Enum => w.write_u8(3),
            GlobalKind::Struct => w.write_u8(4),
            GlobalKind::Trait => w.write_u8(5),
            GlobalKind::TypeAlias => w.write_u8(6),
            GlobalKind::Kernel => w.write_u8(7),
        }
    }

    // 4. Functions
    w.write_len(prog.functions.len())?;
    for f in &prog.functions {
        w.write_fn(f.id);
        match f.name {
            None => w.write_u8(0),
            Some(sym) => {
                w.write_u8(1);
                w.write_sym(sym);
            }
        }
        write_function_kind(w, f.kind);
        w.write_len(f.params.len())?;
        for &p in &f.params {
            w.write_sym(p);
        }
        w.write_len(f.param_has_default.len())?;
        for &hd in &f.param_has_default {
            w.write_bool(hd);
        }
        w.write_len(f.param_borrows.len())?;
        for &pb in &f.param_borrows {
            w.write_bool(pb);
        }
        w.write_len(f.upvalues.len())?;
        for uv in &f.upvalues {
            w.write_sym(uv.sym);
            match uv.source {
                CaptureSource::ParentLocal(s) => {
                    w.write_u8(0);
                    w.write_local(s);
                }
                CaptureSource::ParentUpvalue(s) => {
                    w.write_u8(1);
                    w.write_upvalue(s);
                }
            }
            w.write_bool(uv.shared);
        }
        w.write_len(f.shared_locals.len())?;
        for &sh in &f.shared_locals {
            w.write_bool(sh);
        }
        w.write_len(f.local_names.len())?;
        for &ln in &f.local_names {
            w.write_sym(ln);
        }
        w.write_u16(f.n_locals);
        w.write_var_u32(f.n_regs);
        w.write_block(f.entry);
        match f.handler_k_slot {
            None => w.write_u8(0),
            Some(s) => {
                w.write_u8(1);
                w.write_local(s);
            }
        }
        w.write_len(f.handler_arg_slots.len())?;
        for slot in &f.handler_arg_slots {
            match slot {
                None => w.write_u8(0),
                Some(s) => {
                    w.write_u8(1);
                    w.write_local(*s);
                }
            }
        }
        w.write_len(f.blocks.len())?;
        for bb in &f.blocks {
            w.write_block(bb.id);
            w.write_regs(&bb.params)?;
            w.write_len(bb.insts.len())?;
            for inst in &bb.insts {
                write_inst(w, inst)?;
            }
            w.write_len(bb.inst_kill_masks.len())?;
            for m in &bb.inst_kill_masks {
                let ws = m.words();
                w.write_len(ws.len())?;
                for &word in ws {
                    w.write_var_u64(word);
                }
            }
            let tws = bb.term_kill_mask.words();
            w.write_len(tws.len())?;
            for &word in tws {
                w.write_var_u64(word);
            }
            write_terminator(w, &bb.terminator)?;
        }
    }
    Ok(())
}
