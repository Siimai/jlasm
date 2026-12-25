use crate::ast::Type;
use crate::classfile::cp::ConstantPool;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerificationType {
    Top,
    Integer,
    Float,
    Double,
    Long,
    Null,
    Object(u16),
}

impl VerificationType {
    pub fn from_jlasm_type(ty: &Type, cp: &mut ConstantPool) -> Self {
        match ty {
            Type::I32 | Type::Bool | Type::Byte | Type::Char => VerificationType::Integer,
            Type::F32 => VerificationType::Float,
            Type::F64 => VerificationType::Double,
            Type::I64 => VerificationType::Long,
            Type::Str => VerificationType::Object(cp.class("java/lang/String")),
            Type::Obj => VerificationType::Object(cp.class("java/lang/Object")),
            Type::Ref(name) => VerificationType::Object(cp.class(name)),
            Type::Arr(_) => VerificationType::Object(cp.class(&ty.descriptor())),
            Type::Void => VerificationType::Top,
        }
    }

    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            VerificationType::Top => out.push(0),
            VerificationType::Integer => out.push(1),
            VerificationType::Float => out.push(2),
            VerificationType::Double => out.push(3),
            VerificationType::Long => out.push(4),
            VerificationType::Null => out.push(5),
            VerificationType::Object(cp_idx) => {
                out.push(7);
                out.extend_from_slice(&cp_idx.to_be_bytes());
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct StackMapFrame {
    pub pc: u16,
    pub stack: Vec<VerificationType>,
}

/// Build the raw bytes of a JVM `StackMapTable` attribute payload (excluding the
/// 6-byte attribute_name_index + attribute_length header).
///
/// Thanks to JLASM's zero-init prologue and empty-stack invariant:
/// - Every local register has a fixed, initialized `VerificationType` at every PC after the prologue.
/// - Normal branch targets have `stack = []`.
/// - `CATCH` handler targets have `stack = [Object(ExType)]`.
pub fn build_stack_map_table(
    locals: &[VerificationType],
    targets: &BTreeMap<u16, Option<u16>>, // pc -> Option<catch_ex_class_cp_idx>
) -> Option<Vec<u8>> {
    // Every branch target (including pc == 0 when a 0-REG proc branches back to pc 0)
    // and every exception handler target gets an explicit full_frame entry.
    let frames: Vec<StackMapFrame> = targets
        .iter()
        .map(|(&pc, ex_opt)| StackMapFrame {
            pc,
            stack: match ex_opt {
                Some(ex_cp) => vec![VerificationType::Object(*ex_cp)],
                None => Vec::new(),
            },
        })
        .collect();

    if frames.is_empty() {
        return None;
    }

    let mut out = Vec::new();
    out.extend_from_slice(&(frames.len() as u16).to_be_bytes());

    let mut prev_pc: Option<u16> = None;
    for frame in &frames {
        let offset_delta = match prev_pc {
            None => frame.pc,
            Some(prev) => frame.pc - prev - 1,
        };
        // full_frame (tag 255)
        out.push(255);
        out.extend_from_slice(&offset_delta.to_be_bytes());
        out.extend_from_slice(&(locals.len() as u16).to_be_bytes());
        for loc in locals {
            loc.encode(&mut out);
        }
        out.extend_from_slice(&(frame.stack.len() as u16).to_be_bytes());
        for st in &frame.stack {
            st.encode(&mut out);
        }
        prev_pc = Some(frame.pc);
    }

    Some(out)
}
