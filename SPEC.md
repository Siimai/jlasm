# JLASM: HLASM-Inspired JVM Assembler Specification (v0.1 — Rust)

## 1. Overview & Design Goals

**JLASM** (*JVM Low-Level Assembler*) is a flat, register-oriented assembly language implemented as a standalone **Rust** compiler (`jlasm`) that emits standard JVM `.class` bytecode directly. It borrows the explicit, transparent mental model of IBM High Level Assembler (**HLASM**) while eliminating the parts of raw JVM bytecode that are hostile to both humans and Large Language Models (operand stack tracking, JVM descriptor strings, constant pool indexing, and manual `StackMapTable` verification frames).

### Core Design Principles

1. **Explicit Register State:** Every instruction names its source and destination registers directly in 3-address form (`ADD R3, R1, R2`). There is no implicit operand stack to mentally simulate.
2. **Flat Section Structure:** Programs are organized into clean data layouts (`DSECT`) and procedural code blocks (`CSECT` / `PROC`), skipping Java's object-oriented ceremony, checked exceptions, and generics boilerplate.
3. **Deterministic JVM Lowering:** The Rust assembler—not the author or LLM—computes local variable slots, double-width slot offsets (`I64`/`F64`), constant pool entries, `max_stack`, `max_locals`, and `StackMapTable` frames.
4. **LLM-First Grammar:** Line-oriented, regular syntax with a small, unambiguous instruction set (~30 opcodes) designed to work seamlessly with grammar-constrained decoding and single-line JSON error feedback.
5. **Fast Native Toolchain, First-Class JVM Interop:** Instant-startup native Rust binary emitting `.class` files that call any JDK or third-party Java library directly, retaining full JVM JIT optimization and garbage collection.

---

## 2. Lexical Rules & Line Anatomy

Unlike traditional mainframe HLASM, JLASM does **not** enforce fixed column boundaries (no 72-column punch-card rules). It preserves HLASM's clean, scannable 4-part line layout:

```text
[LABEL:]  OPCODE  [OPERANDS]  [; comment]
```

- **Whitespace:** Spaces and tabs separate fields; newlines terminate instructions.
- **Comments:** `;` starts a line or inline comment (full-line `*` comments are also accepted for HLASM familiarity).
- **Case Sensitivity:** Opcodes, directives, and built-in types are case-insensitive (`ADD` = `add`). Labels, register aliases, and Java class/method identifiers are case-sensitive.
- **Literals:**
  - `I32`: `42`, `-7`, `0xFF`
  - `I64`: `42L`, `10000000000L`
  - `F32`: `3.14f`
  - `F64`: `3.14159`
  - `BOOL`: `TRUE`, `FALSE`
  - `STR`: `"hello\n"`
  - Reference: `NULL`

---

## 3. Type System & Register Model

### 3.1 Built-in Types

JLASM replaces cryptic JVM type descriptors with concise, explicit type names:

| JLASM Type | JVM Descriptor | Width (Slots) | Description |
| :--- | :--- | :--- | :--- |
| `I32` | `I` | 1 | 32-bit signed integer |
| `I64` | `J` | 2 | 64-bit signed integer |
| `F32` | `F` | 1 | 32-bit IEEE 754 float |
| `F64` | `D` | 2 | 64-bit IEEE 754 double |
| `BOOL` | `Z` | 1 | Boolean (`0` / `1`) |
| `BYTE` | `B` | 1 | 8-bit signed integer |
| `CHAR` | `C` | 1 | 16-bit UTF-16 char |
| `STR` | `Ljava/lang/String;` | 1 | Java `String` reference |
| `OBJ` | `Ljava/lang/Object;` | 1 | Java `Object` reference |
| `REF<T>` | `L<internal>;` | 1 | Reference to class or `DSECT` |
| `ARR<T>` | `[<T>` | 1 | JVM array of type `T` |
| `VOID` | `V` | 0 | Return type only |

### 3.2 Virtual Typed Registers

Each `PROC` has an unbounded set of virtual registers (`R0`, `R1`, `R2`, ...) that the assembler maps deterministically to JVM local variable slots.

- **Explicit Typing:** Registers are declared at the top of a `PROC` using `REG` (or bound implicitly as procedure parameters):
  ```text
  REG  R0:I32, R1:I32, R2:F64, R3:STR
  ```
- **Symbolic Aliases (`EQU`):** Just like HLASM, registers or constants can be given readable names without adding abstraction overhead:
  ```text
  TOTAL  EQU  R2
  IDX    EQU  R0
  ```
- **Type Safety & Empty-Stack Invariant:** Every virtual register has one fixed type for the lifetime of its `PROC`, and every register is default-initialized (`0`, `0L`, `0.0`, or `NULL`) in the procedure prologue if not a parameter. Combined with the fact that every instruction leaves the JVM operand stack empty, this makes `StackMapTable` generation in Rust completely deterministic.

---

## 4. Program Sections (HLASM Mapping)

### 4.1 `MODULE` and `IMPORT`

A `MODULE` compiles to a single public `final` JVM class. `IMPORT` creates short aliases for external Java classes.

```text
MODULE  com.example.Billing
IMPORT  Sys = java.lang.System
IMPORT  PS  = java.io.PrintStream
```

### 4.2 `DSECT` (Data Section)

Inspired by HLASM's `DSECT` (Dummy Section), a `DSECT` defines a flat data record. The assembler compiles each `DSECT` to a `public static final` class with `public` fields and an automatically generated default constructor (`<init>()V`).

- `DS` (*Define Storage*) declares an instance field.
- `DC` (*Define Constant*) declares a `public static final` constant on the enclosing `MODULE` or `DSECT`.

```text
DSECT  Order
  id     DS  I32
  price  DS  F64
  qty    DS  I32
ENDSECT
```

### 4.3 `CSECT` & `PROC` (Code Section)

A `CSECT` groups executable procedures. Each `PROC` compiles to a `public static` method on the module class.

```text
CSECT
PROC  calcTotal(orders:ARR<REF<Order>>) -> F64
  REG  i:I32, n:I32, sum:F64, item:REF<Order>
  ...
  RET  sum
ENDPROC
```

- Entry point convention: `PROC main(args:ARR<STR>) -> VOID` compiles directly to a standard JVM `public static void main(String[] args)`.

---

## 5. Instruction Set Architecture (ISA)

All instructions are type-dispatched automatically by the assembler based on register types (e.g., `ADD` emits `iadd` for `I32`, `ladd` for `I64`, `dadd` for `F64`).

### 5.1 Data Movement & Memory

| Opcode | Syntax | Semantics |
| :--- | :--- | :--- |
| `LDI` | `LDI Rd, <literal>` | Load immediate literal into `Rd` |
| `MOV` | `MOV Rd, Rs` | Copy register `Rs` to `Rd` |
| `NEW` | `NEW Rd, <Type>` | Allocate new instance (invokes no-arg `<init>`) |
| `NEWARR` | `NEWARR Rd, <Type>, Rlen` | Allocate array of length `Rlen` |
| `GETF` | `GETF Rd, Robj.field` | Read instance field (`getfield`) |
| `SETF` | `SETF Robj.field, Rs` | Write instance field (`putfield`) |
| `GETS` | `GETS Rd, Class.field` | Read static field (`getstatic`) |
| `SETS` | `SETS Class.field, Rs` | Write static field (`putstatic`) |
| `GETA` | `GETA Rd, Rarr[Ridx]` | Read array element (`*aload`) |
| `SETA` | `SETA Rarr[Ridx], Rs` | Write array element (`*astore`) |
| `LEN` | `LEN Rd, Rarr` | Store array length (`arraylength`) |

### 5.2 Arithmetic & Bitwise (3-Address)

| Opcode | Syntax | Semantics |
| :--- | :--- | :--- |
| `ADD` | `ADD Rd, Ra, Rb` | `Rd = Ra + Rb` |
| `SUB` | `SUB Rd, Ra, Rb` | `Rd = Ra - Rb` |
| `MUL` | `MUL Rd, Ra, Rb` | `Rd = Ra * Rb` |
| `DIV` | `DIV Rd, Ra, Rb` | `Rd = Ra / Rb` |
| `REM` | `REM Rd, Ra, Rb` | `Rd = Ra % Rb` |
| `NEG` | `NEG Rd, Ra` | `Rd = -Ra` |
| `AND` | `AND Rd, Ra, Rb` | Bitwise AND (`I32`, `I64`) |
| `OR` | `OR Rd, Ra, Rb` | Bitwise OR (`I32`, `I64`) |
| `XOR` | `XOR Rd, Ra, Rb` | Bitwise XOR (`I32`, `I64`) |
| `SHL` | `SHL Rd, Ra, Rb` | Shift left (`I32`, `I64`) |
| `SHR` | `SHR Rd, Ra, Rb` | Arithmetic shift right |
| `USHR` | `USHR Rd, Ra, Rb` | Logical shift right |

### 5.3 Type Conversion & Checks

| Opcode | Syntax | Semantics |
| :--- | :--- | :--- |
| `CAST` | `CAST Rd, Rs` | Primitive conversion (`i2d`, `l2i`, etc.) or `checkcast` inferred from `Rd`'s declared type |
| `IS` | `IS Rd, Rs, <Type>` | `instanceof` check; writes `BOOL` to `Rd` |

### 5.4 Control Flow (Fused Compare-and-Branch)

To avoid implicit condition-code registers and keep every jump self-contained, JLASM uses fused compare-and-branch instructions:

| Opcode | Syntax | Semantics |
| :--- | :--- | :--- |
| `B` | `B LABEL` | Unconditional branch (`goto`) |
| `BEQ` | `BEQ Ra, Rb, LABEL` | Branch if `Ra == Rb` |
| `BNE` | `BNE Ra, Rb, LABEL` | Branch if `Ra != Rb` |
| `BLT` | `BLT Ra, Rb, LABEL` | Branch if `Ra < Rb` |
| `BLE` | `BLE Ra, Rb, LABEL` | Branch if `Ra <= Rb` |
| `BGT` | `BGT Ra, Rb, LABEL` | Branch if `Ra > Rb` |
| `BGE` | `BGE Ra, Rb, LABEL` | Branch if `Ra >= Rb` |
| `BNULL` | `BNULL Ra, LABEL` | Branch if `Ra == NULL` |
| `BNNULL` | `BNNULL Ra, LABEL` | Branch if `Ra != NULL` |

*(For `I64`, `F32`, and `F64`, the assembler automatically emits `lcmp` / `fcmpl` / `dcmpl` followed by the corresponding `if*` opcode.)*

### 5.5 Calls, Returns, and Exceptions

| Opcode | Syntax | Semantics |
| :--- | :--- | :--- |
| `CALLS` | `CALLS [Rd =] Class.method(a1, ...)` | Static method call (`invokestatic`) |
| `CALLV` | `CALLV [Rd =] Robj.method(a1, ...)` | Virtual method call (`invokevirtual`) |
| `CALLI` | `CALLI [Rd =] Robj.method(a1, ...)` | Interface method call (`invokeinterface`) |
| `INIT` | `INIT Robj, (a1, ...)` | Invoke constructor (`invokespecial <init>`) |
| `RET` | `RET [Rs]` | Return value `Rs` (or `return` for `VOID`) |
| `TRY` | `TRY L_START, L_END, <ExType> -> L_H` | Register JVM exception table entry |
| `CATCH` | `CATCH Rd` | First instruction at `L_H`; stores thrown exception into `Rd` |
| `THROW` | `THROW Rs` | Throw exception reference (`athrow`) |

---

## 6. Macro System (HLASM-Style)

JLASM supports hygienic text macros (`MACRO` / `MEND`) for recurring JVM idioms (such as printing, null checks, or counted loops).

- Parameters use `&NAME`.
- `&SYSNDX` expands to a unique 4-digit counter per macro invocation to prevent label collisions.

```text
MACRO
  PRINTLN &MSG
  GETS    _out_&SYSNDX, Sys.out
  CALLV   _out_&SYSNDX.println(&MSG)
MEND
```

*(Macro-scoped temporary registers prefixed with `_` are auto-typed by the assembler from the RHS expression.)*

---

## 7. Complete Worked Example

### JLASM Source (`Billing.jlasm`)

```text
MODULE  com.example.Billing
IMPORT  Sys = java.lang.System
IMPORT  PS  = java.io.PrintStream

DSECT   Order
  price DS  F64
  qty   DS  I32
ENDSECT

CSECT

PROC  sumOrders(orders:ARR<REF<Order>>) -> F64
  REG   i:I32, n:I32, one:I32
  REG   total:F64, p:F64, qd:F64, line:F64
  REG   q:I32, cur:REF<Order>

  LDI   i, 0
  LDI   one, 1
  LDI   total, 0.0
  LEN   n, orders

LOOP:
  BGE   i, n, DONE
  GETA  cur, orders[i]
  GETF  p, cur.price
  GETF  q, cur.qty
  CAST  qd, q
  MUL   line, p, qd
  ADD   total, total, line
  ADD   i, i, one
  B     LOOP

DONE:
  RET   total
ENDPROC

PROC  main(args:ARR<STR>) -> VOID
  REG   arr:ARR<REF<Order>>, o1:REF<Order>
  REG   idx:I32, cnt:I32, qty:I32
  REG   price:F64, res:F64, out:REF<PS>

  LDI   cnt, 1
  LDI   idx, 0
  NEWARR arr, REF<Order>, cnt

  NEW   o1, REF<Order>
  LDI   price, 19.50
  LDI   qty, 3
  SETF  o1.price, price
  SETF  o1.qty, qty
  SETA  arr[idx], o1

  CALLS res = com.example.Billing.sumOrders(arr)
  GETS  out, Sys.out
  CALLV out.println(res)
  RET
ENDPROC

END
```

### Lowering Sample (What `jlasm` Emits)

For `MUL line, p, qd` where `p` is in local slot 5 (`F64`), `qd` in slot 7 (`F64`), and `line` in slot 9 (`F64`):

```text
dload 5
dload 7
dmul
dstore 9
```

The JVM's JIT compiler (C2/Graal) optimizes away the redundant load/store traffic into hardware registers automatically—so JLASM pays zero runtime penalty for its clean register model.

---

## 8. Rust Assembler Architecture & Lowering Pipeline

`jlasm` is a single standalone Rust binary targeting **JVM class file version 61.0 (Java 17)** by default (configurable via `--target`), with minimal crate dependencies (`clap` for CLI, `miniz_oxide` for `.jar`/`.jmod`/`jimage` decompression, and `serde`/`serde_json` for machine-readable diagnostics).

### 8.1 Crate Layout

```text
jlasm/
├── Cargo.toml
└── src/
    ├── main.rs            # CLI: build, check, run, disasm
    ├── lexer.rs           # Line-oriented tokenizer with spans (line/col)
    ├── ast.rs             # Module, DSect, Proc, Stmt, Type, Operand
    ├── parser.rs          # Recursive-descent line parser
    ├── macro_exp.rs       # MACRO/MEND expander with &SYSNDX counter
    ├── sema.rs            # Register slot allocator & type checker
    ├── classpath.rs       # Lightweight .class header reader (jimage/.jmod/.jar/dir)
    ├── emit.rs            # 3-address -> JVM bytecode lowering
    ├── classfile/
    │   ├── mod.rs         # Binary .class encoder & disassembler (big-endian)
    │   ├── cp.rs          # Deduplicating Constant Pool builder
    │   ├── opcodes.rs     # JVM opcode constants
    │   └── stackmap.rs    # Deterministic StackMapTable generator
    └── diag.rs            # Human & JSON error formatting
```

### 8.2 The Empty-Stack `StackMapTable` Advantage

In a general Java compiler, generating `StackMapTable` frames requires a full abstract-interpretation dataflow pass. In JLASM, two invariants make `stackmap.rs` ~80 lines of straightforward Rust:

1. **Zero-init prologue:** Every non-parameter `REG` is initialized to its zero/null value at the start of the `PROC`, so every slot has a known, fixed verification type at every bytecode offset.
2. **Empty stack at labels:** Every JLASM instruction pops everything it pushes before finishing. Therefore:
   - At any normal branch target label (including `pc = 0` when targeted) and at any instruction immediately following an unconditional control transfer (`B`, `RET`, `THROW`, per JVMS §4.10.1.6), the `full_frame` is simply `locals = [all declared register types]`, `stack = []`.
   - At a `CATCH` handler label, the `full_frame` is `locals = [all declared register types]`, `stack = [Object(ExType)]` (immediately consumed by `astore` on the `CATCH Rd` instruction).

### 8.3 Classpath & External Symbol Resolution

To resolve calls like `CALLV out.println(res)` without requiring a running JVM at compile time, `classpath.rs` parses only the constant pool, field table, and method table headers of `.class` files from:
- Any user-supplied `-cp / --classpath` `.jar` files, `.jmod` files, `jimage` archives, or class directories,
- `$JAVA_HOME/lib/modules` (the Java 9+ `jimage` runtime image, present on both JREs and JDK 24+ JEP 493 builds; auto-discovered via `JAVA_HOME` or `java` on `PATH`), or `$JAVA_HOME/jmods/*.jmod` when `lib/modules` is absent, and
- A built-in core JDK signature table as a fallback when no JVM installation is present on the host.

For external classes not available on the classpath, `CALLS`/`CALLV`/`CALLI` also accept an optional explicit return-type hint (`-> VOID` or `-> I32`).

### 8.4 CLI & LLM Verify-and-Fix Loop

- `jlasm check file.jlasm --json` — Runs lexing, macro expansion, and type checking in milliseconds.
- `jlasm build file.jlasm -o out/` — Emits `.class` files (one for the `MODULE` plus one per `DSECT`).
- `jlasm run file.jlasm` — Assembles to a temp directory and invokes `java -Xverify:all` to run the official JVM bytecode verifier and execute `main`.

Errors emit structured JSON with exact source line numbers for 1-shot LLM self-repair:

```json
{
  "status": "error",
  "line": 24,
  "instruction": "ADD total, total, q",
  "message": "Type mismatch: expected F64, got I32 for operand 'q'. Insert CAST before ADD."
}
```

---

## 9. Formal Grammar Summary (EBNF)

Compact enough to feed directly into a parser generator or LLM grammar-constrained decoder:

```ebnf
program     ::= module_hdr import* (dsect | macro)* csect "END"
module_hdr  ::= "MODULE" fqname NEWLINE
import      ::= "IMPORT" ident "=" fqname NEWLINE

dsect       ::= "DSECT" ident NEWLINE field_decl* "ENDSECT" NEWLINE
field_decl  ::= ident ("DS" type | "DC" type literal) NEWLINE

csect       ::= "CSECT" NEWLINE proc*
proc        ::= "PROC" ident "(" param_list? ")" "->" type NEWLINE
                reg_decl* equ_decl* stmt* "ENDPROC" NEWLINE
reg_decl    ::= "REG" ident ":" type ("," ident ":" type)* NEWLINE
equ_decl    ::= ident "EQU" (ident | literal) NEWLINE

stmt        ::= (ident ":")? instruction? NEWLINE
instruction ::= opcode operand_list?
```

---

## 10. Implementation Roadmap (Rust MVP)

- **Phase 1 — Core Assembler (`jlasm` MVP):** Lexer, parser, `sema.rs` slot allocator, `classfile/` binary writer + deduplicating constant pool + empty-stack `StackMapTable` emitter. Supports `MODULE`, `CSECT`, `PROC`, primitives (`I32`, `I64`, `F64`, `STR`), arithmetic, fused branches, and basic `CALLS`/`CALLV`. Goal: assemble and run Fibonacci and `Hello World` on `java -Xverify:all`.
- **Phase 2 — Data, Interop & Exceptions:** `DSECT` class emission, arrays (`NEWARR`/`GETA`/`SETA`/`LEN`), `CAST`/`IS`, `TRY`/`CATCH`/`THROW`, and `classpath.rs` `.jmod`/`.jar` signature resolution.
- **Phase 3 — Macros & AI Benchmark Harness:** `MACRO`/`MEND` preprocessor, `--json` diagnostics, and an automated generate-assemble-verify-run harness comparing LLM accuracy and token efficiency across JLASM, Java, and Jasmin.
