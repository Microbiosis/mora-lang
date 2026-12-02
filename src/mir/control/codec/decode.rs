//! MORABC02 解码侧：ByteReader 与全部 read_* 反序列化函数。

use super::*;
use crate::mir::control::ir::*;

pub(super) struct ByteReader<'a> {
    pub(super) data: &'a [u8],
    pub(super) pos: usize,
}

impl<'a> ByteReader<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub(super) fn read_bytes(&mut self, n: usize) -> MoraResult<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| corrupt("offset overflow"))?;
        if end > self.data.len() {
            return Err(corrupt(format!(
                "unexpected EOF at byte {} (needed {} more bytes)",
                self.pos, n
            )));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    #[inline]
    pub(super) fn read_u8(&mut self) -> MoraResult<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    #[inline]
    pub(super) fn read_bool(&mut self) -> MoraResult<bool> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(corrupt(format!("invalid bool byte {other}"))),
        }
    }

    #[inline]
    pub(super) fn read_u16(&mut self) -> MoraResult<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    #[inline]
    pub(super) fn read_u32(&mut self) -> MoraResult<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    #[inline]
    pub(super) fn read_u64(&mut self) -> MoraResult<u64> {
        let b = self.read_bytes(8)?;
        Ok(u64::from_le_bytes(b.try_into().expect("8 bytes")))
    }

    #[inline]
    pub(super) fn read_i64(&mut self) -> MoraResult<i64> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_le_bytes(b.try_into().expect("8 bytes")))
    }

    #[inline]
    pub(super) fn read_f32(&mut self) -> MoraResult<f32> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    #[inline]
    pub(super) fn read_f64(&mut self) -> MoraResult<f64> {
        Ok(f64::from_bits(self.read_u64()?))
    }

    pub(super) fn read_var_u32(&mut self) -> MoraResult<u32> {
        let mut out: u32 = 0;
        let mut shift = 0u32;
        for _ in 0..5 {
            let b = self.read_u8()?;
            out |= u32::from(b & 0x7f)
                .checked_shl(shift)
                .ok_or_else(|| corrupt("varint overflow"))?;
            if (b & 0x80) == 0 {
                return Ok(out);
            }
            shift += 7;
        }
        Err(corrupt("varint exceeded 5 bytes"))
    }

    pub(super) fn read_var_u64(&mut self) -> MoraResult<u64> {
        let mut out: u64 = 0;
        let mut shift = 0u32;
        for i in 0..10 {
            let b = self.read_u8()?;
            if i == 9 && b > 1 {
                return Err(corrupt("u64 varint overflow"));
            }
            out |= u64::from(b & 0x7f)
                .checked_shl(shift)
                .ok_or_else(|| corrupt("u64 varint shift overflow"))?;
            if (b & 0x80) == 0 {
                return Ok(out);
            }
            shift += 7;
        }
        Err(corrupt("u64 varint exceeded 10 bytes"))
    }

    pub(super) fn read_len(&mut self, max: usize) -> MoraResult<usize> {
        let len = self.read_var_u32()? as usize;
        if len > max {
            return Err(corrupt(format!("length {len} exceeds bound {max}")));
        }
        Ok(len)
    }

    pub(super) fn read_str(&mut self) -> MoraResult<String> {
        let len = self.read_len(MAX_STR_LEN)?;
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_string)
            .map_err(|e| corrupt(format!("invalid UTF-8: {e}")))
    }

    pub(super) fn read_opt_str(&mut self) -> MoraResult<Option<String>> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_str()?)),
            other => Err(corrupt(format!("invalid option tag {other}"))),
        }
    }

    pub(super) fn read_sym(&mut self) -> MoraResult<SymId> {
        Ok(SymId(self.read_var_u32()?))
    }

    pub(super) fn read_block(&mut self) -> MoraResult<BlockId> {
        Ok(BlockId(self.read_var_u32()?))
    }

    pub(super) fn read_fn(&mut self) -> MoraResult<FnId> {
        Ok(FnId(self.read_var_u32()?))
    }

    pub(super) fn read_reg(&mut self) -> MoraResult<VReg> {
        Ok(VReg(self.read_var_u32()?))
    }

    pub(super) fn read_local(&mut self) -> MoraResult<LocalSlot> {
        let v = self.read_var_u32()?;
        let slot = u16::try_from(v).map_err(|_| corrupt("LocalSlot overflow"))?;
        Ok(LocalSlot(slot))
    }

    pub(super) fn read_upvalue(&mut self) -> MoraResult<UpvalueSlot> {
        let v = self.read_var_u32()?;
        let slot = u16::try_from(v).map_err(|_| corrupt("UpvalueSlot overflow"))?;
        Ok(UpvalueSlot(slot))
    }

    pub(super) fn read_global(&mut self) -> MoraResult<GlobalSlot> {
        let v = self.read_var_u32()?;
        let slot = u16::try_from(v).map_err(|_| corrupt("GlobalSlot overflow"))?;
        Ok(GlobalSlot(slot))
    }

    pub(super) fn read_regs(&mut self) -> MoraResult<Vec<VReg>> {
        let n = self.read_len(MAX_COLLECTION_LEN)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_reg()?);
        }
        Ok(out)
    }

    pub(super) fn read_named_regs(&mut self) -> MoraResult<Vec<(SymId, VReg)>> {
        let n = self.read_len(MAX_COLLECTION_LEN)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push((self.read_sym()?, self.read_reg()?));
        }
        Ok(out)
    }

    pub(super) fn read_captures(&mut self) -> MoraResult<Vec<CaptureSource>> {
        let n = self.read_len(MAX_COLLECTION_LEN)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let cap = match self.read_u8()? {
                0 => CaptureSource::ParentLocal(self.read_local()?),
                1 => CaptureSource::ParentUpvalue(self.read_upvalue()?),
                other => return Err(corrupt(format!("invalid CaptureSource tag {other}"))),
            };
            out.push(cap);
        }
        Ok(out)
    }
}

pub(super) fn decode_builtin_fn_id(tag: u8) -> MoraResult<BuiltinFnId> {
    Ok(match tag {
        0 => BuiltinFnId::Apply,
        1 => BuiltinFnId::Atom,
        2 => BuiltinFnId::Bool,
        3 => BuiltinFnId::Car,
        4 => BuiltinFnId::Cdr,
        5 => BuiltinFnId::Channel,
        6 => BuiltinFnId::Compose,
        7 => BuiltinFnId::Cons,
        8 => BuiltinFnId::Context,
        9 => BuiltinFnId::Curry,
        10 => BuiltinFnId::Deref,
        11 => BuiltinFnId::Eval,
        12 => BuiltinFnId::Float,
        13 => BuiltinFnId::Gensym,
        14 => BuiltinFnId::Grad,
        15 => BuiltinFnId::Int,
        16 => BuiltinFnId::Into,
        17 => BuiltinFnId::IsInstance,
        18 => BuiltinFnId::Jvp,
        19 => BuiltinFnId::KvAllocator,
        20 => BuiltinFnId::Len,
        21 => BuiltinFnId::Macroexpand,
        22 => BuiltinFnId::MemoryPool,
        23 => BuiltinFnId::MergeWith,
        24 => BuiltinFnId::MethodsOf,
        25 => BuiltinFnId::Partial,
        26 => BuiltinFnId::Print,
        27 => BuiltinFnId::Quote,
        28 => BuiltinFnId::Range,
        29 => BuiltinFnId::Read,
        30 => BuiltinFnId::Sleep,
        31 => BuiltinFnId::Str,
        32 => BuiltinFnId::Swap,
        33 => BuiltinFnId::Tail,
        34 => BuiltinFnId::TcpConnect,
        35 => BuiltinFnId::TcpListen,
        36 => BuiltinFnId::Tensor,
        37 => BuiltinFnId::TraceDag,
        38 => BuiltinFnId::TypeOf,
        39 => BuiltinFnId::Uncurry,
        40 => BuiltinFnId::ValueAndGrad,
        41 => BuiltinFnId::TlsConnect,
        42 => BuiltinFnId::TlsListen,
        43 => BuiltinFnId::Assert,
        44 => BuiltinFnId::AssertEq,
        45 => BuiltinFnId::ProcessGroup,
        46 => BuiltinFnId::TcpProcessGroup,
        47 => BuiltinFnId::Profiler,
        48 => BuiltinFnId::Ok,
        49 => BuiltinFnId::Err,
        50 => BuiltinFnId::TryCall,
        51 => BuiltinFnId::FbipStats,
        52 => BuiltinFnId::FbipResetStats,
        53 => BuiltinFnId::TraceValueAndGradDag,
        54 => BuiltinFnId::Bytes,
        55 => BuiltinFnId::BytesConcat,
        56 => BuiltinFnId::BytesFromHex,
        57 => BuiltinFnId::TryBytesFromHex,
        other => return Err(corrupt(format!("invalid BuiltinFnId tag {other}"))),
    })
}

pub(super) fn read_builtin_kind(r: &mut ByteReader<'_>) -> MoraResult<BuiltinKind> {
    Ok(match r.read_u8()? {
        0 => BuiltinKind::Print,
        1 => BuiltinKind::Range,
        2 => BuiltinKind::Len,
        3 => BuiltinKind::Json,
        4 => BuiltinKind::File,
        5 => BuiltinKind::Exec,
        6 => BuiltinKind::Eval,
        7 => BuiltinKind::Math,
        8 => BuiltinKind::Stats,
        9 => BuiltinKind::Linalg,
        10 => BuiltinKind::Random,
        11 => BuiltinKind::Tail,
        12 => {
            let id = decode_builtin_fn_id(r.read_u8()?)?;
            BuiltinKind::FreeFn(id.name())
        }
        other => return Err(corrupt(format!("invalid BuiltinKind tag {other}"))),
    })
}

pub(super) fn read_scalar(r: &mut ByteReader<'_>) -> MoraResult<ScalarValue> {
    Ok(match r.read_u8()? {
        0 => ScalarValue::F32(r.read_f32()?),
        1 => ScalarValue::F16(r.read_u16()?),
        2 => ScalarValue::BF16(r.read_u16()?),
        3 => ScalarValue::FP8E4M3(r.read_u8()?),
        4 => ScalarValue::FP8E5M2(r.read_u8()?),
        5 => ScalarValue::I32(r.read_u32()? as i32),
        6 => ScalarValue::I16(r.read_u16()? as i16),
        7 => ScalarValue::I8(r.read_u8()? as i8),
        8 => {
            let v = r.read_u8()? as i8;
            if !(-8..=7).contains(&v) {
                return Err(corrupt(format!("ScalarValue::I4 out of range: {v}")));
            }
            ScalarValue::I4(v)
        }
        9 => ScalarValue::U64(r.read_u64()?),
        10 => ScalarValue::U32(r.read_u32()?),
        11 => ScalarValue::U16(r.read_u16()?),
        12 => ScalarValue::U8(r.read_u8()?),
        other => return Err(corrupt(format!("invalid ScalarValue tag {other}"))),
    })
}

pub(super) fn read_binary_op(r: &mut ByteReader<'_>) -> MoraResult<BinaryOp> {
    Ok(match r.read_u8()? {
        0 => BinaryOp::Add,
        1 => BinaryOp::Sub,
        2 => BinaryOp::Mul,
        3 => BinaryOp::Div,
        4 => BinaryOp::Mod,
        5 => BinaryOp::Pow,
        6 => BinaryOp::MatMul,
        7 => BinaryOp::Equal,
        8 => BinaryOp::NotEqual,
        9 => BinaryOp::Greater,
        10 => BinaryOp::Less,
        11 => BinaryOp::GreaterEqual,
        12 => BinaryOp::LessEqual,
        13 => BinaryOp::BitAnd,
        14 => BinaryOp::BitOr,
        15 => BinaryOp::BitXor,
        16 => BinaryOp::Shl,
        17 => BinaryOp::Shr,
        other => return Err(corrupt(format!("invalid BinaryOp tag {other}"))),
    })
}

pub(super) fn read_const(r: &mut ByteReader<'_>) -> MoraResult<ControlConst> {
    Ok(match r.read_u8()? {
        0 => ControlConst::Nil,
        1 => ControlConst::Bool(r.read_bool()?),
        2 => ControlConst::Int(r.read_i64()?),
        3 => ControlConst::Float(r.read_f64()?),
        4 => ControlConst::Scalar(read_scalar(r)?),
        5 => ControlConst::String(r.read_str()?),
        6 => {
            let code = r.read_u32()?;
            let ch = char::from_u32(code)
                .ok_or_else(|| corrupt(format!("invalid char scalar {code}")))?;
            ControlConst::Char(ch)
        }
        7 => ControlConst::BuiltinFn(decode_builtin_fn_id(r.read_u8()?)?),
        8 => ControlConst::BuiltinModule(read_builtin_kind(r)?),
        9 => ControlConst::MissingArg,
        10 => {
            let len = r.read_len(MAX_STR_LEN)?;
            ControlConst::Bytes(r.read_bytes(len)?.to_vec())
        }
        other => return Err(corrupt(format!("invalid ControlConst tag {other}"))),
    })
}

pub(super) fn read_callee(r: &mut ByteReader<'_>) -> MoraResult<CalleeTarget> {
    Ok(match r.read_u8()? {
        0 => CalleeTarget::Builtin(decode_builtin_fn_id(r.read_u8()?)?),
        1 => CalleeTarget::Fn(r.read_fn()?),
        2 => CalleeTarget::Value(r.read_reg()?),
        3 => CalleeTarget::DynGlobal(r.read_sym()?),
        other => return Err(corrupt(format!("invalid CalleeTarget tag {other}"))),
    })
}

pub(super) fn read_pattern(r: &mut ByteReader<'_>, depth: usize) -> MoraResult<CompiledPattern> {
    if depth > MAX_PATTERN_DEPTH {
        return Err(corrupt("CompiledPattern exceeded maximum nesting depth"));
    }
    Ok(match r.read_u8()? {
        0 => CompiledPattern::Wildcard,
        1 => {
            let tgt = match r.read_u8()? {
                0 => PatternTarget::Local(r.read_local()?),
                1 => PatternTarget::Global(r.read_global()?),
                2 => PatternTarget::Dyn(r.read_sym()?),
                3 => PatternTarget::Discard,
                other => return Err(corrupt(format!("invalid PatternTarget tag {other}"))),
            };
            CompiledPattern::Bind(tgt)
        }
        2 => CompiledPattern::Nil,
        3 => CompiledPattern::Bool(r.read_bool()?),
        4 => CompiledPattern::Int(r.read_i64()?),
        5 => CompiledPattern::Float(r.read_f64()?),
        6 => CompiledPattern::Scalar(read_scalar(r)?),
        7 => {
            let code = r.read_u32()?;
            let ch = char::from_u32(code)
                .ok_or_else(|| corrupt(format!("invalid pattern char {code}")))?;
            CompiledPattern::Char(ch)
        }
        8 => CompiledPattern::String(r.read_str()?),
        9 => {
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut elems = Vec::with_capacity(n);
            for _ in 0..n {
                elems.push(read_pattern(r, depth + 1)?);
            }
            CompiledPattern::Tuple(elems)
        }
        10 => {
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut elements = Vec::with_capacity(n);
            for _ in 0..n {
                elements.push(read_pattern(r, depth + 1)?);
            }
            let rest = match r.read_u8()? {
                0 => None,
                1 => Some(Box::new(read_pattern(r, depth + 1)?)),
                other => return Err(corrupt(format!("invalid rest option tag {other}"))),
            };
            CompiledPattern::ListVec { elements, rest }
        }
        11 => CompiledPattern::ListCons {
            head: Box::new(read_pattern(r, depth + 1)?),
            tail: Box::new(read_pattern(r, depth + 1)?),
        },
        12 => {
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut required = Vec::with_capacity(n);
            for _ in 0..n {
                let k = r.read_str()?;
                let p = read_pattern(r, depth + 1)?;
                required.push((k, p));
            }
            let rest = r.read_bool()?;
            CompiledPattern::Dict { required, rest }
        }
        13 => CompiledPattern::TypeAscription {
            ty_name: r.read_str()?,
            inner: Box::new(read_pattern(r, depth + 1)?),
        },
        14 => {
            let enum_name = r.read_opt_str()?;
            let variant = r.read_str()?;
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut fields = Vec::with_capacity(n);
            for _ in 0..n {
                fields.push(read_pattern(r, depth + 1)?);
            }
            CompiledPattern::Variant {
                enum_name,
                variant,
                fields,
            }
        }
        15 => {
            let name = r.read_str()?;
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut fields = Vec::with_capacity(n);
            for _ in 0..n {
                let fname = r.read_str()?;
                let fpat = read_pattern(r, depth + 1)?;
                fields.push((fname, fpat));
            }
            let rest = r.read_bool()?;
            CompiledPattern::Struct { name, fields, rest }
        }
        16 => {
            let len = r.read_len(MAX_STR_LEN)?;
            CompiledPattern::Bytes(r.read_bytes(len)?.to_vec())
        }
        other => return Err(corrupt(format!("invalid CompiledPattern tag {other}"))),
    })
}

pub(super) fn read_opt_global(r: &mut ByteReader<'_>) -> MoraResult<Option<GlobalSlot>> {
    match r.read_u8()? {
        0 => Ok(None),
        1 => Ok(Some(r.read_global()?)),
        other => Err(corrupt(format!("invalid opt GlobalSlot tag {other}"))),
    }
}

pub(super) fn read_opt_fn(r: &mut ByteReader<'_>) -> MoraResult<Option<FnId>> {
    match r.read_u8()? {
        0 => Ok(None),
        1 => Ok(Some(r.read_fn()?)),
        other => Err(corrupt(format!("invalid opt FnId tag {other}"))),
    }
}

pub(super) fn read_opt_reg(r: &mut ByteReader<'_>) -> MoraResult<Option<VReg>> {
    match r.read_u8()? {
        0 => Ok(None),
        1 => Ok(Some(r.read_reg()?)),
        other => Err(corrupt(format!("invalid opt VReg tag {other}"))),
    }
}

pub(super) fn read_inst(r: &mut ByteReader<'_>) -> MoraResult<ControlInst> {
    Ok(match r.read_u8()? {
        0 => ControlInst::Const(r.read_reg()?, read_const(r)?),
        1 => ControlInst::Copy(r.read_reg()?, r.read_reg()?),
        2 => {
            let d = r.read_reg()?;
            let op = match r.read_u8()? {
                0 => UnaryOp::Truthy,
                1 => UnaryOp::Not,
                2 => UnaryOp::Neg,
                other => return Err(corrupt(format!("invalid UnaryOp tag {other}"))),
            };
            ControlInst::Unary(d, op, r.read_reg()?)
        }
        3 => ControlInst::Binary(
            r.read_reg()?,
            r.read_reg()?,
            read_binary_op(r)?,
            r.read_reg()?,
        ),
        4 => ControlInst::ListLit(r.read_reg()?, r.read_regs()?),
        5 => ControlInst::DictLit(r.read_reg()?, r.read_named_regs()?),
        6 => {
            let d = r.read_reg()?;
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut segs = Vec::with_capacity(n);
            for _ in 0..n {
                segs.push(match r.read_u8()? {
                    0 => ControlQqSegment::Quote(r.read_str()?),
                    1 => ControlQqSegment::Unquote(r.read_reg()?),
                    2 => ControlQqSegment::UnquoteSplice(r.read_reg()?),
                    other => return Err(corrupt(format!("invalid ControlQqSegment tag {other}"))),
                });
            }
            ControlInst::Quasiquote(d, segs)
        }
        7 => ControlInst::MakeClosure {
            dst: r.read_reg()?,
            fn_id: r.read_fn()?,
            captures: r.read_captures()?,
        },
        8 => {
            let dst = r.read_reg()?;
            let src = r.read_reg()?;
            let trait_name = r.read_sym()?;
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut generics = Vec::with_capacity(n);
            for _ in 0..n {
                generics.push(r.read_str()?);
            }
            ControlInst::MakeDynTrait {
                dst,
                src,
                trait_name,
                generics,
            }
        }
        9 => ControlInst::LoadLocal(r.read_reg()?, r.read_local()?),
        10 => ControlInst::StoreLocal(r.read_local()?, r.read_reg()?),
        11 => ControlInst::IsMissingArg(r.read_reg()?, r.read_local()?),
        12 => ControlInst::LoadUpvalue(r.read_reg()?, r.read_upvalue()?),
        13 => ControlInst::StoreUpvalue(r.read_upvalue()?, r.read_reg()?),
        14 => ControlInst::LoadGlobal(r.read_reg()?, r.read_global()?),
        15 => ControlInst::StoreGlobal(r.read_global()?, r.read_reg()?),
        16 => ControlInst::LoadDyn(r.read_reg()?, r.read_sym()?),
        17 => ControlInst::DefineDyn(r.read_sym()?, r.read_reg()?, r.read_bool()?),
        18 => ControlInst::AssignDyn(r.read_sym()?, r.read_reg()?),
        19 => ControlInst::ExportGlobal(r.read_global()?),
        20 => ControlInst::ExportDyn(r.read_sym()?),
        21 => ControlInst::Index(r.read_reg()?, r.read_reg()?, r.read_reg()?),
        22 => ControlInst::IndexAssign(r.read_reg()?, r.read_reg()?, r.read_reg()?, r.read_reg()?),
        23 => {
            let dst = r.read_reg()?;
            let target = r.read_reg()?;
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut axes = Vec::with_capacity(n);
            for _ in 0..n {
                axes.push(match r.read_u8()? {
                    0 => ControlSliceAxis::Index(r.read_reg()?),
                    1 => ControlSliceAxis::Range {
                        start: read_opt_reg(r)?,
                        stop: read_opt_reg(r)?,
                        step: read_opt_reg(r)?,
                    },
                    2 => ControlSliceAxis::Ellipsis,
                    3 => ControlSliceAxis::NewAxis,
                    other => return Err(corrupt(format!("invalid ControlSliceAxis tag {other}"))),
                });
            }
            ControlInst::TensorSlice { dst, target, axes }
        }
        24 => ControlInst::Call {
            dst: r.read_reg()?,
            target: read_callee(r)?,
            args: r.read_regs()?,
            named_args: r.read_named_regs()?,
        },
        25 => ControlInst::ModuleCall {
            dst: r.read_reg()?,
            module: read_builtin_kind(r)?,
            method: r.read_sym()?,
            args: r.read_regs()?,
            named_args: r.read_named_regs()?,
        },
        26 => ControlInst::MethodCall {
            dst: r.read_reg()?,
            receiver: r.read_reg()?,
            method: r.read_sym()?,
            args: r.read_regs()?,
            named_args: r.read_named_regs()?,
        },
        27 => ControlInst::Pipe {
            dst: r.read_reg()?,
            lhs: r.read_reg()?,
            rhs: r.read_reg()?,
        },
        28 => ControlInst::MatchPattern {
            dst_ok: r.read_reg()?,
            val: r.read_reg()?,
            pattern: read_pattern(r, 0)?,
        },
        29 => ControlInst::Handle {
            dst: r.read_reg()?,
            effect: r.read_sym()?,
            body_fn: r.read_fn()?,
            body_captures: r.read_captures()?,
            handler_fn: r.read_fn()?,
            handler_captures: r.read_captures()?,
            auto_resume: r.read_bool()?,
        },
        30 => ControlInst::Transaction {
            dst: r.read_reg()?,
            body_fn: r.read_fn()?,
            body_captures: r.read_captures()?,
            comp_fn: r.read_fn()?,
            comp_captures: r.read_captures()?,
        },
        31 => {
            let dst = r.read_reg()?;
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut segments = Vec::with_capacity(n);
            for _ in 0..n {
                segments.push(match r.read_u8()? {
                    0 => {
                        let wn = r.read_len(MAX_COLLECTION_LEN)?;
                        let mut workers = Vec::with_capacity(wn);
                        for _ in 0..wn {
                            workers.push((r.read_sym()?, r.read_fn()?, r.read_captures()?));
                        }
                        ParallelSegment::WorkerBatch(workers)
                    }
                    1 => ParallelSegment::Sequential(r.read_fn()?, r.read_captures()?),
                    other => return Err(corrupt(format!("invalid ParallelSegment tag {other}"))),
                });
            }
            ControlInst::Parallel { dst, segments }
        }
        32 => {
            let dst = r.read_reg()?;
            let target = match r.read_u8()? {
                0 => ControlSpawnTarget::Call {
                    target: read_callee(r)?,
                    args: r.read_regs()?,
                    named_args: r.read_named_regs()?,
                },
                1 => ControlSpawnTarget::MethodCall {
                    receiver: r.read_reg()?,
                    method: r.read_sym()?,
                    args: r.read_regs()?,
                    named_args: r.read_named_regs()?,
                },
                2 => ControlSpawnTarget::Callable(r.read_reg()?),
                other => return Err(corrupt(format!("invalid ControlSpawnTarget tag {other}"))),
            };
            ControlInst::Spawn { dst, target }
        }
        33 => {
            let dst = r.read_reg()?;
            let n = r.read_len(MAX_COLLECTION_LEN)?;
            let mut arms = Vec::with_capacity(n);
            for _ in 0..n {
                arms.push(match r.read_u8()? {
                    0 => ControlSelectArm::Recv {
                        channel: r.read_reg()?,
                        has_binding: r.read_bool()?,
                        body_fn: r.read_fn()?,
                        captures: r.read_captures()?,
                    },
                    1 => ControlSelectArm::Send {
                        channel: r.read_reg()?,
                        value: r.read_reg()?,
                        body_fn: r.read_fn()?,
                        captures: r.read_captures()?,
                    },
                    2 => ControlSelectArm::Timeout {
                        ms: r.read_reg()?,
                        body_fn: r.read_fn()?,
                        captures: r.read_captures()?,
                    },
                    3 => ControlSelectArm::Default {
                        body_fn: r.read_fn()?,
                        captures: r.read_captures()?,
                    },
                    other => return Err(corrupt(format!("invalid ControlSelectArm tag {other}"))),
                });
            }
            ControlInst::Select { dst, arms }
        }
        34 => ControlInst::NoGrad {
            dst: r.read_reg()?,
            body_fn: r.read_fn()?,
            body_captures: r.read_captures()?,
        },
        35 => ControlInst::Import {
            path: r.read_str()?,
        },
        36 => {
            let name = r.read_sym()?;
            let given = r.read_reg()?;
            let expects = r.read_regs()?;
            let tolerance = match r.read_u8()? {
                0 => None,
                1 => Some(r.read_f64()?),
                other => return Err(corrupt(format!("invalid tolerance tag {other}"))),
            };
            let replay_path = r.read_opt_str()?;
            ControlInst::EvalAssert {
                name,
                given,
                expects,
                tolerance,
                replay_path,
            }
        }
        37 => ControlInst::Assert(r.read_reg()?, r.read_reg()?),
        38 => ControlInst::Commit,
        39 => ControlInst::Rollback,
        40 => ControlInst::RegisterTypeAlias {
            name: r.read_sym()?,
            target: r.read_str()?,
            dst: read_opt_global(r)?,
        },
        41 => {
            let name = r.read_sym()?;
            let n_tp = r.read_len(MAX_COLLECTION_LEN)?;
            let mut type_params = Vec::with_capacity(n_tp);
            for _ in 0..n_tp {
                type_params.push(r.read_sym()?);
            }
            let n_cp = r.read_len(MAX_COLLECTION_LEN)?;
            let mut const_params = Vec::with_capacity(n_cp);
            for _ in 0..n_cp {
                const_params.push(r.read_sym()?);
            }
            let n_csb = r.read_len(MAX_COLLECTION_LEN)?;
            let mut const_shape_bindings = Vec::with_capacity(n_csb);
            for _ in 0..n_csb {
                let vsym = r.read_sym()?;
                let csym = r.read_sym()?;
                let pidx = r.read_var_u32()? as usize;
                let aidx = r.read_var_u32()? as usize;
                const_shape_bindings.push((vsym, csym, pidx, aidx));
            }
            let n_var = r.read_len(MAX_COLLECTION_LEN)?;
            let mut variants = Vec::with_capacity(n_var);
            for _ in 0..n_var {
                let vname = r.read_sym()?;
                let n_p = r.read_len(MAX_COLLECTION_LEN)?;
                let mut payloads = Vec::with_capacity(n_p);
                for _ in 0..n_p {
                    payloads.push(r.read_str()?);
                }
                variants.push((vname, payloads));
            }
            ControlInst::RegisterEnum {
                name,
                type_params,
                const_params,
                const_shape_bindings,
                variants,
                dst: read_opt_global(r)?,
            }
        }
        42 => {
            let name = r.read_sym()?;
            let n_tp = r.read_len(MAX_COLLECTION_LEN)?;
            let mut type_params = Vec::with_capacity(n_tp);
            for _ in 0..n_tp {
                type_params.push(r.read_sym()?);
            }
            let n_cp = r.read_len(MAX_COLLECTION_LEN)?;
            let mut const_params = Vec::with_capacity(n_cp);
            for _ in 0..n_cp {
                const_params.push(r.read_sym()?);
            }
            let n_csb = r.read_len(MAX_COLLECTION_LEN)?;
            let mut const_shape_bindings = Vec::with_capacity(n_csb);
            for _ in 0..n_csb {
                let csym = r.read_sym()?;
                let fidx = r.read_var_u32()? as usize;
                let aidx = r.read_var_u32()? as usize;
                const_shape_bindings.push((csym, fidx, aidx));
            }
            let n_f = r.read_len(MAX_COLLECTION_LEN)?;
            let mut fields = Vec::with_capacity(n_f);
            for _ in 0..n_f {
                let fname = r.read_sym()?;
                let type_name = r.read_str()?;
                let default_fn = read_opt_fn(r)?;
                let n_t = r.read_len(MAX_COLLECTION_LEN)?;
                let mut tags = Vec::with_capacity(n_t);
                for _ in 0..n_t {
                    tags.push((r.read_str()?, r.read_str()?));
                }
                fields.push(ControlStructField {
                    name: fname,
                    type_name,
                    default_fn,
                    tags,
                });
            }
            ControlInst::RegisterStruct {
                name,
                type_params,
                const_params,
                const_shape_bindings,
                fields,
                dst: read_opt_global(r)?,
            }
        }
        43 => {
            let name = r.read_sym()?;
            let n_tp = r.read_len(MAX_COLLECTION_LEN)?;
            let mut type_params = Vec::with_capacity(n_tp);
            for _ in 0..n_tp {
                type_params.push(r.read_sym()?);
            }
            let n_par = r.read_len(MAX_COLLECTION_LEN)?;
            let mut parents = Vec::with_capacity(n_par);
            for _ in 0..n_par {
                parents.push(r.read_sym()?);
            }
            let n_m = r.read_len(MAX_COLLECTION_LEN)?;
            let mut methods = Vec::with_capacity(n_m);
            for _ in 0..n_m {
                let mname = r.read_sym()?;
                let n_p = r.read_len(MAX_COLLECTION_LEN)?;
                let mut params = Vec::with_capacity(n_p);
                for _ in 0..n_p {
                    params.push((r.read_sym()?, r.read_opt_str()?));
                }
                let return_type = r.read_opt_str()?;
                let has_self = r.read_bool()?;
                let default_fn = read_opt_fn(r)?;
                methods.push(ControlTraitMethod {
                    name: mname,
                    params,
                    return_type,
                    has_self,
                    default_fn,
                });
            }
            ControlInst::RegisterTrait {
                name,
                type_params,
                parents,
                methods,
                dst: read_opt_global(r)?,
            }
        }
        44 => {
            let trait_name = match r.read_u8()? {
                0 => None,
                1 => Some(r.read_sym()?),
                other => return Err(corrupt(format!("invalid opt trait_name tag {other}"))),
            };
            let n_tg = r.read_len(MAX_COLLECTION_LEN)?;
            let mut trait_generics = Vec::with_capacity(n_tg);
            for _ in 0..n_tg {
                trait_generics.push(r.read_str()?);
            }
            let target_type = r.read_sym()?;
            let n_gg = r.read_len(MAX_COLLECTION_LEN)?;
            let mut target_generics = Vec::with_capacity(n_gg);
            for _ in 0..n_gg {
                target_generics.push(r.read_str()?);
            }
            let n_m = r.read_len(MAX_COLLECTION_LEN)?;
            let mut methods = Vec::with_capacity(n_m);
            for _ in 0..n_m {
                methods.push(ControlImplMethod {
                    name: r.read_sym()?,
                    fn_id: r.read_fn()?,
                    has_self: r.read_bool()?,
                });
            }
            ControlInst::RegisterImpl {
                trait_name,
                trait_generics,
                target_type,
                target_generics,
                methods,
            }
        }
        45 => {
            let name = r.read_sym()?;
            let n_p = r.read_len(MAX_COLLECTION_LEN)?;
            let mut params = Vec::with_capacity(n_p);
            for _ in 0..n_p {
                params.push(r.read_sym()?);
            }
            ControlInst::RegisterMacro {
                name,
                params,
                body_fn: r.read_fn()?,
                dst: read_opt_global(r)?,
            }
        }
        46 => {
            let name = r.read_sym()?;
            let n_p = r.read_len(MAX_COLLECTION_LEN)?;
            let mut params = Vec::with_capacity(n_p);
            for _ in 0..n_p {
                params.push(r.read_sym()?);
            }
            ControlInst::RegisterTask {
                name,
                params,
                fn_id: r.read_fn()?,
                dst: read_opt_global(r)?,
            }
        }
        47 => ControlInst::KeepAlive(r.read_reg()?),
        48 => {
            let dst = r.read_reg()?;
            let target = read_callee(r)?;
            let n_ca = r.read_len(MAX_COLLECTION_LEN)?;
            let mut const_args = Vec::with_capacity(n_ca);
            for _ in 0..n_ca {
                const_args.push((r.read_sym()?, r.read_i64()?));
            }
            let args = r.read_regs()?;
            let n_na = r.read_len(MAX_COLLECTION_LEN)?;
            let mut named_args = Vec::with_capacity(n_na);
            for _ in 0..n_na {
                named_args.push((r.read_sym()?, r.read_reg()?));
            }
            ControlInst::CallGeneric {
                dst,
                target,
                const_args,
                args,
                named_args,
            }
        }
        49 => ControlInst::GetConstGeneric {
            dst: r.read_reg()?,
            src: r.read_reg()?,
            name: r.read_sym()?,
        },
        50 => {
            let name = r.read_sym()?;
            let len = r.read_len(MAX_COLLECTION_LEN)?;
            let raw = r.read_bytes(len)?;
            let program = crate::common::kernel_ir::KernelProgram::decode_bytes(raw)?;
            ControlInst::RegisterKernel {
                name,
                program: Box::new(program),
                dst: read_opt_global(r)?,
            }
        }
        51 => ControlInst::FreshLocalCell(r.read_local()?),
        52 => ControlInst::TryProbe(r.read_reg()?, r.read_reg()?),
        53 => ControlInst::TryUnwrap(r.read_reg()?, r.read_reg()?),
        54 => ControlInst::PushDefer {
            fn_id: r.read_fn()?,
            captures: r.read_captures()?,
        },
        55 => ControlInst::MoveLocal(r.read_reg()?, r.read_local()?),
        56 => ControlInst::MoveGlobal(r.read_reg()?, r.read_global()?),
        57 => ControlInst::DropLocal(r.read_local()?),
        58 => ControlInst::DropReg(r.read_reg()?),
        59 => {
            let dst = r.read_reg()?;
            let receiver = r.read_reg()?;
            let field = r.read_sym()?;
            let slot = match r.read_u8()? {
                0 => None,
                1 => Some(r.read_var_u32()?),
                other => return Err(corrupt(format!("invalid ProjectField slot tag {other}"))),
            };
            ControlInst::ProjectField {
                dst,
                receiver,
                field,
                slot,
            }
        }
        60 => ControlInst::BorrowLocal(r.read_reg()?, r.read_local()?),
        other => return Err(corrupt(format!("invalid ControlInst opcode {other}"))),
    })
}

pub(super) fn read_terminator(r: &mut ByteReader<'_>) -> MoraResult<ControlTerminator> {
    Ok(match r.read_u8()? {
        0 => ControlTerminator::Jump {
            target: r.read_block()?,
            args: r.read_regs()?,
        },
        1 => ControlTerminator::Branch {
            cond: r.read_reg()?,
            then_bb: r.read_block()?,
            then_args: r.read_regs()?,
            else_bb: r.read_block()?,
            else_args: r.read_regs()?,
        },
        2 => ControlTerminator::Return(read_opt_reg(r)?),
        3 => ControlTerminator::Perform {
            effect: r.read_sym()?,
            args: r.read_regs()?,
            resume_bb: r.read_block()?,
        },
        4 => ControlTerminator::TailCall {
            target: read_callee(r)?,
            args: r.read_regs()?,
        },
        5 => ControlTerminator::Halt(read_opt_reg(r)?),
        6 => ControlTerminator::Unreachable,
        other => return Err(corrupt(format!("invalid ControlTerminator tag {other}"))),
    })
}

pub(super) fn read_function_kind(r: &mut ByteReader<'_>) -> MoraResult<FunctionKind> {
    Ok(match r.read_u8()? {
        0 => FunctionKind::Main,
        1 => FunctionKind::Task,
        2 => FunctionKind::Closure,
        3 => FunctionKind::Macro,
        4 => FunctionKind::HandleBody,
        5 => FunctionKind::HandleHandler,
        6 => FunctionKind::TransactionBody,
        7 => FunctionKind::TransactionComp,
        8 => FunctionKind::Worker,
        9 => FunctionKind::ParallelSeq,
        10 => FunctionKind::SelectArm,
        11 => FunctionKind::NoGradBody,
        12 => FunctionKind::TraitDefault,
        13 => FunctionKind::ImplMethod,
        14 => FunctionKind::DefaultArg,
        other => return Err(corrupt(format!("invalid FunctionKind tag {other}"))),
    })
}

pub(super) fn read_program(r: &mut ByteReader<'_>) -> MoraResult<ControlProgram> {
    // 1. Symbol table
    let n_syms = r.read_len(MAX_COLLECTION_LEN)?;
    let mut names = Vec::with_capacity(n_syms);
    for _ in 0..n_syms {
        names.push(r.read_str()?);
    }
    let symbols = SymbolTable::from_names(names);

    // 2. Entry function ID
    let entry = r.read_fn()?;

    // 2b. P6-1: global ownership policy.
    let preserve_globals_at_exit = r.read_bool()?;

    // 3. Global metadata
    let n_globals = r.read_len(MAX_COLLECTION_LEN)?;
    let mut globals = Vec::with_capacity(n_globals);
    for _ in 0..n_globals {
        let sym = r.read_sym()?;
        let name = r.read_str()?;
        let exported = r.read_bool()?;
        let kind = match r.read_u8()? {
            0 => GlobalKind::Var,
            1 => GlobalKind::Task(r.read_fn()?),
            2 => GlobalKind::Macro(r.read_fn()?),
            3 => GlobalKind::Enum,
            4 => GlobalKind::Struct,
            5 => GlobalKind::Trait,
            6 => GlobalKind::TypeAlias,
            7 => GlobalKind::Kernel,
            other => return Err(corrupt(format!("invalid GlobalKind tag {other}"))),
        };
        globals.push(GlobalMeta {
            sym,
            name,
            exported,
            kind,
        });
    }

    // 4. Functions
    let n_funcs = r.read_len(MAX_COLLECTION_LEN)?;
    let mut functions = Vec::with_capacity(n_funcs);
    for _ in 0..n_funcs {
        let id = r.read_fn()?;
        let name = match r.read_u8()? {
            0 => None,
            1 => Some(r.read_sym()?),
            other => return Err(corrupt(format!("invalid opt fn name tag {other}"))),
        };
        let kind = read_function_kind(r)?;
        let n_params = r.read_len(MAX_COLLECTION_LEN)?;
        let mut params = Vec::with_capacity(n_params);
        for _ in 0..n_params {
            params.push(r.read_sym()?);
        }
        let n_def = r.read_len(MAX_COLLECTION_LEN)?;
        let mut param_has_default = Vec::with_capacity(n_def);
        for _ in 0..n_def {
            param_has_default.push(r.read_bool()?);
        }
        let n_pb = r.read_len(MAX_COLLECTION_LEN)?;
        let mut param_borrows = Vec::with_capacity(n_pb);
        for _ in 0..n_pb {
            param_borrows.push(r.read_bool()?);
        }
        let n_uv = r.read_len(MAX_COLLECTION_LEN)?;
        let mut upvalues = Vec::with_capacity(n_uv);
        for _ in 0..n_uv {
            let sym = r.read_sym()?;
            let source = match r.read_u8()? {
                0 => CaptureSource::ParentLocal(r.read_local()?),
                1 => CaptureSource::ParentUpvalue(r.read_upvalue()?),
                other => return Err(corrupt(format!("invalid UpvalueDesc source tag {other}"))),
            };
            let shared = r.read_bool()?;
            upvalues.push(UpvalueDesc {
                sym,
                source,
                shared,
            });
        }
        let n_sh = r.read_len(MAX_COLLECTION_LEN)?;
        let mut shared_locals = Vec::with_capacity(n_sh);
        for _ in 0..n_sh {
            shared_locals.push(r.read_bool()?);
        }
        let n_ln = r.read_len(MAX_COLLECTION_LEN)?;
        let mut local_names = Vec::with_capacity(n_ln);
        for _ in 0..n_ln {
            local_names.push(r.read_sym()?);
        }
        let n_locals = r.read_u16()?;
        let n_regs = r.read_var_u32()?;
        let fn_entry = r.read_block()?;
        let handler_k_slot = match r.read_u8()? {
            0 => None,
            1 => Some(r.read_local()?),
            other => return Err(corrupt(format!("invalid handler_k_slot tag {other}"))),
        };
        let n_ha = r.read_len(MAX_COLLECTION_LEN)?;
        let mut handler_arg_slots = Vec::with_capacity(n_ha);
        for _ in 0..n_ha {
            handler_arg_slots.push(match r.read_u8()? {
                0 => None,
                1 => Some(r.read_local()?),
                other => return Err(corrupt(format!("invalid handler_arg_slot tag {other}"))),
            });
        }
        let n_blocks = r.read_len(MAX_COLLECTION_LEN)?;
        let mut blocks = Vec::with_capacity(n_blocks);
        for _ in 0..n_blocks {
            let bb_id = r.read_block()?;
            let bb_params = r.read_regs()?;
            let n_insts = r.read_len(MAX_COLLECTION_LEN)?;
            let mut insts = Vec::with_capacity(n_insts);
            for _ in 0..n_insts {
                insts.push(read_inst(r)?);
            }
            let n_masks = r.read_len(MAX_COLLECTION_LEN)?;
            if n_masks != 0 && n_masks != n_insts {
                return Err(corrupt(format!(
                    "inst_kill_masks length {n_masks} != insts length {n_insts}"
                )));
            }
            let mut inst_kill_masks = Vec::with_capacity(n_masks);
            for _ in 0..n_masks {
                let nw = r.read_len(MAX_COLLECTION_LEN)?;
                let mut ws = Vec::with_capacity(nw);
                for _ in 0..nw {
                    ws.push(r.read_var_u64()?);
                }
                inst_kill_masks.push(crate::mir::control::KillMask::from_words(ws));
            }
            let ntw = r.read_len(MAX_COLLECTION_LEN)?;
            let mut tws = Vec::with_capacity(ntw);
            for _ in 0..ntw {
                tws.push(r.read_var_u64()?);
            }
            let term_kill_mask = crate::mir::control::KillMask::from_words(tws);
            let terminator = read_terminator(r)?;
            blocks.push(BasicBlock {
                id: bb_id,
                params: bb_params,
                insts,
                inst_kill_masks,
                term_kill_mask,
                terminator,
            });
        }
        functions.push(ControlFunction {
            id,
            name,
            kind,
            params,
            param_has_default,
            param_borrows,
            upvalues,
            shared_locals,
            local_names,
            n_locals,
            n_regs,
            blocks,
            entry: fn_entry,
            handler_k_slot,
            handler_arg_slots,
        });
    }

    let prog = ControlProgram {
        symbols,
        functions,
        entry,
        globals,
        preserve_globals_at_exit,
    };
    verify_program(&prog)?;
    Ok(prog)
}
