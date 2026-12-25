# JLASM User Manual

**JLASM** (*JVM Low-Level Assembler*) is a standalone Rust assembler for a flat, register-oriented, HLASM-inspired assembly language that compiles directly to standard JVM `.class` bytecode.

---

## Table of Contents

1. [Installation & Requirements](#1-installation--requirements)
2. [Quick Start](#2-quick-start)
3. [CLI Reference](#3-cli-reference)
4. [Program Structure & Syntax](#4-program-structure--syntax)
5. [Types, Registers & Aliases](#5-types-registers--aliases)
6. [Instruction Set Reference](#6-instruction-set-reference)
7. [Macros (`MACRO` / `MEND`)](#7-macros-macro--mend)
8. [Java Interop & Classpath Resolution](#8-java-interop--classpath-resolution)
9. [Diagnostics & Troubleshooting](#9-diagnostics--troubleshooting)

---

## 1. Installation & Requirements

### Requirements
- **Building `jlasm`:** Rust toolchain (Edition 2021, `cargo` / `rustc`).
- **Running emitted `.class` files (`jlasm run`):** Any Java 17+ JRE or JDK (`java` on `PATH` or `JAVA_HOME` set). Earlier JVM releases (e.g., Java 8 or 11) are supported via `--target`.
- **Compiling `.jlasm` files (`jlasm check` / `jlasm build`):** No running JVM is required. If a Java 9+ JRE/JDK is present, `jlasm` reads standard-library signatures directly from its `lib/modules` (`jimage`) or `jmods/*.jmod` files; otherwise it uses its built-in core JDK table.

### Building from Source

```bash
cargo build --release
```

The standalone binary is produced at `target/release/jlasm`. Optionally install it into `~/.cargo/bin`:

```bash
cargo install --path .
```

---

## 2. Quick Start

Create a file named `hello.jlasm`:

```text
* My first JLASM program
MODULE  demo.Hello
IMPORT  Sys = java.lang.System
IMPORT  PS  = java.io.PrintStream

CSECT

PROC  main(args:ARR<STR>) -> VOID
  REG   msg:STR, out:REF<PS>
  LDI   msg, "Hello, JVM!"
  GETS  out, Sys.out
  CALLV out.println(msg)
  RET
ENDPROC

END
```

Type-check, assemble, inspect bytecode, and run:

```bash
# Type-check without emitting files
jlasm check hello.jlasm

# Assemble into ./out/demo/Hello.class
jlasm build hello.jlasm -o out/

# Run directly with plain java (no jlasm runtime needed)
java -cp out demo.Hello

# Inspect generated JVM bytecode, constant pool, and StackMapTable
jlasm disasm out/demo/Hello.class

# Or assemble and run in one step under `java -Xverify:all`
jlasm run hello.jlasm
```

---

## 3. CLI Reference

```text
jlasm <COMMAND> [OPTIONS]
```

### `jlasm check`

Lexes, expands macros, parses, and type-checks a `.jlasm` file without writing `.class` files.

```bash
jlasm check <FILE> [OPTIONS]
```

| Option | Description |
| :--- | :--- |
| `-c, --classpath, --cp <PATH>` | Additional classpath entry (`.jar`, `.jmod`, `jimage`, or directory). May be repeated. |
| `--json` | Emit machine-readable JSON status or diagnostics on stdout. |

### `jlasm build`

Assembles a `.jlasm` file into one `.class` file for the `MODULE` plus one `.class` file for each `DSECT`, mirroring the module's package directory structure under `--output`.

```bash
jlasm build <FILE> [OPTIONS]
```

| Option | Default | Description |
| :--- | :--- | :--- |
| `-o, --output <DIR>` | `.` | Output root directory for emitted `.class` files. |
| `--target <VER>` | `17` | Target JVM release (e.g., `8` → 52.0, `11` → 55.0, `17` → 61.0, `21` → 65.0) or raw classfile major version (`>= 45`). |
| `-c, --classpath, --cp <PATH>` | — | Additional classpath entry. May be repeated. |
| `--json` | `false` | Emit machine-readable JSON status or diagnostics. |

### `jlasm run`

Compiles a `.jlasm` file to a temporary directory and executes `java -Xverify:all` on the module's `main(ARR<STR>) -> VOID` entry point, forwarding any arguments after `--`.

```bash
jlasm run <FILE> [OPTIONS] [-- <ARGS>...]
```

| Option | Default | Description |
| :--- | :--- | :--- |
| `--target <VER>` | `17` | Target JVM release version. |
| `-c, --classpath, --cp <PATH>` | — | Additional classpath entry passed to both `jlasm` and `java -cp`. |
| `--json` | `false` | Emit JSON on compile errors. |
| `-- <ARGS>...` | — | Command-line arguments passed to `main(String[] args)`. |

### `jlasm disasm`

Decodes any standard JVM `.class` file and prints its class header, fields (including `ConstantValue`), methods, JVM bytecode instructions, exception table, `StackMapTable` frames, `InnerClasses`, and `SourceFile`.

```bash
jlasm disasm <CLASS_FILE>
```

### Exit Codes & JSON Output

- Exit code `0`: success.
- Exit code `1`: I/O, syntax, semantic, or runtime error.
- With `--json`, success prints:
  ```json
  {
    "status": "ok",
    "module": "com.example.Billing",
    "classes": [
      "com/example/Billing",
      "com/example/Billing$Order"
    ]
  }
  ```
- On error, `--json` prints a diagnostic object (or array of objects if multiple errors occur):
  ```json
  {
    "status": "error",
    "line": 24,
    "instruction": "ADD total, total, q",
    "message": "Type mismatch: expected F64, got I32 for operand 'q'. Insert CAST before ADD."
  }
  ```

---

## 4. Program Structure & Syntax

### Line Anatomy & Comments

JLASM is line-oriented with no fixed column widths:

```text
[LABEL:]  OPCODE  [OPERANDS]  [; inline comment]
```

- `;` starts a line or inline comment.
- `*` as the first non-whitespace character on a line starts a full-line comment (HLASM convention).
- **Case sensitivity:** Opcodes, directives (`MODULE`, `IMPORT`, `DSECT`, `ENDSECT`, `DS`, `DC`, `CSECT`, `PROC`, `ENDPROC`, `REG`, `EQU`, `MACRO`, `MEND`, `END`), built-in type names, and `TRUE`/`FALSE`/`NULL` are **case-insensitive**. Labels, register names, aliases, macro names, and Java class/field/method names are **case-sensitive**.

### Literals

| Type | Examples | Notes |
| :--- | :--- | :--- |
| `I32` | `0`, `42`, `-7`, `0xFF`, `-0x10`, `1_000` | Signed 32-bit decimal or hex; underscores allowed. |
| `I64` | `0L`, `10000000000L`, `-42L`, `0xFFL` | Requires `L` or `l` suffix. |
| `F32` | `3.14f`, `-0.5F`, `1e5f` | Requires `f` or `F` suffix. |
| `F64` | `3.14159`, `-0.0`, `1e10`, `2.5d` | Decimal point, exponent, or `d`/`D` suffix. |
| `BOOL` | `TRUE`, `FALSE` | Case-insensitive. |
| `CHAR` | `'A'`, `'\n'`, `65` | Single-quoted char literal or integer in `0..=65535`. |
| `BYTE` | `7`, `-128`, `127` | Integer literal in `-128..=127`. |
| `STR` | `"hello\n"`, `"quote: \""`, `"\u0041"` | Supports `\n`, `\r`, `\t`, `\\`, `\"`, `\'`, `\0`, `\uXXXX`. |
| References | `NULL` | Assignable to `STR`, `OBJ`, `REF<T>`, `ARR<T>`. |

### Sections

A `.jlasm` file follows this top-level layout:

```text
MODULE  com.example.App
IMPORT  Sys = java.lang.System
IMPORT  PS  = java.io.PrintStream

VERSION DC STR "1.0"          ; optional module-level public static final constant

DSECT   Point                 ; compiles to com/example/App$Point.class
  x     DS F64                ; public double x;
  y     DS F64                ; public double y;
  DIM   DC I32 2              ; public static final int DIM = 2;
ENDSECT

MACRO
  ...
MEND

CSECT

PROC  distanceSq(p:REF<Point>) -> F64
  REG   x:F64, y:F64, x2:F64, y2:F64, sum:F64
  GETF  x, p.x
  GETF  y, p.y
  MUL   x2, x, x
  MUL   y2, y, y
  ADD   sum, x2, y2
  RET   sum
ENDPROC

PROC  main(args:ARR<STR>) -> VOID
  ...
  RET
ENDPROC

END
```

- **`MODULE <fqname>`:** Declares the output `public final` JVM class (e.g., `com.example.App` → `com/example/App.class`). Must be the first directive.
- **`IMPORT <Alias> = <fqname>`:** Binds a short alias to a Java class name for use in `REF<Alias>`, `GETS`, `SETS`, `CALLS`, `NEW`, `IS`, and `TRY`.
- **`DC <Type> <Literal>`:** Declares a `public static final` constant field with a JVM `ConstantValue` attribute. Allowed at module top-level or inside a `DSECT`.
- **`DSECT <Name>` ... `ENDSECT`:** Compiles to a `public static final` nested class (`<Module>$<Name>.class`) with an `InnerClasses` attribute, `public` instance fields (`DS`), `public static final` constants (`DC`), and an automatically generated `public <init>()V` default constructor.
- **`CSECT`:** Begins the code section containing one or more `PROC` definitions.
- **`PROC <name>(<params>) -> <RetType>` ... `ENDPROC`:** Compiles to a `public static` method on the module class. `PROC main(args:ARR<STR>) -> VOID` is the standard JVM entry point.
- **`END`:** Marks end of program.

---

## 5. Types, Registers & Aliases

### Built-in Types

| JLASM Type | JVM Descriptor | Local Slots | Notes |
| :--- | :--- | :---: | :--- |
| `I32` | `I` | 1 | 32-bit signed integer |
| `I64` | `J` | 2 | 64-bit signed integer |
| `F32` | `F` | 1 | 32-bit IEEE 754 float |
| `F64` | `D` | 2 | 64-bit IEEE 754 double |
| `BOOL` | `Z` | 1 | Boolean (`TRUE` / `FALSE`) |
| `BYTE` | `B` | 1 | 8-bit signed integer |
| `CHAR` | `C` | 1 | 16-bit UTF-16 code unit |
| `STR` | `Ljava/lang/String;` | 1 | Alias for `REF<java.lang.String>` |
| `OBJ` | `Ljava/lang/Object;` | 1 | Alias for `REF<java.lang.Object>` |
| `REF<T>` | `L<internal>;` | 1 | Reference to an imported class, `DSECT`, or FQ class name |
| `ARR<T>` | `[<T>` | 1 | JVM array (supports multi-dimensional `ARR<ARR<I32>>`) |
| `VOID` | `V` | 0 | Procedure / call return type only |

### Virtual Registers (`REG`)

- Every procedure parameter and `REG` declaration gets a fixed JVM local variable slot (`I64` and `F64` automatically consume 2 slots; slots > 255 automatically emit JVM `wide` instructions).
- Multiple `REG` lines are allowed at the top of a `PROC`:
  ```text
  REG  i:I32, n:I32
  REG  sum:F64, cur:REF<Order>
  ```
- **Zero-init guarantee:** Every non-parameter register is automatically initialized in the procedure prologue (`0`, `0L`, `0.0f`, `0.0`, or `NULL`). Together with JLASM's empty-stack-between-instructions invariant, this guarantees deterministic `StackMapTable` generation.

### Symbolic Aliases (`EQU`)

Inside a `PROC`, `EQU` defines either a register alias or a constant alias:

```text
REG   R0:I32, R1:I64
IDX   EQU R0       ; register alias — usable anywhere R0 is used
LIMIT EQU 100      ; constant alias — usable as the immediate in LDI
```

### Auto-Typed Macro Temporaries (`_...`)

A destination register whose name starts with `_` does **not** need a `REG` declaration; `jlasm` infers its type from the first instruction that writes to it (e.g., `GETS`, `CALLS`, `LDI`, `ADD`) and allocates a zero-initialized local slot automatically. This is designed primarily for hygienic macro temporaries like `_out_&SYSNDX`.

---

## 6. Instruction Set Reference

All arithmetic, memory, and branch instructions are type-dispatched automatically from register types.

### 6.1 Data Movement & Memory

| Instruction | Syntax | Description |
| :--- | :--- | :--- |
| `LDI` | `LDI Rd, <lit \| const_equ>` | Load immediate literal or `EQU` constant into `Rd`. |
| `MOV` | `MOV Rd, Rs` | Copy `Rs` into `Rd` (exact type match or subtype-to-supertype reference, e.g., `STR` → `OBJ`). |
| `NEW` | `NEW Rd, <Type>` | Allocate instance of `<Type>` (e.g., `REF<Order>` or `Order`) and invoke `<init>()V`. When followed in the same basic block by `INIT Rd, (...)`, constructor invocation is deferred and fused into `INIT`. |
| `INIT` | `INIT Robj, (a1, ...)` | Allocate and invoke a parameterized constructor (`invokespecial <init>`), storing the initialized object into `Robj`. |
| `NEWARR` | `NEWARR Rd, <ElemType>, Rlen` | Allocate a primitive (`newarray`) or reference (`anewarray`) array of length `Rlen` (`I32`). |
| `GETF` | `GETF Rd, Robj.field` | Read instance field (`getfield`). |
| `SETF` | `SETF Robj.field, Rs` | Write instance field (`putfield`). |
| `GETS` | `GETS Rd, Class.field` | Read static field (`getstatic`). |
| `SETS` | `SETS Class.field, Rs` | Write static field (`putstatic`). |
| `GETA` | `GETA Rd, Rarr[Ridx]` | Read array element at `Ridx` (`I32`). |
| `SETA` | `SETA Rarr[Ridx], Rs` | Write `Rs` to array element at `Ridx` (`I32`). |
| `LEN` | `LEN Rd, Rarr` | Store array length into `Rd` (`I32`). |

**Constructing objects with arguments:**

```text
IMPORT SB = java.lang.StringBuilder
...
REG  sb:REF<SB>, prefix:STR
NEW  sb, REF<SB>
LDI  prefix, "hello"
INIT sb, (prefix)        ; emits: new StringBuilder; dup; aload prefix; invokespecial <init>(String)V; astore sb
```

### 6.2 Arithmetic & Bitwise (3-Address)

| Instruction | Syntax | Valid Types | Description |
| :--- | :--- | :--- | :--- |
| `ADD` | `ADD Rd, Ra, Rb` | `I32`, `I64`, `F32`, `F64` | `Rd = Ra + Rb` |
| `SUB` | `SUB Rd, Ra, Rb` | `I32`, `I64`, `F32`, `F64` | `Rd = Ra - Rb` |
| `MUL` | `MUL Rd, Ra, Rb` | `I32`, `I64`, `F32`, `F64` | `Rd = Ra * Rb` |
| `DIV` | `DIV Rd, Ra, Rb` | `I32`, `I64`, `F32`, `F64` | `Rd = Ra / Rb` |
| `REM` | `REM Rd, Ra, Rb` | `I32`, `I64`, `F32`, `F64` | `Rd = Ra % Rb` |
| `NEG` | `NEG Rd, Ra` | `I32`, `I64`, `F32`, `F64` | `Rd = -Ra` |
| `AND` | `AND Rd, Ra, Rb` | `I32`, `I64`, `BOOL` | Bitwise / logical AND |
| `OR` | `OR Rd, Ra, Rb` | `I32`, `I64`, `BOOL` | Bitwise / logical OR |
| `XOR` | `XOR Rd, Ra, Rb` | `I32`, `I64`, `BOOL` | Bitwise / logical XOR |
| `SHL` | `SHL Rd, Ra, Rb` | `Ra`: `I32`/`I64`, `Rb`: `I32` | Shift left (`ishl` / `lshl`) |
| `SHR` | `SHR Rd, Ra, Rb` | `Ra`: `I32`/`I64`, `Rb`: `I32` | Arithmetic shift right (`ishr` / `lshr`) |
| `USHR` | `USHR Rd, Ra, Rb` | `Ra`: `I32`/`I64`, `Rb`: `I32` | Logical shift right (`iushr` / `lushr`) |

> **Note:** All operands to arithmetic and bitwise ops must have matching types; use `CAST` explicitly when mixing types (e.g., `I32` and `F64`). For shift instructions on `I64`, the shift amount `Rb` must be `I32` (matching JVM `lshl`/`lshr`/`lushr`).

### 6.3 Conversions & Type Checks

| Instruction | Syntax | Description |
| :--- | :--- | :--- |
| `CAST` | `CAST Rd, Rs` | Primitive conversion (`i2d`, `l2i`, `i2b`, etc.) when both are primitive, or `checkcast` when both are reference types. Target type is inferred from `Rd`'s declaration. |
| `IS` | `IS Rd, Rs, <Type>` | `instanceof` check on reference `Rs`; writes `BOOL` result to `Rd`. |

### 6.4 Control Flow

| Instruction | Syntax | Description |
| :--- | :--- | :--- |
| `B` | `B LABEL` | Unconditional branch (`goto`). |
| `BEQ` | `BEQ Ra, Rb, LABEL` | Branch if `Ra == Rb` (primitives or reference identity `if_acmpeq`). |
| `BNE` | `BNE Ra, Rb, LABEL` | Branch if `Ra != Rb` (primitives or reference identity `if_acmpne`). |
| `BLT` | `BLT Ra, Rb, LABEL` | Branch if `Ra < Rb` (numeric types). |
| `BLE` | `BLE Ra, Rb, LABEL` | Branch if `Ra <= Rb` (numeric types). |
| `BGT` | `BGT Ra, Rb, LABEL` | Branch if `Ra > Rb` (numeric types). |
| `BGE` | `BGE Ra, Rb, LABEL` | Branch if `Ra >= Rb` (numeric types). |
| `BNULL` | `BNULL Ra, LABEL` | Branch if reference `Ra == NULL` (`ifnull`). |
| `BNNULL` | `BNNULL Ra, LABEL` | Branch if reference `Ra != NULL` (`ifnonnull`). |

> **IEEE 754 `NaN` behavior:** For `F32`/`F64`, `jlasm` emits `fcmpg`/`dcmpg` for `BLT`/`BLE` and `fcmpl`/`dcmpl` for `BGT`/`BGE`/`BEQ`/`BNE`, so any ordered comparison or `BEQ` involving `NaN` does **not** branch, while `BNE` with `NaN` **does** branch.

### 6.5 Calls & Returns

| Instruction | Syntax | Description |
| :--- | :--- | :--- |
| `CALLS` | `CALLS [Rd =] Class.method(a1, ...) [-> RetType]` | Static call (`invokestatic`). |
| `CALLV` | `CALLV [Rd =] Robj.method(a1, ...) [-> RetType]` | Virtual call (`invokevirtual`). |
| `CALLI` | `CALLI [Rd =] Robj.method(a1, ...) [-> RetType]` | Interface call (`invokeinterface`). |
| `RET` | `RET [Rs]` | Return from procedure (`return` for `VOID`, or `<t>return` with `Rs`). |

- **Discarding return values:** Calling a non-`VOID` method without `Rd =` (e.g., `CALLV sb.append(x)`) is allowed; `jlasm` automatically emits `pop` or `pop2` to keep the operand stack empty.
- **Explicit return hints (`-> RetType`):** Optional when the target class is on the classpath; useful when calling classes not present at compile time.

### 6.6 Exception Handling

| Instruction | Syntax | Description |
| :--- | :--- | :--- |
| `TRY` | `TRY L_START, L_END, <ExType> -> L_HANDLER` | Registers a JVM exception table entry covering `[L_START, L_END)` for `<ExType>` jumping to `L_HANDLER`. Emits no bytecode itself. |
| `CATCH` | `CATCH Rd` | First instruction at `L_HANDLER`; pops the thrown exception into `Rd` (`astore`). |
| `THROW` | `THROW Rs` | Throws exception reference `Rs` (`athrow`). |

Example:

```text
IMPORT Arith = java.lang.ArithmeticException

PROC  safeDiv(a:I32, b:I32) -> I32
  REG   res:I32, ex:REF<Arith>, zero:I32
  TRY   L_TRY, L_END, Arith -> L_CATCH

L_TRY:
  DIV   res, a, b
L_END:
  RET   res

L_CATCH:
  CATCH ex
  LDI   zero, 0
  RET   zero
ENDPROC
```

---

## 7. Macros (`MACRO` / `MEND`)

JLASM supports hygienic text macros expanded prior to parsing:

```text
MACRO
  PRINTLN &MSG
  GETS    _out_&SYSNDX, Sys.out
  CALLV   _out_&SYSNDX.println(&MSG)
MEND
```

- **Parameters:** Prefixed with `&` (e.g., `&MSG`, `&A, &B`). Single-line headers (`MACRO PRINTLN &MSG`) are also accepted.
- **`&SYSNDX`:** Expands to a unique zero-padded 4-digit counter (`0001`, `0002`, ...) per macro invocation, avoiding collisions in generated labels (`LOOP_&SYSNDX:`) and `_`-prefixed temporary registers (`_tmp_&SYSNDX`).
- **Invocation labels:** A label on a macro call (`MY_LBL: PRINTLN msg`) is preserved right before the expanded body.
- **Nesting:** Macros may invoke other macros up to a nesting depth of 64.

---

## 8. Java Interop & Classpath Resolution

### Symbol Lookup Order

When resolving external fields, methods, and class hierarchies, `jlasm` searches in this order:

1. **Current module & its `DSECT`s** (local `PROC`s, `DS` fields, `DC` constants).
2. **User `-cp` / `--classpath` entries** — supports class directories, `.jar`/`.zip` files, `.jmod` files, and `jimage` files.
3. **JDK runtime modules** — auto-discovered from `$JAVA_HOME` (or by resolving `java` on `PATH`):
   - `$JAVA_HOME/lib/modules` (Java 9+ `jimage`, present on both JREs and JDK 24+ JEP 493 builds), reading only the compact index tables and lazily loading `.class` headers on demand.
   - `$JAVA_HOME/jmods/*.jmod` if `lib/modules` is absent.
4. **Built-in core JDK fallback** — covers common `java.lang`, `java.io`, and `java.util` classes when no JVM installation is present at compile time.
5. **Explicit `-> RetType` hint / destination-type synthesis** — if a class is absent from all classpath sources.

### Running Compiled `.class` Files with Plain `java`

Emitted `.class` files are standard JVM bytecode with **zero JLASM runtime dependencies**. Once built, they do not need `jlasm` installed to run:

```bash
jlasm build examples/billing.jlasm -o out/
java -cp out com.example.Billing
```

They can also be packaged into standard `.jar` archives and executed or imported by Java, Kotlin, Scala, or any other JVM language. The only requirement is that the runtime JVM version is greater than or equal to `--target` (default Java 17; pass `--target 8`, `--target 11`, etc. when targeting older JVMs).

### Calling JLASM from Java (and Vice Versa)

- `MODULE com.example.Billing` compiles to `public final class Billing` in package `com.example`.
- `PROC sumOrders(orders:ARR<REF<Order>>) -> F64` compiles to `public static double sumOrders(Billing.Order[] orders)`.
- `DSECT Order` compiles to `public static final class Billing.Order` (`com/example/Billing$Order.class`) with `public` fields and a `public Order()` constructor.
- Multi-module JLASM projects work directly by building library modules first and passing their output directory or `.jar` via `-cp`:
  ```bash
  jlasm build math_util.jlasm -o build/
  jlasm run app.jlasm -cp build/
  ```

---

## 9. Diagnostics & Troubleshooting

| Error | Cause & Fix |
| :--- | :--- |
| `Type mismatch: expected F64, got I32 for operand 'q'. Insert CAST before ADD.` | Operands to arithmetic/bitwise ops must have identical types. Declare a register of the target type and convert with `CAST`. |
| `Shift amount 's' for SHL must be I32, got I64` | JVM `lshl`/`lshr`/`lushr` take an `I32` shift count. Use an `I32` register or `CAST` the shift count to `I32`. |
| `Undeclared register 'x'` | Add `x:<Type>` to a `REG` line at the top of the `PROC` (or prefix macro temporaries with `_`). |
| `No matching static method '...' found` | The class was found on the classpath, but no overload matches the argument types. Check argument types or inspect the target class. |
| `PROC 'foo' with return type I32 must end with RET, THROW, or B` | Non-`VOID` procedures must end with an explicit terminator so bytecode cannot fall off the end of the method. |
| `Invalid TRY range: start label ... must precede end label ...` | Ensure `L_START:` appears strictly before `L_END:` with at least one instruction between them. |

### Inspecting Bytecode with `jlasm disasm`

If you want to verify slot assignments, constant pool entries, exception ranges, or `StackMapTable` frames:

```bash
jlasm build examples/billing.jlasm -o out/
jlasm disasm out/com/example/Billing.class
```

See the bundled examples in `examples/` (`hello.jlasm`, `fib.jlasm`, `billing.jlasm`, `exceptions.jlasm`) for complete working programs.
