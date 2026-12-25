# jlasm

HLASM-inspired register-oriented JVM assembler written in Rust.

- **User Manual:** [MANUAL.md](MANUAL.md)
- **Language & Architecture Spec:** [SPEC.md](SPEC.md)

## Usage

```bash
# Build the assembler
cargo build --release

# Type-check a .jlasm source file (supports --json for machine-readable diagnostics)
jlasm check examples/billing.jlasm --json

# Assemble into JVM .class file(s)
jlasm build examples/billing.jlasm -o out/

# Disassemble an emitted .class file (bytecode, exception table, StackMapTable)
jlasm disasm out/com/example/Billing.class

# Assemble and execute via `java -Xverify:all`
jlasm run examples/billing.jlasm
```

## Examples

- `examples/hello.jlasm` — Hello World using an HLASM-style `MACRO`/`MEND` with `&SYSNDX`
- `examples/fib.jlasm` — Iterative Fibonacci with `I64` registers and `EQU` constant aliases
- `examples/billing.jlasm` — Complete worked `DSECT` + array + `F64` example from `SPEC.md`
- `examples/exceptions.jlasm` — `TRY`/`CATCH`, `INIT`, `CAST`, `IS`, `CALLI`, and `DC` constants
