use crate::ast::*;
use crate::classpath::Classpath;
use crate::diag::Diagnostic;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct CheckedModule {
    pub fqname: String,
    pub internal_name: String,
    pub constants: Vec<CheckedConst>,
    pub dsects: Vec<CheckedDSect>,
    pub procs: Vec<CheckedProc>,
}

#[derive(Debug, Clone)]
pub struct CheckedConst {
    pub name: String,
    pub ty: Type,
    pub value: Literal,
}

#[derive(Debug, Clone)]
pub struct CheckedField {
    pub name: String,
    pub ty: Type,
}

#[derive(Debug, Clone)]
pub struct CheckedDSect {
    pub simple_name: String,
    pub internal_name: String,
    pub fields: Vec<CheckedField>,
    pub constants: Vec<CheckedConst>,
}

#[derive(Debug, Clone)]
pub struct RegSlot {
    pub name: String,
    pub slot: u16,
    pub ty: Type,
    pub is_param: bool,
}

#[derive(Debug, Clone)]
pub struct CheckedProc {
    pub name: String,
    pub params: Vec<Type>,
    pub ret_type: Type,
    pub descriptor: String,
    /// Ordered by ascending local slot index (params first, then declared REGs, then auto-typed `_` temps).
    pub slots: Vec<RegSlot>,
    pub max_locals: u16,
    pub stmts: Vec<CheckedStmt>,
}

#[derive(Debug, Clone)]
pub struct CheckedStmt {
    pub label: Option<String>,
    pub instr: Option<CheckedInstr>,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub enum CheckedInstr {
    Ldi {
        dst: RegSlot,
        lit: Literal,
    },
    Mov {
        dst: RegSlot,
        src: RegSlot,
    },
    New {
        dst: RegSlot,
        class_internal: String,
    },
    NewArr {
        dst: RegSlot,
        elem_ty: Type,
        len: RegSlot,
    },
    GetF {
        dst: RegSlot,
        obj: RegSlot,
        owner: String,
        field: String,
        field_desc: String,
    },
    SetF {
        obj: RegSlot,
        owner: String,
        field: String,
        field_desc: String,
        src: RegSlot,
    },
    GetS {
        dst: RegSlot,
        owner: String,
        field: String,
        field_desc: String,
    },
    SetS {
        owner: String,
        field: String,
        field_desc: String,
        src: RegSlot,
    },
    GetA {
        dst: RegSlot,
        arr: RegSlot,
        idx: RegSlot,
        elem_ty: Type,
    },
    SetA {
        arr: RegSlot,
        idx: RegSlot,
        src: RegSlot,
        elem_ty: Type,
    },
    Len {
        dst: RegSlot,
        arr: RegSlot,
    },
    BinOp {
        op: BinOp,
        dst: RegSlot,
        a: RegSlot,
        b: RegSlot,
    },
    Neg {
        dst: RegSlot,
        src: RegSlot,
    },
    Cast {
        dst: RegSlot,
        src: RegSlot,
    },
    Is {
        dst: RegSlot,
        src: RegSlot,
        target_class: String,
    },
    Branch {
        target: String,
    },
    CondBranch {
        cond: Cond,
        a: RegSlot,
        b: RegSlot,
        target: String,
    },
    NullBranch {
        is_null: bool,
        reg: RegSlot,
        target: String,
    },
    CallS {
        dst: Option<RegSlot>,
        owner: String,
        method: String,
        descriptor: String,
        ret_ty: Type,
        args: Vec<RegSlot>,
    },
    CallV {
        dst: Option<RegSlot>,
        obj: RegSlot,
        owner: String,
        method: String,
        descriptor: String,
        ret_ty: Type,
        args: Vec<RegSlot>,
    },
    CallI {
        dst: Option<RegSlot>,
        obj: RegSlot,
        owner: String,
        method: String,
        descriptor: String,
        ret_ty: Type,
        args: Vec<RegSlot>,
    },
    Init {
        obj: RegSlot,
        owner: String,
        descriptor: String,
        args: Vec<RegSlot>,
    },
    Ret {
        val: Option<RegSlot>,
    },
    Try {
        start_label: String,
        end_label: String,
        ex_class: String,
        handler_label: String,
    },
    Catch {
        dst: RegSlot,
    },
    Throw {
        src: RegSlot,
    },
}

struct ModuleCtx {
    fqname: String,
    internal_name: String,
    imports: HashMap<String, String>,
    dsects: HashMap<String, CheckedDSect>,
    dsect_by_internal: HashMap<String, CheckedDSect>,
    mod_consts: HashMap<String, Type>,
    proc_sigs: HashMap<String, (Vec<Type>, Type, String)>,
}

impl ModuleCtx {
    fn resolve_class_name(&self, raw: &str) -> String {
        if raw == self.fqname || raw == self.internal_name {
            return self.internal_name.clone();
        }
        if let Some(d) = self.dsects.get(raw) {
            return d.internal_name.clone();
        }
        if let Some(fq) = self.imports.get(raw) {
            return fq.replace('.', "/");
        }
        if raw.contains('.') || raw.contains('/') {
            return raw.replace('.', "/");
        }
        // Check common java.lang short names if bare
        match raw {
            "Object" | "String" | "StringBuilder" | "System" | "Math" | "Integer" | "Long"
            | "Double" | "Float" | "Boolean" | "Throwable" | "Exception" | "RuntimeException"
            | "ArithmeticException" | "NullPointerException" | "IllegalArgumentException"
            | "IllegalStateException" | "IndexOutOfBoundsException"
            | "ArrayIndexOutOfBoundsException" | "ClassCastException" | "CharSequence"
            | "Runnable" => format!("java/lang/{}", raw),
            _ => raw.to_string(),
        }
    }

    fn resolve_type(&self, ty: &Type) -> Type {
        match ty {
            Type::Ref(raw) => {
                let internal = self.resolve_class_name(raw);
                match internal.as_str() {
                    "java/lang/String" => Type::Str,
                    "java/lang/Object" => Type::Obj,
                    _ => Type::Ref(internal),
                }
            }
            Type::Arr(elem) => Type::Arr(Box::new(self.resolve_type(elem))),
            other => other.clone(),
        }
    }
}

pub fn check_module(
    module: &Module,
    cp: &mut Classpath,
) -> Result<CheckedModule, Vec<Diagnostic>> {
    let mut errors = Vec::new();
    let internal_name = module.name.replace('.', "/");

    let mut imports = HashMap::new();
    for imp in &module.imports {
        if imports.contains_key(&imp.alias) {
            errors.push(Diagnostic::error(
                imp.span.line,
                Some(imp.span.col),
                None,
                format!("Duplicate IMPORT alias '{}'", imp.alias),
            ));
        } else {
            imports.insert(imp.alias.clone(), imp.fqname.clone());
        }
    }

    // First pass: register all DSECT names so DSECTs can reference each other!
    let mut ctx = ModuleCtx {
        fqname: module.name.clone(),
        internal_name: internal_name.clone(),
        imports,
        dsects: HashMap::new(),
        dsect_by_internal: HashMap::new(),
        mod_consts: HashMap::new(),
        proc_sigs: HashMap::new(),
    };

    for d in &module.dsects {
        let d_internal = format!("{}${}", internal_name, d.name);
        if ctx.dsects.contains_key(&d.name) {
            errors.push(Diagnostic::error(
                d.span.line,
                Some(d.span.col),
                None,
                format!("Duplicate DSECT '{}'", d.name),
            ));
        } else {
            ctx.dsects.insert(
                d.name.clone(),
                CheckedDSect {
                    simple_name: d.name.clone(),
                    internal_name: d_internal,
                    fields: Vec::new(),
                    constants: Vec::new(),
                },
            );
        }
    }

    // Resolve DSECT fields and constants
    let mut checked_dsects = Vec::new();
    for d in &module.dsects {
        let d_internal = format!("{}${}", internal_name, d.name);
        let mut seen_fields = HashSet::new();
        let mut fields = Vec::new();
        for f in &d.fields {
            if !seen_fields.insert(f.name.clone()) {
                errors.push(Diagnostic::error(
                    f.span.line,
                    Some(f.span.col),
                    Some(f.raw_line.clone()),
                    format!("Duplicate field '{}' in DSECT '{}'", f.name, d.name),
                ));
                continue;
            }
            let rty = ctx.resolve_type(&f.ty);
            if rty == Type::Void {
                errors.push(Diagnostic::error(
                    f.span.line,
                    Some(f.span.col),
                    Some(f.raw_line.clone()),
                    format!("Field '{}' cannot have type VOID", f.name),
                ));
                continue;
            }
            fields.push(CheckedField {
                name: f.name.clone(),
                ty: rty,
            });
        }
        let mut constants = Vec::new();
        for c in &d.constants {
            if !seen_fields.insert(c.name.clone()) {
                errors.push(Diagnostic::error(
                    c.span.line,
                    Some(c.span.col),
                    Some(c.raw_line.clone()),
                    format!("Duplicate constant '{}' in DSECT '{}'", c.name, d.name),
                ));
                continue;
            }
            let rty = ctx.resolve_type(&c.ty);
            if let Err(msg) = check_literal_type(&c.value, &rty) {
                errors.push(Diagnostic::error(
                    c.span.line,
                    Some(c.span.col),
                    Some(c.raw_line.clone()),
                    msg,
                ));
                continue;
            }
            constants.push(CheckedConst {
                name: c.name.clone(),
                ty: rty,
                value: c.value.clone(),
            });
        }
        let cd = CheckedDSect {
            simple_name: d.name.clone(),
            internal_name: d_internal.clone(),
            fields,
            constants,
        };
        ctx.dsects.insert(d.name.clone(), cd.clone());
        ctx.dsect_by_internal.insert(d_internal, cd.clone());
        checked_dsects.push(cd);
    }

    // Module-level DC constants
    let mut checked_consts = Vec::new();
    for c in &module.constants {
        if ctx.mod_consts.contains_key(&c.name) {
            errors.push(Diagnostic::error(
                c.span.line,
                Some(c.span.col),
                Some(c.raw_line.clone()),
                format!("Duplicate module constant '{}'", c.name),
            ));
            continue;
        }
        let rty = ctx.resolve_type(&c.ty);
        if let Err(msg) = check_literal_type(&c.value, &rty) {
            errors.push(Diagnostic::error(
                c.span.line,
                Some(c.span.col),
                Some(c.raw_line.clone()),
                msg,
            ));
            continue;
        }
        ctx.mod_consts.insert(c.name.clone(), rty.clone());
        checked_consts.push(CheckedConst {
            name: c.name.clone(),
            ty: rty,
            value: c.value.clone(),
        });
    }

    // Register local PROC signatures
    for proc in &module.procs {
        let ptypes: Vec<Type> = proc.params.iter().map(|p| ctx.resolve_type(&p.ty)).collect();
        let rtype = ctx.resolve_type(&proc.ret_type);
        let desc = format_method_desc(&ptypes, &rtype);
        if ctx.proc_sigs.contains_key(&proc.name) {
            errors.push(Diagnostic::error(
                proc.span.line,
                Some(proc.span.col),
                None,
                format!("Duplicate PROC '{}'", proc.name),
            ));
        } else {
            ctx.proc_sigs.insert(proc.name.clone(), (ptypes, rtype, desc));
        }
    }

    // Check each PROC
    let mut checked_procs = Vec::new();
    for proc in &module.procs {
        match check_proc(proc, &ctx, cp) {
            Ok(cp_proc) => checked_procs.push(cp_proc),
            Err(mut proc_errs) => errors.append(&mut proc_errs),
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    Ok(CheckedModule {
        fqname: module.name.clone(),
        internal_name,
        constants: checked_consts,
        dsects: checked_dsects,
        procs: checked_procs,
    })
}

fn check_proc(
    proc: &Proc,
    ctx: &ModuleCtx,
    cp: &mut Classpath,
) -> Result<CheckedProc, Vec<Diagnostic>> {
    let mut errors = Vec::new();

    let mut slots: Vec<RegSlot> = Vec::new();
    let mut reg_map: HashMap<String, usize> = HashMap::new(); // name -> index in slots
    let mut next_slot: u16 = 0;

    let mut param_types = Vec::new();
    for p in &proc.params {
        let ty = ctx.resolve_type(&p.ty);
        if ty == Type::Void {
            errors.push(Diagnostic::error(
                p.span.line,
                Some(p.span.col),
                None,
                format!("Parameter '{}' cannot have type VOID", p.name),
            ));
            continue;
        }
        if reg_map.contains_key(&p.name) {
            errors.push(Diagnostic::error(
                p.span.line,
                Some(p.span.col),
                None,
                format!("Duplicate parameter '{}'", p.name),
            ));
            continue;
        }
        let rs = RegSlot {
            name: p.name.clone(),
            slot: next_slot,
            ty: ty.clone(),
            is_param: true,
        };
        next_slot += ty.slot_width();
        reg_map.insert(p.name.clone(), slots.len());
        slots.push(rs);
        param_types.push(ty);
    }

    for r in &proc.regs {
        let ty = ctx.resolve_type(&r.ty);
        if ty == Type::Void {
            errors.push(Diagnostic::error(
                r.span.line,
                Some(r.span.col),
                Some(r.raw_line.clone()),
                format!("Register '{}' cannot have type VOID", r.name),
            ));
            continue;
        }
        if reg_map.contains_key(&r.name) {
            errors.push(Diagnostic::error(
                r.span.line,
                Some(r.span.col),
                Some(r.raw_line.clone()),
                format!("Duplicate register '{}'", r.name),
            ));
            continue;
        }
        let rs = RegSlot {
            name: r.name.clone(),
            slot: next_slot,
            ty: ty.clone(),
            is_param: false,
        };
        next_slot += ty.slot_width();
        reg_map.insert(r.name.clone(), slots.len());
        slots.push(rs);
    }

    // Resolve EQU aliases
    let mut reg_aliases: HashMap<String, String> = HashMap::new();
    let mut const_aliases: HashMap<String, Literal> = HashMap::new();
    for eq in &proc.equs {
        if reg_map.contains_key(&eq.alias)
            || reg_aliases.contains_key(&eq.alias)
            || const_aliases.contains_key(&eq.alias)
        {
            errors.push(Diagnostic::error(
                eq.span.line,
                Some(eq.span.col),
                Some(eq.raw_line.clone()),
                format!("Duplicate EQU alias '{}'", eq.alias),
            ));
            continue;
        }
        match &eq.target {
            EquTarget::Reg(target) => {
                // Resolve through existing alias if chained
                let resolved = reg_aliases.get(target).cloned().unwrap_or_else(|| target.clone());
                if !reg_map.contains_key(&resolved) {
                    errors.push(Diagnostic::error(
                        eq.span.line,
                        Some(eq.span.col),
                        Some(eq.raw_line.clone()),
                        format!("EQU target register '{}' is not declared", target),
                    ));
                } else {
                    reg_aliases.insert(eq.alias.clone(), resolved);
                }
            }
            EquTarget::Lit(lit) => {
                const_aliases.insert(eq.alias.clone(), lit.clone());
            }
        }
    }

    // Collect labels and TRY catch-handler exception types
    let mut labels = HashSet::new();
    let mut catch_handler_types: HashMap<String, String> = HashMap::new();
    for s in &proc.stmts {
        if let Some(lbl) = &s.label {
            if !labels.insert(lbl.clone()) {
                errors.push(Diagnostic::error(
                    s.line,
                    None,
                    Some(s.raw_line.clone()),
                    format!("Duplicate label '{}' in PROC '{}'", lbl, proc.name),
                ));
            }
        }
        if let Some(Instr::Try {
            ex_type,
            handler_label,
            ..
        }) = &s.instr
        {
            let ex_internal = ctx.resolve_class_name(ex_type);
            catch_handler_types.insert(handler_label.clone(), ex_internal);
        }
    }

    let ret_type = ctx.resolve_type(&proc.ret_type);
    let descriptor = format_method_desc(&param_types, &ret_type);

    // Helper closures for register lookup / auto-typed `_` temporary allocation
    let lookup_reg = |name: &str,
                      reg_map: &HashMap<String, usize>,
                      reg_aliases: &HashMap<String, String>,
                      slots: &[RegSlot],
                      line: usize,
                      raw: &str|
     -> Result<RegSlot, Diagnostic> {
        let canonical = reg_aliases.get(name).map(|s| s.as_str()).unwrap_or(name);
        if let Some(&idx) = reg_map.get(canonical) {
            Ok(slots[idx].clone())
        } else {
            Err(Diagnostic::error(
                line,
                None,
                Some(raw.to_string()),
                format!("Undeclared register '{}'", name),
            ))
        }
    };

    let get_or_alloc_dst = |name: &str,
                            inferred_ty: &Type,
                            reg_map: &mut HashMap<String, usize>,
                            reg_aliases: &HashMap<String, String>,
                            slots: &mut Vec<RegSlot>,
                            next_slot: &mut u16,
                            line: usize,
                            raw: &str|
     -> Result<RegSlot, Diagnostic> {
        let canonical = reg_aliases.get(name).map(|s| s.as_str()).unwrap_or(name);
        if let Some(&idx) = reg_map.get(canonical) {
            Ok(slots[idx].clone())
        } else if canonical.starts_with('_') {
            if *inferred_ty == Type::Void {
                return Err(Diagnostic::error(
                    line,
                    None,
                    Some(raw.to_string()),
                    format!("Cannot auto-type temporary register '{}' as VOID", canonical),
                ));
            }
            let rs = RegSlot {
                name: canonical.to_string(),
                slot: *next_slot,
                ty: inferred_ty.clone(),
                is_param: false,
            };
            *next_slot += inferred_ty.slot_width();
            reg_map.insert(canonical.to_string(), slots.len());
            slots.push(rs.clone());
            Ok(rs)
        } else {
            Err(Diagnostic::error(
                line,
                None,
                Some(raw.to_string()),
                format!(
                    "Undeclared register '{}' (declare with REG or prefix macro temporaries with '_')",
                    name
                ),
            ))
        }
    };

    let mut checked_stmts = Vec::with_capacity(proc.stmts.len());
    let mut current_label_ex: Option<String> = None;

    for s in &proc.stmts {
        if let Some(lbl) = &s.label {
            current_label_ex = catch_handler_types.get(lbl).cloned();
        }

        let checked_instr = match &s.instr {
            None => None,
            Some(instr) => {
                let res = check_instr(
                    instr,
                    s.line,
                    &s.raw_line,
                    &ret_type,
                    &labels,
                    &const_aliases,
                    current_label_ex.as_deref(),
                    ctx,
                    cp,
                    &mut reg_map,
                    &reg_aliases,
                    &mut slots,
                    &mut next_slot,
                    &lookup_reg,
                    &get_or_alloc_dst,
                );
                current_label_ex = None;
                match res {
                    Ok(ci) => Some(ci),
                    Err(e) => {
                        errors.push(e);
                        None
                    }
                }
            }
        };

        checked_stmts.push(CheckedStmt {
            label: s.label.clone(),
            instr: checked_instr,
            line: s.line,
        });
    }

    // Check termination on non-VOID procedures
    let last_instr = checked_stmts.iter().rev().find_map(|s| s.instr.as_ref());
    let ends_with_terminator = matches!(
        last_instr,
        Some(CheckedInstr::Ret { .. })
            | Some(CheckedInstr::Throw { .. })
            | Some(CheckedInstr::Branch { .. })
    );
    if !ends_with_terminator {
        if ret_type == Type::Void {
            checked_stmts.push(CheckedStmt {
                label: None,
                instr: Some(CheckedInstr::Ret { val: None }),
                line: proc.span.line,
            });
        } else if errors.is_empty() {
            errors.push(Diagnostic::error(
                proc.span.line,
                None,
                None,
                format!(
                    "PROC '{}' with return type {} must end with RET, THROW, or B",
                    proc.name, ret_type
                ),
            ));
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    Ok(CheckedProc {
        name: proc.name.clone(),
        params: param_types,
        ret_type,
        descriptor,
        slots,
        max_locals: next_slot,
        stmts: checked_stmts,
    })
}

#[allow(clippy::too_many_arguments)]
fn check_instr<F1, F2>(
    instr: &Instr,
    line: usize,
    raw: &str,
    proc_ret_type: &Type,
    labels: &HashSet<String>,
    const_aliases: &HashMap<String, Literal>,
    catch_ex_class: Option<&str>,
    ctx: &ModuleCtx,
    cp: &mut Classpath,
    reg_map: &mut HashMap<String, usize>,
    reg_aliases: &HashMap<String, String>,
    slots: &mut Vec<RegSlot>,
    next_slot: &mut u16,
    lookup_reg: &F1,
    get_or_alloc_dst: &F2,
) -> Result<CheckedInstr, Diagnostic>
where
    F1: Fn(
        &str,
        &HashMap<String, usize>,
        &HashMap<String, String>,
        &[RegSlot],
        usize,
        &str,
    ) -> Result<RegSlot, Diagnostic>,
    F2: Fn(
        &str,
        &Type,
        &mut HashMap<String, usize>,
        &HashMap<String, String>,
        &mut Vec<RegSlot>,
        &mut u16,
        usize,
        &str,
    ) -> Result<RegSlot, Diagnostic>,
{
    let err = |msg: String| Diagnostic::error(line, None, Some(raw.to_string()), msg);

    match instr {
        Instr::Ldi { dst, val } => {
            let lit = match val {
                Immediate::Lit(l) => l.clone(),
                Immediate::ConstAlias(name) => const_aliases.get(name).cloned().ok_or_else(|| {
                    err(format!(
                        "Unknown constant alias '{}' in LDI (define with EQU)",
                        name
                    ))
                })?,
            };
            let inferred = infer_literal_type(&lit);
            let dst_slot = get_or_alloc_dst(
                dst,
                &inferred,
                reg_map,
                reg_aliases,
                slots,
                next_slot,
                line,
                raw,
            )?;
            check_literal_type(&lit, &dst_slot.ty).map_err(err)?;
            Ok(CheckedInstr::Ldi { dst: dst_slot, lit })
        }

        Instr::Mov { dst, src } => {
            let src_slot = lookup_reg(src, reg_map, reg_aliases, slots, line, raw)?;
            let dst_slot = get_or_alloc_dst(
                dst,
                &src_slot.ty,
                reg_map,
                reg_aliases,
                slots,
                next_slot,
                line,
                raw,
            )?;
            if !cp.is_assignable(&src_slot.ty, &dst_slot.ty) {
                return Err(err(format!(
                    "Type mismatch in MOV: cannot move {} ('{}') into {} ('{}'). Insert CAST if needed.",
                    src_slot.ty, src, dst_slot.ty, dst
                )));
            }
            Ok(CheckedInstr::Mov {
                dst: dst_slot,
                src: src_slot,
            })
        }

        Instr::New { dst, ty } => {
            let rty = ctx.resolve_type(ty);
            let class_internal = rty.cp_class_name().ok_or_else(|| {
                err(format!(
                    "NEW requires a class reference type, got {}",
                    rty
                ))
            })?;
            if matches!(rty, Type::Arr(_)) {
                return Err(err("Use NEWARR to allocate arrays, not NEW".to_string()));
            }
            let dst_slot = get_or_alloc_dst(
                dst, &rty, reg_map, reg_aliases, slots, next_slot, line, raw,
            )?;
            if !cp.is_assignable(&rty, &dst_slot.ty) {
                return Err(err(format!(
                    "Type mismatch in NEW: cannot assign {} to {} ('{}')",
                    rty, dst_slot.ty, dst
                )));
            }
            Ok(CheckedInstr::New {
                dst: dst_slot,
                class_internal,
            })
        }

        Instr::NewArr { dst, elem_ty, len } => {
            let rel = ctx.resolve_type(elem_ty);
            if rel == Type::Void {
                return Err(err("Cannot allocate array of VOID".to_string()));
            }
            let len_slot = lookup_reg(len, reg_map, reg_aliases, slots, line, raw)?;
            if len_slot.ty != Type::I32 {
                return Err(err(format!(
                    "NEWARR length '{}' must be I32, got {}",
                    len, len_slot.ty
                )));
            }
            let arr_ty = Type::Arr(Box::new(rel.clone()));
            let dst_slot = get_or_alloc_dst(
                dst, &arr_ty, reg_map, reg_aliases, slots, next_slot, line, raw,
            )?;
            if !cp.is_assignable(&arr_ty, &dst_slot.ty) {
                return Err(err(format!(
                    "Type mismatch in NEWARR: expected {}, got {} for '{}'",
                    dst_slot.ty, arr_ty, dst
                )));
            }
            Ok(CheckedInstr::NewArr {
                dst: dst_slot,
                elem_ty: rel,
                len: len_slot,
            })
        }

        Instr::GetF { dst, obj, field } => {
            let obj_slot = lookup_reg(obj, reg_map, reg_aliases, slots, line, raw)?;
            let owner = obj_slot.ty.cp_class_name().ok_or_else(|| {
                err(format!(
                    "GETF receiver '{}' must be a reference type, got {}",
                    obj, obj_slot.ty
                ))
            })?;
            let (fty, fdesc) = resolve_instance_field(&owner, field, ctx, cp)
                .or_else(|| {
                    // Fallback if dst is already typed and external class isn't on classpath
                    let existing = lookup_reg(dst, reg_map, reg_aliases, slots, line, raw).ok()?;
                    if cp.load_class(&owner).is_none() {
                        Some((existing.ty.clone(), existing.ty.descriptor()))
                    } else {
                        None
                    }
                })
                .ok_or_else(|| err(format!("Unknown instance field '{}.{}'", owner, field)))?;

            let dst_slot = get_or_alloc_dst(
                dst, &fty, reg_map, reg_aliases, slots, next_slot, line, raw,
            )?;
            if !cp.is_assignable(&fty, &dst_slot.ty) {
                return Err(err(format!(
                    "Type mismatch in GETF: field '{}.{}' has type {}, cannot assign to {} ('{}')",
                    owner, field, fty, dst_slot.ty, dst
                )));
            }
            Ok(CheckedInstr::GetF {
                dst: dst_slot,
                obj: obj_slot,
                owner,
                field: field.clone(),
                field_desc: fdesc,
            })
        }

        Instr::SetF { obj, field, src } => {
            let obj_slot = lookup_reg(obj, reg_map, reg_aliases, slots, line, raw)?;
            let src_slot = lookup_reg(src, reg_map, reg_aliases, slots, line, raw)?;
            let owner = obj_slot.ty.cp_class_name().ok_or_else(|| {
                err(format!(
                    "SETF receiver '{}' must be a reference type, got {}",
                    obj, obj_slot.ty
                ))
            })?;
            let (fty, fdesc) = resolve_instance_field(&owner, field, ctx, cp)
                .or_else(|| {
                    if cp.load_class(&owner).is_none() {
                        Some((src_slot.ty.clone(), src_slot.ty.descriptor()))
                    } else {
                        None
                    }
                })
                .ok_or_else(|| err(format!("Unknown instance field '{}.{}'", owner, field)))?;

            if !cp.is_assignable(&src_slot.ty, &fty) {
                return Err(err(format!(
                    "Type mismatch in SETF: field '{}.{}' has type {}, got {} for '{}'",
                    owner, field, fty, src_slot.ty, src
                )));
            }
            Ok(CheckedInstr::SetF {
                obj: obj_slot,
                owner,
                field: field.clone(),
                field_desc: fdesc,
                src: src_slot,
            })
        }

        Instr::GetS { dst, class, field } => {
            let owner = ctx.resolve_class_name(class);
            let (fty, fdesc) = resolve_static_field(&owner, field, ctx, cp)
                .or_else(|| {
                    let existing = lookup_reg(dst, reg_map, reg_aliases, slots, line, raw).ok()?;
                    if cp.load_class(&owner).is_none() {
                        Some((existing.ty.clone(), existing.ty.descriptor()))
                    } else {
                        None
                    }
                })
                .ok_or_else(|| err(format!("Unknown static field '{}.{}'", owner, field)))?;

            let dst_slot = get_or_alloc_dst(
                dst, &fty, reg_map, reg_aliases, slots, next_slot, line, raw,
            )?;
            if !cp.is_assignable(&fty, &dst_slot.ty) {
                return Err(err(format!(
                    "Type mismatch in GETS: field '{}.{}' has type {}, cannot assign to {} ('{}')",
                    owner, field, fty, dst_slot.ty, dst
                )));
            }
            Ok(CheckedInstr::GetS {
                dst: dst_slot,
                owner,
                field: field.clone(),
                field_desc: fdesc,
            })
        }

        Instr::SetS { class, field, src } => {
            let owner = ctx.resolve_class_name(class);
            let src_slot = lookup_reg(src, reg_map, reg_aliases, slots, line, raw)?;
            let (fty, fdesc) = resolve_static_field(&owner, field, ctx, cp)
                .or_else(|| {
                    if cp.load_class(&owner).is_none() {
                        Some((src_slot.ty.clone(), src_slot.ty.descriptor()))
                    } else {
                        None
                    }
                })
                .ok_or_else(|| err(format!("Unknown static field '{}.{}'", owner, field)))?;

            if !cp.is_assignable(&src_slot.ty, &fty) {
                return Err(err(format!(
                    "Type mismatch in SETS: field '{}.{}' has type {}, got {} for '{}'",
                    owner, field, fty, src_slot.ty, src
                )));
            }
            Ok(CheckedInstr::SetS {
                owner,
                field: field.clone(),
                field_desc: fdesc,
                src: src_slot,
            })
        }

        Instr::GetA { dst, arr, idx } => {
            let arr_slot = lookup_reg(arr, reg_map, reg_aliases, slots, line, raw)?;
            let idx_slot = lookup_reg(idx, reg_map, reg_aliases, slots, line, raw)?;
            if idx_slot.ty != Type::I32 {
                return Err(err(format!(
                    "Array index '{}' must be I32, got {}",
                    idx, idx_slot.ty
                )));
            }
            let elem_ty = match &arr_slot.ty {
                Type::Arr(inner) => (**inner).clone(),
                other => {
                    return Err(err(format!(
                        "GETA requires an array register, got {} for '{}'",
                        other, arr
                    )));
                }
            };
            let dst_slot = get_or_alloc_dst(
                dst, &elem_ty, reg_map, reg_aliases, slots, next_slot, line, raw,
            )?;
            if !cp.is_assignable(&elem_ty, &dst_slot.ty) {
                return Err(err(format!(
                    "Type mismatch in GETA: element type is {}, cannot assign to {} ('{}')",
                    elem_ty, dst_slot.ty, dst
                )));
            }
            Ok(CheckedInstr::GetA {
                dst: dst_slot,
                arr: arr_slot,
                idx: idx_slot,
                elem_ty,
            })
        }

        Instr::SetA { arr, idx, src } => {
            let arr_slot = lookup_reg(arr, reg_map, reg_aliases, slots, line, raw)?;
            let idx_slot = lookup_reg(idx, reg_map, reg_aliases, slots, line, raw)?;
            let src_slot = lookup_reg(src, reg_map, reg_aliases, slots, line, raw)?;
            if idx_slot.ty != Type::I32 {
                return Err(err(format!(
                    "Array index '{}' must be I32, got {}",
                    idx, idx_slot.ty
                )));
            }
            let elem_ty = match &arr_slot.ty {
                Type::Arr(inner) => (**inner).clone(),
                other => {
                    return Err(err(format!(
                        "SETA requires an array register, got {} for '{}'",
                        other, arr
                    )));
                }
            };
            if !cp.is_assignable(&src_slot.ty, &elem_ty) {
                return Err(err(format!(
                    "Type mismatch in SETA: array element type is {}, got {} for '{}'",
                    elem_ty, src_slot.ty, src
                )));
            }
            Ok(CheckedInstr::SetA {
                arr: arr_slot,
                idx: idx_slot,
                src: src_slot,
                elem_ty,
            })
        }

        Instr::Len { dst, arr } => {
            let arr_slot = lookup_reg(arr, reg_map, reg_aliases, slots, line, raw)?;
            if !matches!(arr_slot.ty, Type::Arr(_)) {
                return Err(err(format!(
                    "LEN requires an array register, got {} for '{}'",
                    arr_slot.ty, arr
                )));
            }
            let dst_slot = get_or_alloc_dst(
                dst,
                &Type::I32,
                reg_map,
                reg_aliases,
                slots,
                next_slot,
                line,
                raw,
            )?;
            if dst_slot.ty != Type::I32 {
                return Err(err(format!(
                    "LEN destination '{}' must be I32, got {}",
                    dst, dst_slot.ty
                )));
            }
            Ok(CheckedInstr::Len {
                dst: dst_slot,
                arr: arr_slot,
            })
        }

        Instr::BinOp { op, dst, a, b } => {
            let a_slot = lookup_reg(a, reg_map, reg_aliases, slots, line, raw)?;
            let b_slot = lookup_reg(b, reg_map, reg_aliases, slots, line, raw)?;
            match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                    if !a_slot.ty.is_arithmetic() {
                        return Err(err(format!(
                            "{} requires I32, I64, F32, or F64, got {} for '{}'",
                            op, a_slot.ty, a
                        )));
                    }
                    if a_slot.ty != b_slot.ty {
                        return Err(err(format!(
                            "Type mismatch: expected {}, got {} for operand '{}'. Insert CAST before {}.",
                            a_slot.ty, b_slot.ty, b, op
                        )));
                    }
                }
                BinOp::And | BinOp::Or | BinOp::Xor => {
                    if !a_slot.ty.is_bitwise() {
                        return Err(err(format!(
                            "{} requires I32, I64, or BOOL, got {} for '{}'",
                            op, a_slot.ty, a
                        )));
                    }
                    if a_slot.ty != b_slot.ty {
                        return Err(err(format!(
                            "Type mismatch: expected {}, got {} for operand '{}'. Insert CAST before {}.",
                            a_slot.ty, b_slot.ty, b, op
                        )));
                    }
                }
                BinOp::Shl | BinOp::Shr | BinOp::Ushr => {
                    if !matches!(a_slot.ty, Type::I32 | Type::I64) {
                        return Err(err(format!(
                            "{} requires I32 or I64, got {} for '{}'",
                            op, a_slot.ty, a
                        )));
                    }
                    if b_slot.ty != Type::I32 {
                        return Err(err(format!(
                            "Shift amount '{}' for {} must be I32, got {}",
                            b, op, b_slot.ty
                        )));
                    }
                }
            }
            let dst_slot = get_or_alloc_dst(
                dst,
                &a_slot.ty,
                reg_map,
                reg_aliases,
                slots,
                next_slot,
                line,
                raw,
            )?;
            if dst_slot.ty != a_slot.ty {
                return Err(err(format!(
                    "Type mismatch in {}: destination '{}' has type {}, expected {}",
                    op, dst, dst_slot.ty, a_slot.ty
                )));
            }
            Ok(CheckedInstr::BinOp {
                op: *op,
                dst: dst_slot,
                a: a_slot,
                b: b_slot,
            })
        }

        Instr::Neg { dst, src } => {
            let src_slot = lookup_reg(src, reg_map, reg_aliases, slots, line, raw)?;
            if !src_slot.ty.is_arithmetic() {
                return Err(err(format!(
                    "NEG requires I32, I64, F32, or F64, got {} for '{}'",
                    src_slot.ty, src
                )));
            }
            let dst_slot = get_or_alloc_dst(
                dst,
                &src_slot.ty,
                reg_map,
                reg_aliases,
                slots,
                next_slot,
                line,
                raw,
            )?;
            if dst_slot.ty != src_slot.ty {
                return Err(err(format!(
                    "Type mismatch in NEG: destination '{}' is {}, expected {}",
                    dst, dst_slot.ty, src_slot.ty
                )));
            }
            Ok(CheckedInstr::Neg {
                dst: dst_slot,
                src: src_slot,
            })
        }

        Instr::Cast { dst, src } => {
            let src_slot = lookup_reg(src, reg_map, reg_aliases, slots, line, raw)?;
            let dst_slot = lookup_reg(dst, reg_map, reg_aliases, slots, line, raw)?;
            let both_ref = src_slot.ty.is_ref() && dst_slot.ty.is_ref();
            let both_prim = !src_slot.ty.is_ref()
                && !dst_slot.ty.is_ref()
                && src_slot.ty != Type::Void
                && dst_slot.ty != Type::Void;
            if !both_ref && !both_prim {
                return Err(err(format!(
                    "Invalid CAST from {} ('{}') to {} ('{}')",
                    src_slot.ty, src, dst_slot.ty, dst
                )));
            }
            Ok(CheckedInstr::Cast {
                dst: dst_slot,
                src: src_slot,
            })
        }

        Instr::Is { dst, src, ty } => {
            let src_slot = lookup_reg(src, reg_map, reg_aliases, slots, line, raw)?;
            if !src_slot.ty.is_ref() {
                return Err(err(format!(
                    "IS requires a reference register, got {} for '{}'",
                    src_slot.ty, src
                )));
            }
            let rty = ctx.resolve_type(ty);
            let target_class = rty.cp_class_name().ok_or_else(|| {
                err(format!("IS target type must be a reference or array type, got {}", rty))
            })?;
            let dst_slot = get_or_alloc_dst(
                dst,
                &Type::Bool,
                reg_map,
                reg_aliases,
                slots,
                next_slot,
                line,
                raw,
            )?;
            if dst_slot.ty != Type::Bool {
                return Err(err(format!(
                    "IS destination '{}' must be BOOL, got {}",
                    dst, dst_slot.ty
                )));
            }
            Ok(CheckedInstr::Is {
                dst: dst_slot,
                src: src_slot,
                target_class,
            })
        }

        Instr::Branch { target } => {
            if !labels.contains(target) {
                return Err(err(format!("Unknown branch target label '{}'", target)));
            }
            Ok(CheckedInstr::Branch {
                target: target.clone(),
            })
        }

        Instr::CondBranch { cond, a, b, target } => {
            if !labels.contains(target) {
                return Err(err(format!("Unknown branch target label '{}'", target)));
            }
            let a_slot = lookup_reg(a, reg_map, reg_aliases, slots, line, raw)?;
            let b_slot = lookup_reg(b, reg_map, reg_aliases, slots, line, raw)?;
            if a_slot.ty.is_ref() && b_slot.ty.is_ref() {
                if !matches!(cond, Cond::Eq | Cond::Ne) {
                    return Err(err(format!(
                        "{} cannot order reference types {} and {} (only BEQ/BNE allowed)",
                        cond, a_slot.ty, b_slot.ty
                    )));
                }
            } else if a_slot.ty != b_slot.ty {
                return Err(err(format!(
                    "Type mismatch in {}: cannot compare {} ('{}') with {} ('{}')",
                    cond, a_slot.ty, a, b_slot.ty, b
                )));
            }
            Ok(CheckedInstr::CondBranch {
                cond: *cond,
                a: a_slot,
                b: b_slot,
                target: target.clone(),
            })
        }

        Instr::NullBranch {
            is_null,
            reg,
            target,
        } => {
            if !labels.contains(target) {
                return Err(err(format!("Unknown branch target label '{}'", target)));
            }
            let rslot = lookup_reg(reg, reg_map, reg_aliases, slots, line, raw)?;
            if !rslot.ty.is_ref() {
                return Err(err(format!(
                    "{} requires a reference type, got {} for '{}'",
                    if *is_null { "BNULL" } else { "BNNULL" },
                    rslot.ty,
                    reg
                )));
            }
            Ok(CheckedInstr::NullBranch {
                is_null: *is_null,
                reg: rslot,
                target: target.clone(),
            })
        }

        Instr::CallS {
            dst,
            class,
            method,
            args,
            ret_hint,
        } => {
            let owner = ctx.resolve_class_name(class);
            let mut arg_slots = Vec::with_capacity(args.len());
            for a in args {
                arg_slots.push(lookup_reg(a, reg_map, reg_aliases, slots, line, raw)?);
            }
            let arg_types: Vec<Type> = arg_slots.iter().map(|s| s.ty.clone()).collect();

            let (desc, ret_ty) = if owner == ctx.internal_name {
                let (ptypes, rty, d) = ctx.proc_sigs.get(method).ok_or_else(|| {
                    err(format!(
                        "Unknown procedure '{}.{}' in current module",
                        ctx.fqname, method
                    ))
                })?;
                if ptypes.len() != arg_types.len() {
                    return Err(err(format!(
                        "Procedure '{}' expects {} argument(s), got {}",
                        method,
                        ptypes.len(),
                        arg_types.len()
                    )));
                }
                for (i, (expected, actual)) in ptypes.iter().zip(arg_types.iter()).enumerate() {
                    if !cp.is_assignable(actual, expected) {
                        return Err(err(format!(
                            "Argument {} of '{}': expected {}, got {}",
                            i + 1,
                            method,
                            expected,
                            actual
                        )));
                    }
                }
                (d.clone(), rty.clone())
            } else {
                resolve_external_call(
                    &owner,
                    method,
                    &arg_types,
                    true,
                    ret_hint.as_ref().map(|t| ctx.resolve_type(t)),
                    dst.as_deref()
                        .and_then(|d| lookup_reg(d, reg_map, reg_aliases, slots, line, raw).ok())
                        .map(|s| s.ty),
                    cp,
                )
                .map_err(err)?
            };

            let dst_slot = check_call_dst(
                dst,
                &ret_ty,
                cp,
                reg_map,
                reg_aliases,
                slots,
                next_slot,
                line,
                raw,
                get_or_alloc_dst,
            )?;

            Ok(CheckedInstr::CallS {
                dst: dst_slot,
                owner,
                method: method.clone(),
                descriptor: desc,
                ret_ty,
                args: arg_slots,
            })
        }

        Instr::CallV {
            dst,
            obj,
            method,
            args,
            ret_hint,
        }
        | Instr::CallI {
            dst,
            obj,
            method,
            args,
            ret_hint,
        } => {
            let is_interface = matches!(instr, Instr::CallI { .. });
            let obj_slot = lookup_reg(obj, reg_map, reg_aliases, slots, line, raw)?;
            let owner = obj_slot.ty.cp_class_name().ok_or_else(|| {
                err(format!(
                    "{} receiver '{}' must be a reference type, got {}",
                    if is_interface { "CALLI" } else { "CALLV" },
                    obj,
                    obj_slot.ty
                ))
            })?;
            let mut arg_slots = Vec::with_capacity(args.len());
            for a in args {
                arg_slots.push(lookup_reg(a, reg_map, reg_aliases, slots, line, raw)?);
            }
            let arg_types: Vec<Type> = arg_slots.iter().map(|s| s.ty.clone()).collect();

            let (desc, ret_ty) = resolve_external_call(
                &owner,
                method,
                &arg_types,
                false,
                ret_hint.as_ref().map(|t| ctx.resolve_type(t)),
                dst.as_deref()
                    .and_then(|d| lookup_reg(d, reg_map, reg_aliases, slots, line, raw).ok())
                    .map(|s| s.ty),
                cp,
            )
            .map_err(err)?;

            let dst_slot = check_call_dst(
                dst,
                &ret_ty,
                cp,
                reg_map,
                reg_aliases,
                slots,
                next_slot,
                line,
                raw,
                get_or_alloc_dst,
            )?;

            if is_interface {
                Ok(CheckedInstr::CallI {
                    dst: dst_slot,
                    obj: obj_slot,
                    owner,
                    method: method.clone(),
                    descriptor: desc,
                    ret_ty,
                    args: arg_slots,
                })
            } else {
                Ok(CheckedInstr::CallV {
                    dst: dst_slot,
                    obj: obj_slot,
                    owner,
                    method: method.clone(),
                    descriptor: desc,
                    ret_ty,
                    args: arg_slots,
                })
            }
        }

        Instr::Init { obj, args } => {
            let obj_slot = lookup_reg(obj, reg_map, reg_aliases, slots, line, raw)?;
            let owner = obj_slot.ty.cp_class_name().ok_or_else(|| {
                err(format!(
                    "INIT target '{}' must be a reference type, got {}",
                    obj, obj_slot.ty
                ))
            })?;
            let mut arg_slots = Vec::with_capacity(args.len());
            for a in args {
                arg_slots.push(lookup_reg(a, reg_map, reg_aliases, slots, line, raw)?);
            }
            let arg_types: Vec<Type> = arg_slots.iter().map(|s| s.ty.clone()).collect();
            let (desc, _) = if ctx.dsect_by_internal.contains_key(&owner) {
                if !arg_types.is_empty() {
                    return Err(err(format!(
                        "DSECT '{}' only has a no-argument default constructor",
                        owner
                    )));
                }
                ("()V".to_string(), Type::Void)
            } else {
                resolve_external_call(
                    &owner,
                    "<init>",
                    &arg_types,
                    false,
                    Some(Type::Void),
                    None,
                    cp,
                )
                .map_err(err)?
            };
            Ok(CheckedInstr::Init {
                obj: obj_slot,
                owner,
                descriptor: desc,
                args: arg_slots,
            })
        }

        Instr::Ret { val } => match (proc_ret_type, val) {
            (Type::Void, None) => Ok(CheckedInstr::Ret { val: None }),
            (Type::Void, Some(r)) => Err(err(format!(
                "VOID procedure cannot return a value ('{}')",
                r
            ))),
            (expected, None) => Err(err(format!(
                "Procedure expects return value of type {}, got bare RET",
                expected
            ))),
            (expected, Some(r)) => {
                let rslot = lookup_reg(r, reg_map, reg_aliases, slots, line, raw)?;
                if !cp.is_assignable(&rslot.ty, expected) {
                    return Err(err(format!(
                        "Return type mismatch: procedure returns {}, got {} for '{}'",
                        expected, rslot.ty, r
                    )));
                }
                Ok(CheckedInstr::Ret { val: Some(rslot) })
            }
        },

        Instr::Try {
            start_label,
            end_label,
            ex_type,
            handler_label,
        } => {
            for lbl in [start_label, end_label, handler_label] {
                if !labels.contains(lbl) {
                    return Err(err(format!("Unknown label '{}' in TRY directive", lbl)));
                }
            }
            let ex_class = ctx.resolve_class_name(ex_type);
            Ok(CheckedInstr::Try {
                start_label: start_label.clone(),
                end_label: end_label.clone(),
                ex_class,
                handler_label: handler_label.clone(),
            })
        }

        Instr::Catch { dst } => {
            let inferred = catch_ex_class
                .map(|c| Type::Ref(c.to_string()))
                .unwrap_or_else(|| Type::Ref("java/lang/Throwable".to_string()));
            let dst_slot = get_or_alloc_dst(
                dst, &inferred, reg_map, reg_aliases, slots, next_slot, line, raw,
            )?;
            if !dst_slot.ty.is_ref() {
                return Err(err(format!(
                    "CATCH destination '{}' must be a reference type, got {}",
                    dst, dst_slot.ty
                )));
            }
            Ok(CheckedInstr::Catch { dst: dst_slot })
        }

        Instr::Throw { src } => {
            let src_slot = lookup_reg(src, reg_map, reg_aliases, slots, line, raw)?;
            if !src_slot.ty.is_ref() {
                return Err(err(format!(
                    "THROW operand '{}' must be a reference type, got {}",
                    src, src_slot.ty
                )));
            }
            Ok(CheckedInstr::Throw { src: src_slot })
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_call_dst<F2>(
    dst: &Option<String>,
    ret_ty: &Type,
    cp: &mut Classpath,
    reg_map: &mut HashMap<String, usize>,
    reg_aliases: &HashMap<String, String>,
    slots: &mut Vec<RegSlot>,
    next_slot: &mut u16,
    line: usize,
    raw: &str,
    get_or_alloc_dst: &F2,
) -> Result<Option<RegSlot>, Diagnostic>
where
    F2: Fn(
        &str,
        &Type,
        &mut HashMap<String, usize>,
        &HashMap<String, String>,
        &mut Vec<RegSlot>,
        &mut u16,
        usize,
        &str,
    ) -> Result<RegSlot, Diagnostic>,
{
    match dst {
        None => Ok(None),
        Some(d) => {
            if *ret_ty == Type::Void {
                return Err(Diagnostic::error(
                    line,
                    None,
                    Some(raw.to_string()),
                    format!("Cannot assign VOID call result to register '{}'", d),
                ));
            }
            let slot = get_or_alloc_dst(
                d, ret_ty, reg_map, reg_aliases, slots, next_slot, line, raw,
            )?;
            if !cp.is_assignable(ret_ty, &slot.ty) {
                return Err(Diagnostic::error(
                    line,
                    None,
                    Some(raw.to_string()),
                    format!(
                        "Call return type mismatch: method returns {}, cannot assign to {} ('{}')",
                        ret_ty, slot.ty, d
                    ),
                ));
            }
            Ok(Some(slot))
        }
    }
}

fn resolve_instance_field(
    owner: &str,
    field: &str,
    ctx: &ModuleCtx,
    cp: &mut Classpath,
) -> Option<(Type, String)> {
    if let Some(dsect) = ctx.dsect_by_internal.get(owner) {
        if let Some(f) = dsect.fields.iter().find(|f| f.name == field) {
            return Some((f.ty.clone(), f.ty.descriptor()));
        }
        return None;
    }
    cp.resolve_field(owner, field, false)
        .map(|fi| (fi.ty, fi.descriptor))
}

fn resolve_static_field(
    owner: &str,
    field: &str,
    ctx: &ModuleCtx,
    cp: &mut Classpath,
) -> Option<(Type, String)> {
    if owner == ctx.internal_name {
        return ctx
            .mod_consts
            .get(field)
            .map(|ty| (ty.clone(), ty.descriptor()));
    }
    if let Some(dsect) = ctx.dsect_by_internal.get(owner) {
        if let Some(c) = dsect.constants.iter().find(|c| c.name == field) {
            return Some((c.ty.clone(), c.ty.descriptor()));
        }
        return None;
    }
    cp.resolve_field(owner, field, true)
        .map(|fi| (fi.ty, fi.descriptor))
}

fn resolve_external_call(
    owner: &str,
    method: &str,
    arg_types: &[Type],
    is_static: bool,
    ret_hint: Option<Type>,
    dst_ty: Option<Type>,
    cp: &mut Classpath,
) -> Result<(String, Type), String> {
    if let Some(mi) = cp.resolve_method(owner, method, arg_types, is_static) {
        if let Some(hint) = ret_hint {
            if hint != mi.ret {
                return Err(format!(
                    "Return hint {} does not match resolved signature {}.{} -> {}",
                    hint, owner, method, mi.ret
                ));
            }
        }
        return Ok((mi.descriptor, mi.ret));
    }

    // If the class is known on the classpath, fail strictly unless an explicit `-> RetType` hint overrides it
    if cp.load_class(owner).is_some() && ret_hint.is_none() {
        let arg_str = arg_types
            .iter()
            .map(|t| t.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "No matching {} method '{}.{}({})' found",
            if is_static { "static" } else { "instance" },
            owner,
            method,
            arg_str
        ));
    }

    // Fallback: synthesize descriptor using explicit `-> RetType` hint, destination register type, or VOID
    let ret = ret_hint.or(dst_ty).unwrap_or(Type::Void);
    let desc = format_method_desc(arg_types, &ret);
    Ok((desc, ret))
}

fn format_method_desc(params: &[Type], ret: &Type) -> String {
    let mut s = String::from("(");
    for p in params {
        s.push_str(&p.descriptor());
    }
    s.push(')');
    s.push_str(&ret.descriptor());
    s
}

fn infer_literal_type(lit: &Literal) -> Type {
    match lit {
        Literal::Int(_) => Type::I32,
        Literal::Long(_) => Type::I64,
        Literal::Float(_) => Type::F32,
        Literal::Double(_) => Type::F64,
        Literal::Bool(_) => Type::Bool,
        Literal::Char(_) => Type::Char,
        Literal::Str(_) => Type::Str,
        Literal::Null => Type::Obj,
    }
}

fn check_literal_type(lit: &Literal, expected: &Type) -> Result<(), String> {
    match (lit, expected) {
        (Literal::Int(_), Type::I32) => Ok(()),
        (Literal::Int(v), Type::Byte) => {
            if *v >= i8::MIN as i32 && *v <= i8::MAX as i32 {
                Ok(())
            } else {
                Err(format!("Integer literal {} out of range for BYTE (-128..=127)", v))
            }
        }
        (Literal::Int(v), Type::Char) => {
            if *v >= 0 && *v <= u16::MAX as i32 {
                Ok(())
            } else {
                Err(format!("Integer literal {} out of range for CHAR (0..=65535)", v))
            }
        }
        (Literal::Char(_), Type::Char) => Ok(()),
        (Literal::Long(_), Type::I64) => Ok(()),
        (Literal::Float(_), Type::F32) => Ok(()),
        (Literal::Double(_), Type::F64) => Ok(()),
        (Literal::Bool(_), Type::Bool) => Ok(()),
        (Literal::Str(_), Type::Str) | (Literal::Str(_), Type::Obj) => Ok(()),
        (Literal::Null, ty) if ty.is_ref() => Ok(()),
        _ => Err(format!(
            "Literal {:?} is not compatible with target type {}",
            lit, expected
        )),
    }
}
