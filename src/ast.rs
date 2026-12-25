use crate::diag::Span;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    I32,
    I64,
    F32,
    F64,
    Bool,
    Byte,
    Char,
    Str,
    Obj,
    /// Before sema: alias, DSECT name, or dotted class name.
    /// After sema: JVM internal name with `/` (e.g. `java/io/PrintStream` or `com/example/Billing$Order`).
    Ref(String),
    Arr(Box<Type>),
    Void,
}

impl Type {
    pub fn slot_width(&self) -> u16 {
        match self {
            Type::Void => 0,
            Type::I64 | Type::F64 => 2,
            _ => 1,
        }
    }

    pub fn is_ref(&self) -> bool {
        matches!(self, Type::Str | Type::Obj | Type::Ref(_) | Type::Arr(_))
    }

    pub fn is_int_category(&self) -> bool {
        matches!(self, Type::I32 | Type::Bool | Type::Byte | Type::Char)
    }

    pub fn is_arithmetic(&self) -> bool {
        matches!(self, Type::I32 | Type::I64 | Type::F32 | Type::F64)
    }

    pub fn is_bitwise(&self) -> bool {
        matches!(self, Type::I32 | Type::I64 | Type::Bool)
    }

    /// JVM field/method descriptor (expects `Ref` to already hold internal `/` name).
    pub fn descriptor(&self) -> String {
        match self {
            Type::I32 => "I".to_string(),
            Type::I64 => "J".to_string(),
            Type::F32 => "F".to_string(),
            Type::F64 => "D".to_string(),
            Type::Bool => "Z".to_string(),
            Type::Byte => "B".to_string(),
            Type::Char => "C".to_string(),
            Type::Str => "Ljava/lang/String;".to_string(),
            Type::Obj => "Ljava/lang/Object;".to_string(),
            Type::Ref(name) => format!("L{};", name.replace('.', "/")),
            Type::Arr(elem) => format!("[{}", elem.descriptor()),
            Type::Void => "V".to_string(),
        }
    }

    /// Constant pool CONSTANT_Class name for references/arrays.
    pub fn cp_class_name(&self) -> Option<String> {
        match self {
            Type::Str => Some("java/lang/String".to_string()),
            Type::Obj => Some("java/lang/Object".to_string()),
            Type::Ref(name) => Some(name.replace('.', "/")),
            Type::Arr(_) => Some(self.descriptor()),
            _ => None,
        }
    }

    /// Parse a JVM field descriptor (e.g. `I`, `[Ljava/lang/String;`) into a JLASM `Type`.
    pub fn from_jvm_descriptor(desc: &str) -> Option<Type> {
        let bytes = desc.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        match bytes[0] {
            b'I' if desc.len() == 1 => Some(Type::I32),
            b'J' if desc.len() == 1 => Some(Type::I64),
            b'F' if desc.len() == 1 => Some(Type::F32),
            b'D' if desc.len() == 1 => Some(Type::F64),
            b'Z' if desc.len() == 1 => Some(Type::Bool),
            b'B' if desc.len() == 1 => Some(Type::Byte),
            b'C' if desc.len() == 1 => Some(Type::Char),
            b'S' if desc.len() == 1 => Some(Type::I32), // JVM short widens to I32
            b'V' if desc.len() == 1 => Some(Type::Void),
            b'L' if desc.ends_with(';') => {
                let internal = &desc[1..desc.len() - 1];
                match internal {
                    "java/lang/String" => Some(Type::Str),
                    "java/lang/Object" => Some(Type::Obj),
                    other => Some(Type::Ref(other.to_string())),
                }
            }
            b'[' => {
                let inner = Type::from_jvm_descriptor(&desc[1..])?;
                Some(Type::Arr(Box::new(inner)))
            }
            _ => None,
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::I32 => write!(f, "I32"),
            Type::I64 => write!(f, "I64"),
            Type::F32 => write!(f, "F32"),
            Type::F64 => write!(f, "F64"),
            Type::Bool => write!(f, "BOOL"),
            Type::Byte => write!(f, "BYTE"),
            Type::Char => write!(f, "CHAR"),
            Type::Str => write!(f, "STR"),
            Type::Obj => write!(f, "OBJ"),
            Type::Ref(name) => write!(f, "REF<{}>", name),
            Type::Arr(elem) => write!(f, "ARR<{}>", elem),
            Type::Void => write!(f, "VOID"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bool(bool),
    Char(char),
    Str(String),
    Null,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Immediate {
    Lit(Literal),
    ConstAlias(String),
}

#[derive(Debug, Clone)]
pub struct Import {
    pub alias: String,
    pub fqname: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub name: String,
    pub ty: Type,
    pub span: Span,
    pub raw_line: String,
}

#[derive(Debug, Clone)]
pub struct ConstDecl {
    pub name: String,
    pub ty: Type,
    pub value: Literal,
    pub span: Span,
    pub raw_line: String,
}

#[derive(Debug, Clone)]
pub struct DSect {
    pub name: String,
    pub fields: Vec<FieldDecl>,
    pub constants: Vec<ConstDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum EquTarget {
    Reg(String),
    Lit(Literal),
}

#[derive(Debug, Clone)]
pub struct EquDecl {
    pub alias: String,
    pub target: EquTarget,
    pub span: Span,
    pub raw_line: String,
}

#[derive(Debug, Clone)]
pub struct RegDecl {
    pub name: String,
    pub ty: Type,
    pub span: Span,
    pub raw_line: String,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Type,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Proc {
    pub name: String,
    pub params: Vec<Param>,
    pub ret_type: Type,
    pub regs: Vec<RegDecl>,
    pub equs: Vec<EquDecl>,
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Module {
    pub name: String,
    pub imports: Vec<Import>,
    pub constants: Vec<ConstDecl>,
    pub dsects: Vec<DSect>,
    pub procs: Vec<Proc>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub label: Option<String>,
    pub instr: Option<Instr>,
    pub line: usize,
    pub raw_line: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Ushr,
}

impl fmt::Display for BinOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            BinOp::Add => "ADD",
            BinOp::Sub => "SUB",
            BinOp::Mul => "MUL",
            BinOp::Div => "DIV",
            BinOp::Rem => "REM",
            BinOp::And => "AND",
            BinOp::Or => "OR",
            BinOp::Xor => "XOR",
            BinOp::Shl => "SHL",
            BinOp::Shr => "SHR",
            BinOp::Ushr => "USHR",
        };
        write!(f, "{}", s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl fmt::Display for Cond {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Cond::Eq => "BEQ",
            Cond::Ne => "BNE",
            Cond::Lt => "BLT",
            Cond::Le => "BLE",
            Cond::Gt => "BGT",
            Cond::Ge => "BGE",
        };
        write!(f, "{}", s)
    }
}

#[derive(Debug, Clone)]
pub enum Instr {
    Ldi {
        dst: String,
        val: Immediate,
    },
    Mov {
        dst: String,
        src: String,
    },
    New {
        dst: String,
        ty: Type,
    },
    NewArr {
        dst: String,
        elem_ty: Type,
        len: String,
    },
    GetF {
        dst: String,
        obj: String,
        field: String,
    },
    SetF {
        obj: String,
        field: String,
        src: String,
    },
    GetS {
        dst: String,
        class: String,
        field: String,
    },
    SetS {
        class: String,
        field: String,
        src: String,
    },
    GetA {
        dst: String,
        arr: String,
        idx: String,
    },
    SetA {
        arr: String,
        idx: String,
        src: String,
    },
    Len {
        dst: String,
        arr: String,
    },
    BinOp {
        op: BinOp,
        dst: String,
        a: String,
        b: String,
    },
    Neg {
        dst: String,
        src: String,
    },
    Cast {
        dst: String,
        src: String,
    },
    Is {
        dst: String,
        src: String,
        ty: Type,
    },
    Branch {
        target: String,
    },
    CondBranch {
        cond: Cond,
        a: String,
        b: String,
        target: String,
    },
    NullBranch {
        is_null: bool,
        reg: String,
        target: String,
    },
    CallS {
        dst: Option<String>,
        class: String,
        method: String,
        args: Vec<String>,
        ret_hint: Option<Type>,
    },
    CallV {
        dst: Option<String>,
        obj: String,
        method: String,
        args: Vec<String>,
        ret_hint: Option<Type>,
    },
    CallI {
        dst: Option<String>,
        obj: String,
        method: String,
        args: Vec<String>,
        ret_hint: Option<Type>,
    },
    Init {
        obj: String,
        args: Vec<String>,
    },
    Ret {
        val: Option<String>,
    },
    Try {
        start_label: String,
        end_label: String,
        ex_type: String,
        handler_label: String,
    },
    Catch {
        dst: String,
    },
    Throw {
        src: String,
    },
}
