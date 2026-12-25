pub mod cp;
pub mod opcodes;
pub mod stackmap;

use cp::ConstantPool;
use std::fmt::Write;

#[derive(Debug, Clone)]
pub struct FieldDef {
    pub access_flags: u16,
    pub name: String,
    pub descriptor: String,
    pub constant_value_cp: Option<u16>,
}

#[derive(Debug, Clone)]
pub struct ExceptionEntry {
    pub start_pc: u16,
    pub end_pc: u16,
    pub handler_pc: u16,
    pub catch_type_cp: u16,
}

#[derive(Debug, Clone)]
pub struct LineNumberEntry {
    pub start_pc: u16,
    pub line_number: u16,
}

#[derive(Debug, Clone)]
pub struct MethodDef {
    pub access_flags: u16,
    pub name: String,
    pub descriptor: String,
    pub max_stack: u16,
    pub max_locals: u16,
    pub code: Vec<u8>,
    pub exceptions: Vec<ExceptionEntry>,
    pub stack_map_table: Option<Vec<u8>>,
    pub line_numbers: Vec<LineNumberEntry>,
}

#[derive(Debug, Clone)]
pub struct InnerClassEntry {
    pub inner_class: String,
    pub outer_class: String,
    pub inner_name: String,
    pub access_flags: u16,
}

pub struct ClassFileBuilder {
    pub major_version: u16,
    pub minor_version: u16,
    pub access_flags: u16,
    pub this_class: String,
    pub super_class: String,
    pub cp: ConstantPool,
    pub fields: Vec<FieldDef>,
    pub methods: Vec<MethodDef>,
    pub inner_classes: Vec<InnerClassEntry>,
    pub source_file: Option<String>,
}

impl ClassFileBuilder {
    pub fn new(this_class: String, access_flags: u16, major_version: u16) -> Self {
        Self {
            major_version,
            minor_version: 0,
            access_flags,
            this_class,
            super_class: "java/lang/Object".to_string(),
            cp: ConstantPool::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            inner_classes: Vec::new(),
            source_file: None,
        }
    }

    pub fn encode(mut self) -> Vec<u8> {
        // Pre-intern all CP indices before writing CP section!
        let this_idx = self.cp.class(&self.this_class);
        let super_idx = self.cp.class(&self.super_class);

        let const_val_attr_idx = if self.fields.iter().any(|f| f.constant_value_cp.is_some()) {
            Some(self.cp.utf8("ConstantValue"))
        } else {
            None
        };

        let mut field_metas = Vec::with_capacity(self.fields.len());
        for f in &self.fields {
            let ni = self.cp.utf8(&f.name);
            let di = self.cp.utf8(&f.descriptor);
            field_metas.push((f.access_flags, ni, di, f.constant_value_cp));
        }

        let code_attr_idx = if !self.methods.is_empty() {
            Some(self.cp.utf8("Code"))
        } else {
            None
        };
        let smt_attr_idx = if self.methods.iter().any(|m| m.stack_map_table.is_some()) {
            Some(self.cp.utf8("StackMapTable"))
        } else {
            None
        };
        let lnt_attr_idx = if self.methods.iter().any(|m| !m.line_numbers.is_empty()) {
            Some(self.cp.utf8("LineNumberTable"))
        } else {
            None
        };

        let mut method_metas = Vec::with_capacity(self.methods.len());
        for m in &self.methods {
            let ni = self.cp.utf8(&m.name);
            let di = self.cp.utf8(&m.descriptor);
            method_metas.push((ni, di));
        }

        let inner_attr_idx = if !self.inner_classes.is_empty() {
            Some(self.cp.utf8("InnerClasses"))
        } else {
            None
        };
        let mut inner_metas = Vec::with_capacity(self.inner_classes.len());
        for ic in &self.inner_classes {
            let inner_cp = self.cp.class(&ic.inner_class);
            let outer_cp = self.cp.class(&ic.outer_class);
            let name_cp = self.cp.utf8(&ic.inner_name);
            inner_metas.push((inner_cp, outer_cp, name_cp, ic.access_flags));
        }

        let source_attr_pair = self.source_file.as_ref().map(|sf| {
            let attr_idx = self.cp.utf8("SourceFile");
            let file_idx = self.cp.utf8(sf);
            (attr_idx, file_idx)
        });

        // Now assemble binary .class stream (big-endian)
        let mut out = Vec::new();
        out.extend_from_slice(&0xCAFEBABEu32.to_be_bytes());
        out.extend_from_slice(&self.minor_version.to_be_bytes());
        out.extend_from_slice(&self.major_version.to_be_bytes());

        self.cp.encode(&mut out);

        out.extend_from_slice(&self.access_flags.to_be_bytes());
        out.extend_from_slice(&this_idx.to_be_bytes());
        out.extend_from_slice(&super_idx.to_be_bytes());

        // Interfaces (0)
        out.extend_from_slice(&0u16.to_be_bytes());

        // Fields
        out.extend_from_slice(&(field_metas.len() as u16).to_be_bytes());
        for (flags, ni, di, cv_opt) in field_metas {
            out.extend_from_slice(&flags.to_be_bytes());
            out.extend_from_slice(&ni.to_be_bytes());
            out.extend_from_slice(&di.to_be_bytes());
            if let Some(cv_cp) = cv_opt {
                out.extend_from_slice(&1u16.to_be_bytes());
                out.extend_from_slice(&const_val_attr_idx.unwrap().to_be_bytes());
                out.extend_from_slice(&2u32.to_be_bytes());
                out.extend_from_slice(&cv_cp.to_be_bytes());
            } else {
                out.extend_from_slice(&0u16.to_be_bytes());
            }
        }

        // Methods
        out.extend_from_slice(&(self.methods.len() as u16).to_be_bytes());
        for (m, (ni, di)) in self.methods.iter().zip(method_metas.into_iter()) {
            out.extend_from_slice(&m.access_flags.to_be_bytes());
            out.extend_from_slice(&ni.to_be_bytes());
            out.extend_from_slice(&di.to_be_bytes());
            // 1 attribute: Code
            out.extend_from_slice(&1u16.to_be_bytes());

            let mut code_body = Vec::new();
            code_body.extend_from_slice(&m.max_stack.to_be_bytes());
            code_body.extend_from_slice(&m.max_locals.to_be_bytes());
            code_body.extend_from_slice(&(m.code.len() as u32).to_be_bytes());
            code_body.extend_from_slice(&m.code);

            code_body.extend_from_slice(&(m.exceptions.len() as u16).to_be_bytes());
            for ex in &m.exceptions {
                code_body.extend_from_slice(&ex.start_pc.to_be_bytes());
                code_body.extend_from_slice(&ex.end_pc.to_be_bytes());
                code_body.extend_from_slice(&ex.handler_pc.to_be_bytes());
                code_body.extend_from_slice(&ex.catch_type_cp.to_be_bytes());
            }

            let mut sub_attrs: Vec<(u16, Vec<u8>)> = Vec::new();
            if let Some(smt) = &m.stack_map_table {
                sub_attrs.push((smt_attr_idx.unwrap(), smt.clone()));
            }
            if !m.line_numbers.is_empty() {
                let mut lnt = Vec::with_capacity(2 + m.line_numbers.len() * 4);
                lnt.extend_from_slice(&(m.line_numbers.len() as u16).to_be_bytes());
                for ln in &m.line_numbers {
                    lnt.extend_from_slice(&ln.start_pc.to_be_bytes());
                    lnt.extend_from_slice(&ln.line_number.to_be_bytes());
                }
                sub_attrs.push((lnt_attr_idx.unwrap(), lnt));
            }

            code_body.extend_from_slice(&(sub_attrs.len() as u16).to_be_bytes());
            for (aname, abody) in sub_attrs {
                code_body.extend_from_slice(&aname.to_be_bytes());
                code_body.extend_from_slice(&(abody.len() as u32).to_be_bytes());
                code_body.extend_from_slice(&abody);
            }

            out.extend_from_slice(&code_attr_idx.unwrap().to_be_bytes());
            out.extend_from_slice(&(code_body.len() as u32).to_be_bytes());
            out.extend_from_slice(&code_body);
        }

        // Class attributes
        let mut class_attrs: Vec<(u16, Vec<u8>)> = Vec::new();
        if let Some(idx) = inner_attr_idx {
            let mut body = Vec::with_capacity(2 + inner_metas.len() * 8);
            body.extend_from_slice(&(inner_metas.len() as u16).to_be_bytes());
            for (ic, oc, nm, fl) in inner_metas {
                body.extend_from_slice(&ic.to_be_bytes());
                body.extend_from_slice(&oc.to_be_bytes());
                body.extend_from_slice(&nm.to_be_bytes());
                body.extend_from_slice(&fl.to_be_bytes());
            }
            class_attrs.push((idx, body));
        }
        if let Some((attr_idx, file_idx)) = source_attr_pair {
            class_attrs.push((attr_idx, file_idx.to_be_bytes().to_vec()));
        }

        out.extend_from_slice(&(class_attrs.len() as u16).to_be_bytes());
        for (aname, abody) in class_attrs {
            out.extend_from_slice(&aname.to_be_bytes());
            out.extend_from_slice(&(abody.len() as u32).to_be_bytes());
            out.extend_from_slice(&abody);
        }

        out
    }
}

pub fn java_version_to_major(java_ver: u16) -> u16 {
    // Java 8 -> 52, Java 11 -> 55, Java 17 -> 61, Java 21 -> 65
    if java_ver >= 45 {
        java_ver
    } else {
        java_ver + 44
    }
}

// ---------------------------------------------------------------------------
// Binary .class Decoder & Human-Readable Disassembler (`jlasm disasm`)
// ---------------------------------------------------------------------------

struct BinReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn u1(&mut self) -> Result<u8, String> {
        let b = *self.buf.get(self.pos).ok_or("Unexpected EOF")?;
        self.pos += 1;
        Ok(b)
    }
    fn u2(&mut self) -> Result<u16, String> {
        let hi = self.u1()? as u16;
        let lo = self.u1()? as u16;
        Ok((hi << 8) | lo)
    }
    fn u4(&mut self) -> Result<u32, String> {
        let a = self.u2()? as u32;
        let b = self.u2()? as u32;
        Ok((a << 16) | b)
    }
    fn slice(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self
            .buf
            .get(self.pos..self.pos + n)
            .ok_or("Unexpected EOF in slice")?;
        self.pos += n;
        Ok(s)
    }
}

#[derive(Clone, Debug)]
enum DecCp {
    Empty,
    Utf8(String),
    Integer(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    Class(u16),
    String(u16),
    Fieldref(u16, u16),
    Methodref(u16, u16),
    InterfaceMethodref(u16, u16),
    NameAndType(u16, u16),
    Other,
}

fn format_cp(cp: &[DecCp], idx: u16) -> String {
    match cp.get(idx as usize) {
        Some(DecCp::Utf8(s)) => s.clone(),
        Some(DecCp::Integer(v)) => format!("int {}", v),
        Some(DecCp::Float(v)) => format!("float {}f", v),
        Some(DecCp::Long(v)) => format!("long {}L", v),
        Some(DecCp::Double(v)) => format!("double {}", v),
        Some(DecCp::Class(ni)) => format_cp(cp, *ni),
        Some(DecCp::String(si)) => format!("{:?}", format_cp(cp, *si)),
        Some(DecCp::Fieldref(c, nt)) => format!("{}.{}", format_cp(cp, *c), format_cp(cp, *nt)),
        Some(DecCp::Methodref(c, nt)) => format!("{}.{}", format_cp(cp, *c), format_cp(cp, *nt)),
        Some(DecCp::InterfaceMethodref(c, nt)) => {
            format!("{}.{}", format_cp(cp, *c), format_cp(cp, *nt))
        }
        Some(DecCp::NameAndType(n, d)) => format!("{}:{}", format_cp(cp, *n), format_cp(cp, *d)),
        _ => format!("#{}", idx),
    }
}

pub fn disassemble_classfile(bytes: &[u8]) -> Result<String, String> {
    let mut r = BinReader::new(bytes);
    let magic = r.u4()?;
    if magic != 0xCAFEBABE {
        return Err(format!("Invalid classfile magic: 0x{:08X}", magic));
    }
    let minor = r.u2()?;
    let major = r.u2()?;
    let cp_count = r.u2()? as usize;

    let mut cp = vec![DecCp::Empty; cp_count];
    let mut idx = 1;
    while idx < cp_count {
        let tag = r.u1()?;
        match tag {
            1 => {
                let len = r.u2()? as usize;
                let s = String::from_utf8_lossy(r.slice(len)?).into_owned();
                cp[idx] = DecCp::Utf8(s);
            }
            3 => cp[idx] = DecCp::Integer(r.u4()? as i32),
            4 => cp[idx] = DecCp::Float(f32::from_bits(r.u4()?)),
            5 => {
                let hi = r.u4()? as u64;
                let lo = r.u4()? as u64;
                cp[idx] = DecCp::Long(((hi << 32) | lo) as i64);
                idx += 1;
            }
            6 => {
                let hi = r.u4()? as u64;
                let lo = r.u4()? as u64;
                cp[idx] = DecCp::Double(f64::from_bits((hi << 32) | lo));
                idx += 1;
            }
            7 => cp[idx] = DecCp::Class(r.u2()?),
            8 => cp[idx] = DecCp::String(r.u2()?),
            9 => cp[idx] = DecCp::Fieldref(r.u2()?, r.u2()?),
            10 => cp[idx] = DecCp::Methodref(r.u2()?, r.u2()?),
            11 => cp[idx] = DecCp::InterfaceMethodref(r.u2()?, r.u2()?),
            12 => cp[idx] = DecCp::NameAndType(r.u2()?, r.u2()?),
            15 => {
                let _ = r.slice(3)?;
                cp[idx] = DecCp::Other;
            }
            16 | 19 | 20 => {
                let _ = r.slice(2)?;
                cp[idx] = DecCp::Other;
            }
            17 | 18 => {
                let _ = r.slice(4)?;
                cp[idx] = DecCp::Other;
            }
            other => return Err(format!("Unsupported CP tag {}", other)),
        }
        idx += 1;
    }

    let access_flags = r.u2()?;
    let this_class = format_cp(&cp, r.u2()?);
    let super_class = format_cp(&cp, r.u2()?);
    let iface_count = r.u2()? as usize;
    let mut ifaces = Vec::new();
    for _ in 0..iface_count {
        ifaces.push(format_cp(&cp, r.u2()?));
    }

    let mut out = String::new();
    writeln!(out, "Class: {}", this_class).unwrap();
    writeln!(out, "  Super: {}", super_class).unwrap();
    writeln!(
        out,
        "  Version: {}.{} (Java {})",
        major,
        minor,
        major.saturating_sub(44)
    )
    .unwrap();
    writeln!(out, "  Flags: 0x{:04X}", access_flags).unwrap();
    if !ifaces.is_empty() {
        writeln!(out, "  Interfaces: {}", ifaces.join(", ")).unwrap();
    }

    let field_count = r.u2()? as usize;
    if field_count > 0 {
        writeln!(out, "\nFields ({}):", field_count).unwrap();
        for _ in 0..field_count {
            let fl = r.u2()?;
            let name = format_cp(&cp, r.u2()?);
            let desc = format_cp(&cp, r.u2()?);
            let ac = r.u2()? as usize;
            let mut cv_str = String::new();
            for _ in 0..ac {
                let aname = format_cp(&cp, r.u2()?);
                let alen = r.u4()? as usize;
                let abody = r.slice(alen)?;
                if aname == "ConstantValue" && abody.len() == 2 {
                    let cvi = u16::from_be_bytes([abody[0], abody[1]]);
                    cv_str = format!(" = {}", format_cp(&cp, cvi));
                }
            }
            writeln!(out, "  [0x{:04X}] {}: {}{}", fl, name, desc, cv_str).unwrap();
        }
    }

    let method_count = r.u2()? as usize;
    writeln!(out, "\nMethods ({}):", method_count).unwrap();
    for _ in 0..method_count {
        let fl = r.u2()?;
        let name = format_cp(&cp, r.u2()?);
        let desc = format_cp(&cp, r.u2()?);
        let ac = r.u2()? as usize;
        writeln!(out, "\n  [0x{:04X}] {}{}", fl, name, desc).unwrap();

        for _ in 0..ac {
            let aname = format_cp(&cp, r.u2()?);
            let alen = r.u4()? as usize;
            let abody = r.slice(alen)?;
            if aname == "Code" {
                let mut cr = BinReader::new(abody);
                let max_stack = cr.u2()?;
                let max_locals = cr.u2()?;
                let code_len = cr.u4()? as usize;
                let code = cr.slice(code_len)?;
                writeln!(
                    out,
                    "    Code: max_stack={}, max_locals={}, length={}",
                    max_stack, max_locals, code_len
                )
                .unwrap();
                disasm_code(code, &cp, &mut out);

                let ex_len = cr.u2()? as usize;
                if ex_len > 0 {
                    writeln!(out, "    Exception table:").unwrap();
                    for _ in 0..ex_len {
                        let s = cr.u2()?;
                        let e = cr.u2()?;
                        let h = cr.u2()?;
                        let ct = cr.u2()?;
                        let ct_name = if ct == 0 {
                            "any".to_string()
                        } else {
                            format_cp(&cp, ct)
                        };
                        writeln!(
                            out,
                            "      from={} to={} target={} type={}",
                            s, e, h, ct_name
                        )
                        .unwrap();
                    }
                }

                let sub_ac = cr.u2()? as usize;
                for _ in 0..sub_ac {
                    let san = format_cp(&cp, cr.u2()?);
                    let sal = cr.u4()? as usize;
                    let sab = cr.slice(sal)?;
                    if san == "StackMapTable" {
                        disasm_stack_map_table(sab, &cp, &mut out)?;
                    }
                }
            }
        }
    }

    // Class attributes
    let class_ac = r.u2()? as usize;
    for _ in 0..class_ac {
        let aname = format_cp(&cp, r.u2()?);
        let alen = r.u4()? as usize;
        let abody = r.slice(alen)?;
        if aname == "SourceFile" && abody.len() == 2 {
            let sfi = u16::from_be_bytes([abody[0], abody[1]]);
            writeln!(out, "\nSourceFile: {}", format_cp(&cp, sfi)).unwrap();
        } else if aname == "InnerClasses" && abody.len() >= 2 {
            let mut ir = BinReader::new(abody);
            let n = ir.u2()? as usize;
            writeln!(out, "\nInnerClasses ({}):", n).unwrap();
            for _ in 0..n {
                let ic = format_cp(&cp, ir.u2()?);
                let oc = format_cp(&cp, ir.u2()?);
                let nm = format_cp(&cp, ir.u2()?);
                let fl = ir.u2()?;
                writeln!(out, "  [0x{:04X}] {} = {} of {}", fl, nm, ic, oc).unwrap();
            }
        }
    }

    if r.pos != bytes.len() {
        return Err(format!(
            "Trailing {} unparsed byte(s) at end of classfile",
            bytes.len() - r.pos
        ));
    }

    Ok(out)
}

fn disasm_stack_map_table(body: &[u8], cp: &[DecCp], out: &mut String) -> Result<(), String> {
    let mut r = BinReader::new(body);
    let n = r.u2()? as usize;
    writeln!(out, "    StackMapTable: ({} frames)", n).unwrap();
    let mut pc: i32 = -1;
    for _ in 0..n {
        let tag = r.u1()?;
        if tag == 255 {
            let delta = r.u2()? as i32;
            pc = if pc < 0 { delta } else { pc + delta + 1 };
            let n_loc = r.u2()? as usize;
            let mut locs = Vec::with_capacity(n_loc);
            for _ in 0..n_loc {
                locs.push(read_vtype(&mut r, cp)?);
            }
            let n_stk = r.u2()? as usize;
            let mut stks = Vec::with_capacity(n_stk);
            for _ in 0..n_stk {
                stks.push(read_vtype(&mut r, cp)?);
            }
            writeln!(
                out,
                "      pc={}: full_frame locals=[{}] stack=[{}]",
                pc,
                locs.join(", "),
                stks.join(", ")
            )
            .unwrap();
        } else {
            writeln!(out, "      frame_type={}", tag).unwrap();
            break;
        }
    }
    Ok(())
}

fn read_vtype(r: &mut BinReader<'_>, cp: &[DecCp]) -> Result<String, String> {
    Ok(match r.u1()? {
        0 => "Top".to_string(),
        1 => "Int".to_string(),
        2 => "Float".to_string(),
        3 => "Double".to_string(),
        4 => "Long".to_string(),
        5 => "Null".to_string(),
        6 => "UninitializedThis".to_string(),
        7 => format!("Object({})", format_cp(cp, r.u2()?)),
        8 => format!("Uninitialized(pc={})", r.u2()?),
        t => format!("Unknown({})", t),
    })
}

fn disasm_code(code: &[u8], cp: &[DecCp], out: &mut String) {
    use opcodes::*;
    let mut pc = 0usize;
    while pc < code.len() {
        let op = code[pc];
        let name = mnemonic(op);
        match op {
            BIPUSH => {
                let v = code[pc + 1] as i8;
                writeln!(out, "      {:4}: {} {}", pc, name, v).unwrap();
                pc += 2;
            }
            SIPUSH => {
                let v = i16::from_be_bytes([code[pc + 1], code[pc + 2]]);
                writeln!(out, "      {:4}: {} {}", pc, name, v).unwrap();
                pc += 3;
            }
            LDC => {
                let idx = code[pc + 1] as u16;
                writeln!(out, "      {:4}: {} #{} // {}", pc, name, idx, format_cp(cp, idx)).unwrap();
                pc += 2;
            }
            LDC_W | LDC2_W | GETSTATIC | PUTSTATIC | GETFIELD | PUTFIELD | INVOKEVIRTUAL
            | INVOKESPECIAL | INVOKESTATIC | NEW | ANEWARRAY | CHECKCAST | INSTANCEOF => {
                let idx = u16::from_be_bytes([code[pc + 1], code[pc + 2]]);
                writeln!(out, "      {:4}: {} #{} // {}", pc, name, idx, format_cp(cp, idx)).unwrap();
                pc += 3;
            }
            INVOKEINTERFACE => {
                let idx = u16::from_be_bytes([code[pc + 1], code[pc + 2]]);
                let count = code[pc + 3];
                writeln!(
                    out,
                    "      {:4}: {} #{}, {} // {}",
                    pc,
                    name,
                    idx,
                    count,
                    format_cp(cp, idx)
                )
                .unwrap();
                pc += 5;
            }
            ILOAD | LLOAD | FLOAD | DLOAD | ALOAD | ISTORE | LSTORE | FSTORE | DSTORE | ASTORE => {
                let slot = code[pc + 1];
                writeln!(out, "      {:4}: {} {}", pc, name, slot).unwrap();
                pc += 2;
            }
            NEWARRAY => {
                let atype = code[pc + 1];
                writeln!(out, "      {:4}: {} {}", pc, name, atype).unwrap();
                pc += 2;
            }
            IFEQ | IFNE | IFLT | IFGE | IFGT | IFLE | IF_ICMPEQ | IF_ICMPNE | IF_ICMPLT
            | IF_ICMPGE | IF_ICMPGT | IF_ICMPLE | IF_ACMPEQ | IF_ACMPNE | GOTO | IFNULL
            | IFNONNULL => {
                let off = i16::from_be_bytes([code[pc + 1], code[pc + 2]]);
                let target = (pc as i32) + (off as i32);
                writeln!(out, "      {:4}: {} {}", pc, name, target).unwrap();
                pc += 3;
            }
            GOTO_W => {
                let off = i32::from_be_bytes([code[pc + 1], code[pc + 2], code[pc + 3], code[pc + 4]]);
                let target = (pc as i32) + off;
                writeln!(out, "      {:4}: {} {}", pc, name, target).unwrap();
                pc += 5;
            }
            WIDE => {
                let sub = code[pc + 1];
                let slot = u16::from_be_bytes([code[pc + 2], code[pc + 3]]);
                writeln!(out, "      {:4}: wide {} {}", pc, mnemonic(sub), slot).unwrap();
                pc += 4;
            }
            _ => {
                writeln!(out, "      {:4}: {}", pc, name).unwrap();
                pc += 1;
            }
        }
    }
}
