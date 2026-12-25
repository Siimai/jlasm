use crate::ast::{BinOp, Cond, Literal, Type};
use crate::classfile::cp::ConstantPool;
use crate::classfile::opcodes::*;
use crate::classfile::stackmap::{build_stack_map_table, VerificationType};
use crate::classfile::{
    ClassFileBuilder, ExceptionEntry, FieldDef, InnerClassEntry, LineNumberEntry, MethodDef,
};
use crate::diag::Diagnostic;
use crate::sema::{CheckedDSect, CheckedInstr, CheckedModule, CheckedProc, RegSlot};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct EmittedClass {
    pub internal_name: String,
    pub bytes: Vec<u8>,
}

pub fn emit_module(
    module: &CheckedModule,
    major_version: u16,
    source_file: Option<&str>,
) -> Result<Vec<EmittedClass>, Diagnostic> {
    let mut classes = Vec::with_capacity(1 + module.dsects.len());

    // 1. Emit main MODULE class
    let mut cf = ClassFileBuilder::new(
        module.internal_name.clone(),
        ACC_PUBLIC | ACC_FINAL | ACC_SUPER,
        major_version,
    );
    if let Some(sf) = source_file {
        cf.source_file = Some(sf.to_string());
    }

    // InnerClasses metadata for DSECTs
    for d in &module.dsects {
        cf.inner_classes.push(InnerClassEntry {
            inner_class: d.internal_name.clone(),
            outer_class: module.internal_name.clone(),
            inner_name: d.simple_name.clone(),
            access_flags: ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
        });
    }

    // Module-level DC constants
    for c in &module.constants {
        let cv = encode_const_value(&c.value, &c.ty, &mut cf.cp);
        cf.fields.push(FieldDef {
            access_flags: ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            name: c.name.clone(),
            descriptor: c.ty.descriptor(),
            constant_value_cp: cv,
        });
    }

    // Procedures -> public static methods
    for proc in &module.procs {
        let m = emit_proc(proc, &mut cf.cp)?;
        cf.methods.push(m);
    }

    classes.push(EmittedClass {
        internal_name: module.internal_name.clone(),
        bytes: cf.encode(),
    });

    // 2. Emit each DSECT class
    for d in &module.dsects {
        classes.push(emit_dsect(d, &module.internal_name, major_version, source_file));
    }

    Ok(classes)
}

fn emit_dsect(
    d: &CheckedDSect,
    outer_internal: &str,
    major_version: u16,
    source_file: Option<&str>,
) -> EmittedClass {
    let mut cf = ClassFileBuilder::new(
        d.internal_name.clone(),
        ACC_PUBLIC | ACC_FINAL | ACC_SUPER,
        major_version,
    );
    if let Some(sf) = source_file {
        cf.source_file = Some(sf.to_string());
    }
    cf.inner_classes.push(InnerClassEntry {
        inner_class: d.internal_name.clone(),
        outer_class: outer_internal.to_string(),
        inner_name: d.simple_name.clone(),
        access_flags: ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
    });

    // Instance fields (DS)
    for f in &d.fields {
        cf.fields.push(FieldDef {
            access_flags: ACC_PUBLIC,
            name: f.name.clone(),
            descriptor: f.ty.descriptor(),
            constant_value_cp: None,
        });
    }

    // Static final constants (DC)
    for c in &d.constants {
        let cv = encode_const_value(&c.value, &c.ty, &mut cf.cp);
        cf.fields.push(FieldDef {
            access_flags: ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            name: c.name.clone(),
            descriptor: c.ty.descriptor(),
            constant_value_cp: cv,
        });
    }

    // Auto-generated default constructor: public <init>()V { super(); }
    let obj_init = cf.cp.methodref("java/lang/Object", "<init>", "()V");
    let mut init_code = Vec::with_capacity(5);
    init_code.push(ALOAD_0);
    init_code.push(INVOKESPECIAL);
    init_code.extend_from_slice(&obj_init.to_be_bytes());
    init_code.push(RETURN);

    cf.methods.push(MethodDef {
        access_flags: ACC_PUBLIC,
        name: "<init>".to_string(),
        descriptor: "()V".to_string(),
        max_stack: 1,
        max_locals: 1,
        code: init_code,
        exceptions: Vec::new(),
        stack_map_table: None,
        line_numbers: Vec::new(),
    });

    EmittedClass {
        internal_name: d.internal_name.clone(),
        bytes: cf.encode(),
    }
}

fn encode_const_value(lit: &Literal, ty: &Type, cp: &mut ConstantPool) -> Option<u16> {
    match (lit, ty) {
        (Literal::Int(v), Type::I32 | Type::Byte | Type::Char) => Some(cp.integer(*v)),
        (Literal::Char(c), Type::Char) => Some(cp.integer(*c as i32)),
        (Literal::Bool(b), Type::Bool) => Some(cp.integer(if *b { 1 } else { 0 })),
        (Literal::Long(v), Type::I64) => Some(cp.long(*v)),
        (Literal::Float(v), Type::F32) => Some(cp.float(*v)),
        (Literal::Double(v), Type::F64) => Some(cp.double(*v)),
        (Literal::Str(s), Type::Str | Type::Obj) => Some(cp.string(s)),
        _ => None,
    }
}

/// Detect `NEW Rd, Class` instructions that are followed in the same basic block
/// by `INIT Rd, (...)` before `Rd` is otherwise read or written.
fn find_deferred_news(proc: &CheckedProc) -> HashSet<usize> {
    let mut deferred = HashSet::new();
    for (i, stmt) in proc.stmts.iter().enumerate() {
        let new_slot = match &stmt.instr {
            Some(CheckedInstr::New { dst, .. }) => dst.slot,
            _ => continue,
        };
        for later in &proc.stmts[i + 1..] {
            if later.label.is_some() {
                break;
            }
            match &later.instr {
                None => {}
                Some(CheckedInstr::Init { obj, args, .. }) => {
                    if args.iter().any(|a| a.slot == new_slot) {
                        break;
                    }
                    if obj.slot == new_slot {
                        deferred.insert(i);
                    }
                    break;
                }
                Some(CheckedInstr::Branch { .. })
                | Some(CheckedInstr::CondBranch { .. })
                | Some(CheckedInstr::NullBranch { .. })
                | Some(CheckedInstr::Ret { .. })
                | Some(CheckedInstr::Throw { .. }) => break,
                Some(other) => {
                    if instr_mentions_slot(other, new_slot) {
                        break;
                    }
                }
            }
        }
    }
    deferred
}

fn instr_mentions_slot(instr: &CheckedInstr, slot: u16) -> bool {
    match instr {
        CheckedInstr::Ldi { dst, .. } => dst.slot == slot,
        CheckedInstr::Mov { dst, src } => dst.slot == slot || src.slot == slot,
        CheckedInstr::New { dst, .. } => dst.slot == slot,
        CheckedInstr::NewArr { dst, len, .. } => dst.slot == slot || len.slot == slot,
        CheckedInstr::GetF { dst, obj, .. } => dst.slot == slot || obj.slot == slot,
        CheckedInstr::SetF { obj, src, .. } => obj.slot == slot || src.slot == slot,
        CheckedInstr::GetS { dst, .. } => dst.slot == slot,
        CheckedInstr::SetS { src, .. } => src.slot == slot,
        CheckedInstr::GetA { dst, arr, idx, .. } => {
            dst.slot == slot || arr.slot == slot || idx.slot == slot
        }
        CheckedInstr::SetA { arr, idx, src, .. } => {
            arr.slot == slot || idx.slot == slot || src.slot == slot
        }
        CheckedInstr::Len { dst, arr } => dst.slot == slot || arr.slot == slot,
        CheckedInstr::BinOp { dst, a, b, .. } => {
            dst.slot == slot || a.slot == slot || b.slot == slot
        }
        CheckedInstr::Neg { dst, src } | CheckedInstr::Cast { dst, src } => {
            dst.slot == slot || src.slot == slot
        }
        CheckedInstr::Is { dst, src, .. } => dst.slot == slot || src.slot == slot,
        CheckedInstr::CallS { dst, args, .. } => {
            dst.as_ref().map_or(false, |d| d.slot == slot) || args.iter().any(|a| a.slot == slot)
        }
        CheckedInstr::CallV { dst, obj, args, .. } | CheckedInstr::CallI { dst, obj, args, .. } => {
            obj.slot == slot
                || dst.as_ref().map_or(false, |d| d.slot == slot)
                || args.iter().any(|a| a.slot == slot)
        }
        CheckedInstr::Catch { dst } => dst.slot == slot,
        CheckedInstr::Throw { src } => src.slot == slot,
        CheckedInstr::Ret { val } => val.as_ref().map_or(false, |v| v.slot == slot),
        CheckedInstr::CondBranch { a, b, .. } => a.slot == slot || b.slot == slot,
        CheckedInstr::NullBranch { reg, .. } => reg.slot == slot,
        CheckedInstr::Init { obj, args, .. } => {
            obj.slot == slot || args.iter().any(|a| a.slot == slot)
        }
        CheckedInstr::Branch { .. } | CheckedInstr::Try { .. } => false,
    }
}

fn emit_proc(proc: &CheckedProc, cp: &mut ConstantPool) -> Result<MethodDef, Diagnostic> {
    let mut code: Vec<u8> = Vec::new();
    let mut max_stack: u16 = 0;
    let bump_stack = |max_s: &mut u16, depth: u16| {
        if depth > *max_s {
            *max_s = depth;
        }
    };

    // 1. Prologue: zero-initialize every non-parameter register slot
    for slot in &proc.slots {
        if slot.is_param {
            continue;
        }
        match &slot.ty {
            Type::I32 | Type::Bool | Type::Byte | Type::Char => {
                code.push(ICONST_0);
                bump_stack(&mut max_stack, 1);
                emit_store(&mut code, &slot.ty, slot.slot);
            }
            Type::I64 => {
                code.push(LCONST_0);
                bump_stack(&mut max_stack, 2);
                emit_store(&mut code, &slot.ty, slot.slot);
            }
            Type::F32 => {
                code.push(FCONST_0);
                bump_stack(&mut max_stack, 1);
                emit_store(&mut code, &slot.ty, slot.slot);
            }
            Type::F64 => {
                code.push(DCONST_0);
                bump_stack(&mut max_stack, 2);
                emit_store(&mut code, &slot.ty, slot.slot);
            }
            ty if ty.is_ref() => {
                code.push(ACONST_NULL);
                bump_stack(&mut max_stack, 1);
                emit_store(&mut code, &slot.ty, slot.slot);
            }
            _ => {}
        }
    }

    let deferred_news = find_deferred_news(proc);
    let mut label_pcs: HashMap<String, u16> = HashMap::new();
    let mut branch_fixups: Vec<(usize, String, usize)> = Vec::new(); // (op_pc, target_label, src_line)
    let mut try_entries: Vec<(String, String, String, String, usize)> = Vec::new();
    let mut post_terminator_pcs: Vec<u16> = Vec::new();
    let mut after_terminator = false;
    let mut line_numbers: Vec<LineNumberEntry> = Vec::new();
    let mut last_recorded_line: Option<usize> = None;

    for (stmt_idx, stmt) in proc.stmts.iter().enumerate() {
        let pc = code.len();
        if pc > u16::MAX as usize {
            return Err(Diagnostic::error(
                stmt.line,
                None,
                None,
                format!("PROC '{}' exceeds maximum JVM bytecode size (65535 bytes)", proc.name),
            ));
        }

        if let Some(lbl) = &stmt.label {
            label_pcs.insert(lbl.clone(), pc as u16);
        }

        let Some(instr) = &stmt.instr else {
            continue;
        };

        let emits_bytecode = !matches!(instr, CheckedInstr::Try { .. })
            && !(matches!(instr, CheckedInstr::New { .. }) && deferred_news.contains(&stmt_idx));
        if emits_bytecode && after_terminator {
            post_terminator_pcs.push(pc as u16);
            after_terminator = false;
        }

        if emits_bytecode && last_recorded_line != Some(stmt.line) {
            if stmt.line <= u16::MAX as usize {
                line_numbers.push(LineNumberEntry {
                    start_pc: pc as u16,
                    line_number: stmt.line as u16,
                });
                last_recorded_line = Some(stmt.line);
            }
        }

        match instr {
            CheckedInstr::Ldi { dst, lit } => {
                let w = emit_literal(&mut code, lit, &dst.ty, cp);
                bump_stack(&mut max_stack, w);
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::Mov { dst, src } => {
                emit_load(&mut code, &src.ty, src.slot);
                bump_stack(&mut max_stack, src.ty.slot_width());
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::New {
                dst,
                class_internal,
            } => {
                if deferred_news.contains(&stmt_idx) {
                    continue;
                }
                let cls_cp = cp.class(class_internal);
                let init_cp = cp.methodref(class_internal, "<init>", "()V");
                code.push(NEW);
                code.extend_from_slice(&cls_cp.to_be_bytes());
                code.push(DUP);
                bump_stack(&mut max_stack, 2);
                code.push(INVOKESPECIAL);
                code.extend_from_slice(&init_cp.to_be_bytes());
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::Init {
                obj,
                owner,
                descriptor,
                args,
            } => {
                let cls_cp = cp.class(owner);
                let init_cp = cp.methodref(owner, "<init>", descriptor);
                code.push(NEW);
                code.extend_from_slice(&cls_cp.to_be_bytes());
                code.push(DUP);
                let mut depth: u16 = 2;
                for a in args {
                    emit_load(&mut code, &a.ty, a.slot);
                    depth += a.ty.slot_width();
                }
                bump_stack(&mut max_stack, depth);
                code.push(INVOKESPECIAL);
                code.extend_from_slice(&init_cp.to_be_bytes());
                emit_store(&mut code, &obj.ty, obj.slot);
            }

            CheckedInstr::NewArr { dst, elem_ty, len } => {
                emit_load(&mut code, &len.ty, len.slot);
                bump_stack(&mut max_stack, 1);
                match elem_ty {
                    Type::Bool => {
                        code.push(NEWARRAY);
                        code.push(T_BOOLEAN);
                    }
                    Type::Char => {
                        code.push(NEWARRAY);
                        code.push(T_CHAR);
                    }
                    Type::F32 => {
                        code.push(NEWARRAY);
                        code.push(T_FLOAT);
                    }
                    Type::F64 => {
                        code.push(NEWARRAY);
                        code.push(T_DOUBLE);
                    }
                    Type::Byte => {
                        code.push(NEWARRAY);
                        code.push(T_BYTE);
                    }
                    Type::I32 => {
                        code.push(NEWARRAY);
                        code.push(T_INT);
                    }
                    Type::I64 => {
                        code.push(NEWARRAY);
                        code.push(T_LONG);
                    }
                    other => {
                        let cls = other.cp_class_name().expect("reference element type");
                        let cls_cp = cp.class(&cls);
                        code.push(ANEWARRAY);
                        code.extend_from_slice(&cls_cp.to_be_bytes());
                    }
                }
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::GetF {
                dst,
                obj,
                owner,
                field,
                field_desc,
            } => {
                let fcp = cp.fieldref(owner, field, field_desc);
                emit_load(&mut code, &obj.ty, obj.slot);
                bump_stack(&mut max_stack, 1.max(dst.ty.slot_width()));
                code.push(GETFIELD);
                code.extend_from_slice(&fcp.to_be_bytes());
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::SetF {
                obj,
                owner,
                field,
                field_desc,
                src,
            } => {
                let fcp = cp.fieldref(owner, field, field_desc);
                emit_load(&mut code, &obj.ty, obj.slot);
                emit_load(&mut code, &src.ty, src.slot);
                bump_stack(&mut max_stack, 1 + src.ty.slot_width());
                code.push(PUTFIELD);
                code.extend_from_slice(&fcp.to_be_bytes());
            }

            CheckedInstr::GetS {
                dst,
                owner,
                field,
                field_desc,
            } => {
                let fcp = cp.fieldref(owner, field, field_desc);
                code.push(GETSTATIC);
                code.extend_from_slice(&fcp.to_be_bytes());
                bump_stack(&mut max_stack, dst.ty.slot_width());
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::SetS {
                owner,
                field,
                field_desc,
                src,
            } => {
                let fcp = cp.fieldref(owner, field, field_desc);
                emit_load(&mut code, &src.ty, src.slot);
                bump_stack(&mut max_stack, src.ty.slot_width());
                code.push(PUTSTATIC);
                code.extend_from_slice(&fcp.to_be_bytes());
            }

            CheckedInstr::GetA {
                dst,
                arr,
                idx,
                elem_ty,
            } => {
                emit_load(&mut code, &arr.ty, arr.slot);
                emit_load(&mut code, &idx.ty, idx.slot);
                bump_stack(&mut max_stack, 2.max(elem_ty.slot_width()));
                code.push(match elem_ty {
                    Type::I32 => IALOAD,
                    Type::I64 => LALOAD,
                    Type::F32 => FALOAD,
                    Type::F64 => DALOAD,
                    Type::Byte | Type::Bool => BALOAD,
                    Type::Char => CALOAD,
                    _ => AALOAD,
                });
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::SetA {
                arr,
                idx,
                src,
                elem_ty,
            } => {
                emit_load(&mut code, &arr.ty, arr.slot);
                emit_load(&mut code, &idx.ty, idx.slot);
                emit_load(&mut code, &src.ty, src.slot);
                bump_stack(&mut max_stack, 2 + src.ty.slot_width());
                code.push(match elem_ty {
                    Type::I32 => IASTORE,
                    Type::I64 => LASTORE,
                    Type::F32 => FASTORE,
                    Type::F64 => DASTORE,
                    Type::Byte | Type::Bool => BASTORE,
                    Type::Char => CASTORE,
                    _ => AASTORE,
                });
            }

            CheckedInstr::Len { dst, arr } => {
                emit_load(&mut code, &arr.ty, arr.slot);
                bump_stack(&mut max_stack, 1);
                code.push(ARRAYLENGTH);
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::BinOp { op, dst, a, b } => {
                emit_load(&mut code, &a.ty, a.slot);
                emit_load(&mut code, &b.ty, b.slot);
                bump_stack(&mut max_stack, a.ty.slot_width() + b.ty.slot_width());
                let jvm_op = match (op, &a.ty) {
                    (BinOp::Add, Type::I32) => IADD,
                    (BinOp::Add, Type::I64) => LADD,
                    (BinOp::Add, Type::F32) => FADD,
                    (BinOp::Add, Type::F64) => DADD,
                    (BinOp::Sub, Type::I32) => ISUB,
                    (BinOp::Sub, Type::I64) => LSUB,
                    (BinOp::Sub, Type::F32) => FSUB,
                    (BinOp::Sub, Type::F64) => DSUB,
                    (BinOp::Mul, Type::I32) => IMUL,
                    (BinOp::Mul, Type::I64) => LMUL,
                    (BinOp::Mul, Type::F32) => FMUL,
                    (BinOp::Mul, Type::F64) => DMUL,
                    (BinOp::Div, Type::I32) => IDIV,
                    (BinOp::Div, Type::I64) => LDIV,
                    (BinOp::Div, Type::F32) => FDIV,
                    (BinOp::Div, Type::F64) => DDIV,
                    (BinOp::Rem, Type::I32) => IREM,
                    (BinOp::Rem, Type::I64) => LREM,
                    (BinOp::Rem, Type::F32) => FREM,
                    (BinOp::Rem, Type::F64) => DREM,
                    (BinOp::And, Type::I32 | Type::Bool) => IAND,
                    (BinOp::And, Type::I64) => LAND,
                    (BinOp::Or, Type::I32 | Type::Bool) => IOR,
                    (BinOp::Or, Type::I64) => LOR,
                    (BinOp::Xor, Type::I32 | Type::Bool) => IXOR,
                    (BinOp::Xor, Type::I64) => LXOR,
                    (BinOp::Shl, Type::I32) => ISHL,
                    (BinOp::Shl, Type::I64) => LSHL,
                    (BinOp::Shr, Type::I32) => ISHR,
                    (BinOp::Shr, Type::I64) => LSHR,
                    (BinOp::Ushr, Type::I32) => IUSHR,
                    (BinOp::Ushr, Type::I64) => LUSHR,
                    _ => unreachable!("checked by sema"),
                };
                code.push(jvm_op);
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::Neg { dst, src } => {
                emit_load(&mut code, &src.ty, src.slot);
                bump_stack(&mut max_stack, src.ty.slot_width());
                code.push(match &src.ty {
                    Type::I32 => INEG,
                    Type::I64 => LNEG,
                    Type::F32 => FNEG,
                    Type::F64 => DNEG,
                    _ => unreachable!(),
                });
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::Cast { dst, src } => {
                emit_load(&mut code, &src.ty, src.slot);
                bump_stack(
                    &mut max_stack,
                    src.ty.slot_width().max(dst.ty.slot_width()),
                );
                if src.ty.is_ref() && dst.ty.is_ref() {
                    if let Some(cls) = dst.ty.cp_class_name() {
                        if cls != "java/lang/Object" {
                            let cls_cp = cp.class(&cls);
                            code.push(CHECKCAST);
                            code.extend_from_slice(&cls_cp.to_be_bytes());
                        }
                    }
                } else {
                    emit_primitive_cast(&mut code, &src.ty, &dst.ty);
                }
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::Is {
                dst,
                src,
                target_class,
            } => {
                let cls_cp = cp.class(target_class);
                emit_load(&mut code, &src.ty, src.slot);
                bump_stack(&mut max_stack, 1);
                code.push(INSTANCEOF);
                code.extend_from_slice(&cls_cp.to_be_bytes());
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::Branch { target } => {
                let op_pc = code.len();
                code.push(GOTO);
                code.extend_from_slice(&[0, 0]);
                branch_fixups.push((op_pc, target.clone(), stmt.line));
                after_terminator = true;
            }

            CheckedInstr::CondBranch { cond, a, b, target } => {
                emit_load(&mut code, &a.ty, a.slot);
                emit_load(&mut code, &b.ty, b.slot);
                bump_stack(&mut max_stack, a.ty.slot_width() + b.ty.slot_width());
                if a.ty.is_int_category() {
                    let op = match cond {
                        Cond::Eq => IF_ICMPEQ,
                        Cond::Ne => IF_ICMPNE,
                        Cond::Lt => IF_ICMPLT,
                        Cond::Le => IF_ICMPLE,
                        Cond::Gt => IF_ICMPGT,
                        Cond::Ge => IF_ICMPGE,
                    };
                    let op_pc = code.len();
                    code.push(op);
                    code.extend_from_slice(&[0, 0]);
                    branch_fixups.push((op_pc, target.clone(), stmt.line));
                } else if a.ty.is_ref() {
                    let op = match cond {
                        Cond::Eq => IF_ACMPEQ,
                        Cond::Ne => IF_ACMPNE,
                        _ => unreachable!(),
                    };
                    let op_pc = code.len();
                    code.push(op);
                    code.extend_from_slice(&[0, 0]);
                    branch_fixups.push((op_pc, target.clone(), stmt.line));
                } else {
                    match (&a.ty, cond) {
                        (Type::I64, _) => code.push(LCMP),
                        (Type::F32, Cond::Lt | Cond::Le) => code.push(FCMPG),
                        (Type::F32, _) => code.push(FCMPL),
                        (Type::F64, Cond::Lt | Cond::Le) => code.push(DCMPG),
                        (Type::F64, _) => code.push(DCMPL),
                        _ => unreachable!(),
                    }
                    let op = match cond {
                        Cond::Eq => IFEQ,
                        Cond::Ne => IFNE,
                        Cond::Lt => IFLT,
                        Cond::Le => IFLE,
                        Cond::Gt => IFGT,
                        Cond::Ge => IFGE,
                    };
                    let op_pc = code.len();
                    code.push(op);
                    code.extend_from_slice(&[0, 0]);
                    branch_fixups.push((op_pc, target.clone(), stmt.line));
                }
            }

            CheckedInstr::NullBranch {
                is_null,
                reg,
                target,
            } => {
                emit_load(&mut code, &reg.ty, reg.slot);
                bump_stack(&mut max_stack, 1);
                let op_pc = code.len();
                code.push(if *is_null { IFNULL } else { IFNONNULL });
                code.extend_from_slice(&[0, 0]);
                branch_fixups.push((op_pc, target.clone(), stmt.line));
            }

            CheckedInstr::CallS {
                dst,
                owner,
                method,
                descriptor,
                ret_ty,
                args,
            } => {
                let mut depth: u16 = 0;
                for a in args {
                    emit_load(&mut code, &a.ty, a.slot);
                    depth += a.ty.slot_width();
                }
                bump_stack(&mut max_stack, depth.max(ret_ty.slot_width()));
                let mcp = cp.methodref(owner, method, descriptor);
                code.push(INVOKESTATIC);
                code.extend_from_slice(&mcp.to_be_bytes());
                emit_call_result(&mut code, dst, ret_ty);
            }

            CheckedInstr::CallV {
                dst,
                obj,
                owner,
                method,
                descriptor,
                ret_ty,
                args,
            } => {
                emit_load(&mut code, &obj.ty, obj.slot);
                let mut depth: u16 = 1;
                for a in args {
                    emit_load(&mut code, &a.ty, a.slot);
                    depth += a.ty.slot_width();
                }
                bump_stack(&mut max_stack, depth.max(ret_ty.slot_width()));
                let mcp = cp.methodref(owner, method, descriptor);
                code.push(INVOKEVIRTUAL);
                code.extend_from_slice(&mcp.to_be_bytes());
                emit_call_result(&mut code, dst, ret_ty);
            }

            CheckedInstr::CallI {
                dst,
                obj,
                owner,
                method,
                descriptor,
                ret_ty,
                args,
            } => {
                emit_load(&mut code, &obj.ty, obj.slot);
                let mut depth: u16 = 1;
                for a in args {
                    emit_load(&mut code, &a.ty, a.slot);
                    depth += a.ty.slot_width();
                }
                bump_stack(&mut max_stack, depth.max(ret_ty.slot_width()));
                let imcp = cp.interface_methodref(owner, method, descriptor);
                code.push(INVOKEINTERFACE);
                code.extend_from_slice(&imcp.to_be_bytes());
                code.push(depth as u8);
                code.push(0);
                emit_call_result(&mut code, dst, ret_ty);
            }

            CheckedInstr::Ret { val } => {
                match val {
                    None => code.push(RETURN),
                    Some(r) => {
                        emit_load(&mut code, &r.ty, r.slot);
                        bump_stack(&mut max_stack, r.ty.slot_width());
                        code.push(match &r.ty {
                            Type::I32 | Type::Bool | Type::Byte | Type::Char => IRETURN,
                            Type::I64 => LRETURN,
                            Type::F32 => FRETURN,
                            Type::F64 => DRETURN,
                            _ => ARETURN,
                        });
                    }
                }
                after_terminator = true;
            }

            CheckedInstr::Try {
                start_label,
                end_label,
                ex_class,
                handler_label,
            } => {
                try_entries.push((
                    start_label.clone(),
                    end_label.clone(),
                    ex_class.clone(),
                    handler_label.clone(),
                    stmt.line,
                ));
            }

            CheckedInstr::Catch { dst } => {
                bump_stack(&mut max_stack, 1);
                emit_store(&mut code, &dst.ty, dst.slot);
            }

            CheckedInstr::Throw { src } => {
                emit_load(&mut code, &src.ty, src.slot);
                bump_stack(&mut max_stack, 1);
                code.push(ATHROW);
                after_terminator = true;
            }
        }
    }

    // Patch all branch offsets and collect StackMapTable targets
    let mut frame_targets: BTreeMap<u16, Option<u16>> = BTreeMap::new();
    for pc in post_terminator_pcs {
        frame_targets.entry(pc).or_insert(None);
    }
    for (op_pc, target_lbl, line) in branch_fixups {
        let target_pc = *label_pcs.get(&target_lbl).ok_or_else(|| {
            Diagnostic::error(
                line,
                None,
                None,
                format!("Unresolved branch target label '{}'", target_lbl),
            )
        })?;
        let rel = (target_pc as i32) - (op_pc as i32);
        if rel < i16::MIN as i32 || rel > i16::MAX as i32 {
            return Err(Diagnostic::error(
                line,
                None,
                None,
                format!("Branch offset {} to '{}' exceeds 16-bit signed range", rel, target_lbl),
            ));
        }
        let bytes = (rel as i16).to_be_bytes();
        code[op_pc + 1] = bytes[0];
        code[op_pc + 2] = bytes[1];
        frame_targets.entry(target_pc).or_insert(None);
    }

    // Build JVM exception table and register catch handler frames
    let mut exceptions = Vec::with_capacity(try_entries.len());
    for (start_lbl, end_lbl, ex_class, handler_lbl, line) in try_entries {
        let start_pc = *label_pcs.get(&start_lbl).ok_or_else(|| {
            Diagnostic::error(line, None, None, format!("Unresolved TRY start label '{}'", start_lbl))
        })?;
        let end_pc = *label_pcs.get(&end_lbl).ok_or_else(|| {
            Diagnostic::error(line, None, None, format!("Unresolved TRY end label '{}'", end_lbl))
        })?;
        let handler_pc = *label_pcs.get(&handler_lbl).ok_or_else(|| {
            Diagnostic::error(line, None, None, format!("Unresolved TRY handler label '{}'", handler_lbl))
        })?;
        if start_pc >= end_pc {
            return Err(Diagnostic::error(
                line,
                None,
                None,
                format!(
                    "Invalid TRY range: start label '{}' (pc={}) must precede end label '{}' (pc={})",
                    start_lbl, start_pc, end_lbl, end_pc
                ),
            ));
        }
        let ex_cp = cp.class(&ex_class);
        exceptions.push(ExceptionEntry {
            start_pc,
            end_pc,
            handler_pc,
            catch_type_cp: ex_cp,
        });
        frame_targets.insert(handler_pc, Some(ex_cp));
    }

    // Deterministic StackMapTable
    let local_vtypes: Vec<VerificationType> = proc
        .slots
        .iter()
        .map(|s| VerificationType::from_jlasm_type(&s.ty, cp))
        .collect();
    let stack_map_table = build_stack_map_table(&local_vtypes, &frame_targets);

    Ok(MethodDef {
        access_flags: ACC_PUBLIC | ACC_STATIC,
        name: proc.name.clone(),
        descriptor: proc.descriptor.clone(),
        max_stack,
        max_locals: proc.max_locals,
        code,
        exceptions,
        stack_map_table,
        line_numbers,
    })
}

fn emit_call_result(code: &mut Vec<u8>, dst: &Option<RegSlot>, ret_ty: &Type) {
    match dst {
        Some(d) => emit_store(code, &d.ty, d.slot),
        None => match ret_ty.slot_width() {
            0 => {}
            1 => code.push(POP),
            2 => code.push(POP2),
            _ => unreachable!(),
        },
    }
}

fn emit_literal(code: &mut Vec<u8>, lit: &Literal, ty: &Type, cp: &mut ConstantPool) -> u16 {
    match (lit, ty) {
        (Literal::Int(v), _) => {
            emit_int_const(code, *v, cp);
            1
        }
        (Literal::Char(c), _) => {
            emit_int_const(code, *c as i32, cp);
            1
        }
        (Literal::Bool(b), _) => {
            code.push(if *b { ICONST_1 } else { ICONST_0 });
            1
        }
        (Literal::Long(v), _) => {
            match *v {
                0 => code.push(LCONST_0),
                1 => code.push(LCONST_1),
                other => {
                    let idx = cp.long(other);
                    code.push(LDC2_W);
                    code.extend_from_slice(&idx.to_be_bytes());
                }
            }
            2
        }
        (Literal::Float(v), _) => {
            if v.to_bits() == 0.0f32.to_bits() {
                code.push(FCONST_0);
            } else if v.to_bits() == 1.0f32.to_bits() {
                code.push(FCONST_1);
            } else if v.to_bits() == 2.0f32.to_bits() {
                code.push(FCONST_2);
            } else {
                let idx = cp.float(*v);
                emit_ldc(code, idx);
            }
            1
        }
        (Literal::Double(v), _) => {
            if v.to_bits() == 0.0f64.to_bits() {
                code.push(DCONST_0);
            } else if v.to_bits() == 1.0f64.to_bits() {
                code.push(DCONST_1);
            } else {
                let idx = cp.double(*v);
                code.push(LDC2_W);
                code.extend_from_slice(&idx.to_be_bytes());
            }
            2
        }
        (Literal::Str(s), _) => {
            let idx = cp.string(s);
            emit_ldc(code, idx);
            1
        }
        (Literal::Null, _) => {
            code.push(ACONST_NULL);
            1
        }
    }
}

fn emit_int_const(code: &mut Vec<u8>, v: i32, cp: &mut ConstantPool) {
    match v {
        -1 => code.push(ICONST_M1),
        0 => code.push(ICONST_0),
        1 => code.push(ICONST_1),
        2 => code.push(ICONST_2),
        3 => code.push(ICONST_3),
        4 => code.push(ICONST_4),
        5 => code.push(ICONST_5),
        -128..=127 => {
            code.push(BIPUSH);
            code.push(v as i8 as u8);
        }
        -32768..=32767 => {
            code.push(SIPUSH);
            code.extend_from_slice(&(v as i16).to_be_bytes());
        }
        other => {
            let idx = cp.integer(other);
            emit_ldc(code, idx);
        }
    }
}

fn emit_ldc(code: &mut Vec<u8>, cp_idx: u16) {
    if cp_idx <= 255 {
        code.push(LDC);
        code.push(cp_idx as u8);
    } else {
        code.push(LDC_W);
        code.extend_from_slice(&cp_idx.to_be_bytes());
    }
}

fn emit_load(code: &mut Vec<u8>, ty: &Type, slot: u16) {
    let (short_base, wide_op) = match ty {
        Type::I32 | Type::Bool | Type::Byte | Type::Char => (ILOAD_0, ILOAD),
        Type::I64 => (LLOAD_0, LLOAD),
        Type::F32 => (FLOAD_0, FLOAD),
        Type::F64 => (DLOAD_0, DLOAD),
        _ => (ALOAD_0, ALOAD),
    };
    if slot <= 3 {
        code.push(short_base + slot as u8);
    } else if slot <= 255 {
        code.push(wide_op);
        code.push(slot as u8);
    } else {
        code.push(WIDE);
        code.push(wide_op);
        code.extend_from_slice(&slot.to_be_bytes());
    }
}

fn emit_store(code: &mut Vec<u8>, ty: &Type, slot: u16) {
    let (short_base, wide_op) = match ty {
        Type::I32 | Type::Bool | Type::Byte | Type::Char => (ISTORE_0, ISTORE),
        Type::I64 => (LSTORE_0, LSTORE),
        Type::F32 => (FSTORE_0, FSTORE),
        Type::F64 => (DSTORE_0, DSTORE),
        _ => (ASTORE_0, ASTORE),
    };
    if slot <= 3 {
        code.push(short_base + slot as u8);
    } else if slot <= 255 {
        code.push(wide_op);
        code.push(slot as u8);
    } else {
        code.push(WIDE);
        code.push(wide_op);
        code.extend_from_slice(&slot.to_be_bytes());
    }
}

fn emit_primitive_cast(code: &mut Vec<u8>, src: &Type, dst: &Type) {
    if src == dst {
        return;
    }
    match (src, dst) {
        (Type::I32 | Type::Byte | Type::Char | Type::Bool, Type::I64) => code.push(I2L),
        (Type::I32 | Type::Byte | Type::Char | Type::Bool, Type::F32) => code.push(I2F),
        (Type::I32 | Type::Byte | Type::Char | Type::Bool, Type::F64) => code.push(I2D),
        (Type::I32 | Type::Char | Type::Bool, Type::Byte) => code.push(I2B),
        (Type::I32 | Type::Byte | Type::Bool, Type::Char) => code.push(I2C),
        (Type::Byte | Type::Char | Type::Bool, Type::I32) => {}
        (Type::I32 | Type::Byte | Type::Char, Type::Bool) => {
            code.push(ICONST_1);
            code.push(IAND);
        }
        (Type::I64, Type::I32) => code.push(L2I),
        (Type::I64, Type::Byte) => {
            code.push(L2I);
            code.push(I2B);
        }
        (Type::I64, Type::Char) => {
            code.push(L2I);
            code.push(I2C);
        }
        (Type::I64, Type::Bool) => {
            code.push(L2I);
            code.push(ICONST_1);
            code.push(IAND);
        }
        (Type::I64, Type::F32) => code.push(L2F),
        (Type::I64, Type::F64) => code.push(L2D),
        (Type::F32, Type::I32) => code.push(F2I),
        (Type::F32, Type::Byte) => {
            code.push(F2I);
            code.push(I2B);
        }
        (Type::F32, Type::Char) => {
            code.push(F2I);
            code.push(I2C);
        }
        (Type::F32, Type::Bool) => {
            code.push(F2I);
            code.push(ICONST_1);
            code.push(IAND);
        }
        (Type::F32, Type::I64) => code.push(F2L),
        (Type::F32, Type::F64) => code.push(F2D),
        (Type::F64, Type::I32) => code.push(D2I),
        (Type::F64, Type::Byte) => {
            code.push(D2I);
            code.push(I2B);
        }
        (Type::F64, Type::Char) => {
            code.push(D2I);
            code.push(I2C);
        }
        (Type::F64, Type::Bool) => {
            code.push(D2I);
            code.push(ICONST_1);
            code.push(IAND);
        }
        (Type::F64, Type::I64) => code.push(D2L),
        (Type::F64, Type::F32) => code.push(D2F),
        _ => {}
    }
}
