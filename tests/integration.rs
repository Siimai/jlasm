use jlasm::classfile::disassemble_classfile;
use jlasm::classpath::parse_class_header;
use jlasm::diag::format_diagnostics;
use jlasm::{check_source, compile_source, CompileOptions};

#[test]
fn compile_spec_billing_example() {
    let src = include_str!("../examples/billing.jlasm");
    let opts = CompileOptions {
        target_java: 17,
        classpath: vec![],
        source_file: Some("billing.jlasm".to_string()),
    };
    let (checked, classes) = compile_source(src, &opts).expect("billing.jlasm should compile");
    assert_eq!(checked.fqname, "com.example.Billing");
    assert_eq!(classes.len(), 2, "Should emit Billing and Billing$Order");
    assert_eq!(classes[0].internal_name, "com/example/Billing");
    assert_eq!(classes[1].internal_name, "com/example/Billing$Order");

    // Verify both classfiles parse cleanly and disassemble cleanly
    for cls in &classes {
        assert_eq!(&cls.bytes[0..4], &[0xCA, 0xFE, 0xBA, 0xBE]);
        let hdr = parse_class_header(&cls.bytes).expect("valid classfile header");
        assert_eq!(hdr.internal_name, cls.internal_name);
        let dis = disassemble_classfile(&cls.bytes).expect("valid disassembly");
        assert!(dis.contains(&cls.internal_name));
    }

    // Verify Billing disassembly contains expected bytecode & StackMapTable
    let billing_dis = disassemble_classfile(&classes[0].bytes).unwrap();
    assert!(billing_dis.contains("sumOrders([Lcom/example/Billing$Order;)D"));
    assert!(billing_dis.contains("main([Ljava/lang/String;)V"));
    assert!(billing_dis.contains("StackMapTable: (2 frames)"));
    assert!(billing_dis.contains("dmul"));
    assert!(billing_dis.contains("dadd"));
    assert!(billing_dis.contains("i2d"));
    assert!(billing_dis.contains("anewarray"));
    assert!(billing_dis.contains("InnerClasses (1)"));

    // Verify Billing$Order DSECT fields and default <init>()V constructor
    let order_hdr = parse_class_header(&classes[1].bytes).unwrap();
    assert_eq!(order_hdr.fields.len(), 2);
    assert_eq!(order_hdr.fields[0].name, "price");
    assert_eq!(order_hdr.fields[0].descriptor, "D");
    assert_eq!(order_hdr.fields[1].name, "qty");
    assert_eq!(order_hdr.fields[1].descriptor, "I");
    assert_eq!(order_hdr.methods.len(), 1);
    assert_eq!(order_hdr.methods[0].name, "<init>");
    assert_eq!(order_hdr.methods[0].descriptor, "()V");
}

#[test]
fn compile_hello_macro_with_sysndx() {
    let src = include_str!("../examples/hello.jlasm");
    let (_, classes) = compile_source(src, &CompileOptions::default())
        .expect("hello.jlasm with PRINTLN macro should compile");
    assert_eq!(classes.len(), 1);
    let dis = disassemble_classfile(&classes[0].bytes).unwrap();
    assert!(dis.contains("getstatic"));
    assert!(dis.contains("java/lang/System.out:Ljava/io/PrintStream;"));
    assert!(dis.contains("invokevirtual"));
    assert!(dis.contains("java/io/PrintStream.println:(Ljava/lang/String;)V"));
}

#[test]
fn compile_fib_with_equ_and_i64() {
    let src = include_str!("../examples/fib.jlasm");
    let (_, classes) = compile_source(src, &CompileOptions::default())
        .expect("fib.jlasm should compile");
    let dis = disassemble_classfile(&classes[0].bytes).unwrap();
    assert!(dis.contains("fibIter(I)J"));
    assert!(dis.contains("ladd"));
    assert!(dis.contains("if_icmpge"));
    assert!(dis.contains("StackMapTable: (2 frames)"));
    // Ensure StackMapTable emits 1 Long entry per I64 local (not Double/Long + Top!)
    assert!(dis.contains("Long, Long, Long"));
}

#[test]
fn compile_exceptions_try_catch_init_calli_dc() {
    let src = include_str!("../examples/exceptions.jlasm");
    let (_, classes) = compile_source(src, &CompileOptions::default())
        .expect("exceptions.jlasm should compile");
    let dis = disassemble_classfile(&classes[0].bytes).unwrap();
    assert!(dis.contains("VERSION: Ljava/lang/String; = \"0.1\""));
    assert!(dis.contains("Exception table:"));
    assert!(dis.contains("type=java/lang/ArithmeticException"));
    assert!(dis.contains("stack=[Object(java/lang/ArithmeticException)]"));
    assert!(dis.contains("invokeinterface"));
    assert!(dis.contains("java/lang/CharSequence.length:()I"));
    assert!(dis.contains("instanceof"));
    assert!(dis.contains("checkcast"));
    assert!(dis.contains("invokespecial"));
    assert!(dis.contains("java/lang/StringBuilder.<init>:(Ljava/lang/String;)V"));
}

#[test]
fn all_arithmetic_bitwise_shifts_and_float_branches() {
    let src = r#"
MODULE test.Ops

CSECT
PROC math32(a:I32, b:I32) -> I32
  REG r:I32, t:I32
  ADD  r, a, b
  SUB  r, r, b
  MUL  r, r, a
  DIV  r, r, b
  REM  r, r, a
  NEG  r, r
  AND  t, a, b
  OR   t, t, a
  XOR  t, t, b
  SHL  t, t, a
  SHR  t, t, a
  USHR t, t, a
  ADD  r, r, t
  RET  r
ENDPROC

PROC cmpFloat(x:F32, y:F32, p:F64, q:F64, l1:I64, l2:I64) -> I32
  REG res:I32
  BLT x, y, LESS
  BGT p, q, MORE
  BEQ l1, l2, SAME
  LDI res, 0
  RET res
LESS:
  LDI res, -1
  RET res
MORE:
  LDI res, 1
  RET res
SAME:
  LDI res, 2
  RET res
ENDPROC

PROC primArrays(n:I32) -> I32
  REG ia:ARR<I32>, ba:ARR<BYTE>, ca:ARR<CHAR>, da:ARR<F64>
  REG i:I32, iv:I32, bv:BYTE, cv:CHAR, dv:F64, out:I32
  NEWARR ia, I32, n
  NEWARR ba, BYTE, n
  NEWARR ca, CHAR, n
  NEWARR da, F64, n
  LDI i, 0
  LDI iv, 42
  LDI bv, 7
  LDI cv, 'A'
  LDI dv, -0.0
  SETA ia[i], iv
  SETA ba[i], bv
  SETA ca[i], cv
  SETA da[i], dv
  GETA out, ia[i]
  RET out
ENDPROC
END
"#;
    let (_, classes) = compile_source(src, &CompileOptions::default()).expect("ops should compile");
    let dis = disassemble_classfile(&classes[0].bytes).unwrap();
    for expected in [
        "iadd", "isub", "imul", "idiv", "irem", "ineg", "iand", "ior", "ixor", "ishl", "ishr",
        "iushr", "fcmpg", "dcmpl", "lcmp", "newarray", "iastore", "bastore", "castore", "dastore",
        "iaload",
    ] {
        assert!(dis.contains(expected), "Missing opcode '{}'\n{}", expected, dis);
    }
}

#[test]
fn type_mismatch_json_diagnostic() {
    let src = r#"
MODULE test.Bad
CSECT
PROC bad(a:F64, b:I32) -> F64
  REG total:F64
  ADD total, a, b
  RET total
ENDPROC
END
"#;
    let errs = check_source(src, &CompileOptions::default()).expect_err("should fail type check");
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].line, 6);
    assert!(errs[0].message.contains("Type mismatch"));
    assert!(errs[0].message.contains("Insert CAST before ADD"));

    let json = format_diagnostics(&errs, "bad.jlasm", true);
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON diagnostic");
    assert_eq!(parsed["status"], "error");
    assert_eq!(parsed["line"], 6);
}

#[test]
fn equ_register_alias_and_macro_multiple_invocations() {
    let src = r#"
MODULE test.MacroAlias
IMPORT Sys = java.lang.System

MACRO
  LOG2 &A, &B
  GETS  _p_&SYSNDX, Sys.out
  CALLV _p_&SYSNDX.println(&A)
  CALLV _p_&SYSNDX.println(&B)
MEND

CSECT
PROC main(args:ARR<STR>) -> VOID
  REG R0:STR, R1:STR
  FIRST  EQU R0
  SECOND EQU R1
  LDI FIRST, "one"
  LDI SECOND, "two"
  LOG2 FIRST, SECOND
  LOG2 SECOND, FIRST
  RET
ENDPROC
END
"#;
    let (checked, classes) = compile_source(src, &CompileOptions::default())
        .expect("macro + EQU alias should compile");
    // Two LOG2 invocations should allocate two distinct auto-typed `_p_0001` and `_p_0002` slots
    let main_proc = &checked.procs[0];
    assert!(main_proc.slots.iter().any(|s| s.name == "_p_0001"));
    assert!(main_proc.slots.iter().any(|s| s.name == "_p_0002"));
    assert!(disassemble_classfile(&classes[0].bytes).is_ok());
}

#[test]
fn classpath_reads_emitted_classfile_from_dir() {
    let dir = std::env::temp_dir().join("jlasm-test-cp-dir");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // First compile a library module
    let lib_src = r#"
MODULE mylib.MathUtil
CSECT
PROC square(x:I32) -> I32
  REG r:I32
  MUL r, x, x
  RET r
ENDPROC
END
"#;
    let (_, lib_classes) = compile_source(lib_src, &CompileOptions::default()).unwrap();
    let lib_path = dir.join("mylib/MathUtil.class");
    std::fs::create_dir_all(lib_path.parent().unwrap()).unwrap();
    std::fs::write(&lib_path, &lib_classes[0].bytes).unwrap();

    // Now compile a caller module that resolves mylib.MathUtil.square via -cp dir!
    let app_src = r#"
MODULE myapp.Main
IMPORT MU = mylib.MathUtil
CSECT
PROC run(v:I32) -> I32
  REG out:I32
  CALLS out = MU.square(v)
  RET out
ENDPROC
END
"#;
    let opts = CompileOptions {
        target_java: 17,
        classpath: vec![dir.clone()],
        source_file: None,
    };
    let (_, app_classes) = compile_source(app_src, &opts).expect("should resolve from -cp dir");
    let dis = disassemble_classfile(&app_classes[0].bytes).unwrap();
    assert!(dis.contains("mylib/MathUtil.square:(I)I"));

    // And verify wrong argument type fails against the real .class on classpath!
    let bad_app = r#"
MODULE myapp.Bad
IMPORT MU = mylib.MathUtil
CSECT
PROC run(v:F64) -> I32
  REG out:I32
  CALLS out = MU.square(v)
  RET out
ENDPROC
END
"#;
    assert!(check_source(bad_app, &opts).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zero_reg_loop_emits_stackmap_frame_at_pc_zero() {
    let src = r#"
MODULE test.ZeroRegLoop
IMPORT Sys = java.lang.System
IMPORT PS  = java.io.PrintStream
CSECT
PROC gcd(a:I32, b:I32) -> I32
TOP:
  BEQ a, b, DONE
  BGT a, b, SUB_A
  SUB b, b, a
  B TOP
SUB_A:
  SUB a, a, b
  B TOP
DONE:
  RET a
ENDPROC

PROC main(args:ARR<STR>) -> VOID
  REG x:I32, y:I32, g:I32, out:REF<PS>
  LDI x, 48
  LDI y, 18
  CALLS g = test.ZeroRegLoop.gcd(x, y)
  GETS out, Sys.out
  CALLV out.println(g)
  RET
ENDPROC
END
"#;
    let (checked, classes) = compile_source(src, &CompileOptions::default()).unwrap();
    let dis = disassemble_classfile(&classes[0].bytes).unwrap();
    assert!(dis.contains("pc=0: full_frame locals=[Int, Int] stack=[]"));
    let stdout = run_on_jvm(&checked.fqname, &classes, &[]);
    assert_eq!(stdout.trim(), "6");
}

fn run_on_jvm(main_class: &str, classes: &[jlasm::emit::EmittedClass], extra_cp: &[std::path::PathBuf]) -> String {
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("jlasm-jvm-test-{}-{}", std::process::id(), id));
    let _ = std::fs::remove_dir_all(&dir);
    for cls in classes {
        let dest = dir.join(format!("{}.class", cls.internal_name));
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, &cls.bytes).unwrap();
    }
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut cp_parts = vec![dir.display().to_string()];
    for p in extra_cp {
        cp_parts.push(p.display().to_string());
    }
    let output = Command::new("java")
        .arg("-Xverify:all")
        .arg("-cp")
        .arg(cp_parts.join(sep))
        .arg(main_class)
        .output()
        .expect("failed to invoke java");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "java -Xverify:all failed for {}:\nstdout: {}\nstderr: {}",
        main_class,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf8 stdout")
}

#[test]
fn jvm_verify_and_run_all_examples() {
    let cases = [
        (include_str!("../examples/hello.jlasm"), "Hello from JLASM!"),
        (include_str!("../examples/fib.jlasm"), "6765"),
        (include_str!("../examples/billing.jlasm"), "58.5"),
        (include_str!("../examples/exceptions.jlasm"), "0.1\n0\n12"),
    ];
    for (src, expected) in cases {
        let (checked, classes) = compile_source(src, &CompileOptions::default()).unwrap();
        let out = run_on_jvm(&checked.fqname, &classes, &[]);
        assert_eq!(out.trim(), expected);
    }
}

#[test]
fn jvm_verify_throw_catch_nan_i64_shifts_and_wide_slots() {
    // Also exercise >255 local slots (WIDE iload/istore) + THROW/CATCH + NaN F64 branches + I64 shifts!
    let mut extra_regs = String::new();
    for i in 0..260 {
        extra_regs.push_str(&format!("  REG pad_{}:I32\n", i));
    }
    let src = format!(
        r#"
MODULE test.FullRuntime
IMPORT Sys  = java.lang.System
IMPORT PS   = java.io.PrintStream
IMPORT IAE  = java.lang.IllegalArgumentException

CSECT

PROC throwAndCatch(msg:STR) -> STR
  REG ex:REF<IAE>, caught:REF<IAE>, out:STR
  TRY L_START, L_END, IAE -> L_HANDLER
L_START:
  NEW  ex, REF<IAE>
  INIT ex, (msg)
  THROW ex
L_END:
  LDI  out, "unreachable"
  RET  out
L_HANDLER:
  CATCH caught
  CALLV out = caught.getMessage()
  RET  out
ENDPROC

PROC testWideAndShifts() -> I64
{extra_regs}
  REG base:I64, sh:I32, res:I64, wide_var:I32
  LDI  wide_var, 7
  LDI  base, 1L
  LDI  sh, 40
  SHL  res, base, sh
  SHR  res, res, sh
  CAST base, wide_var
  ADD  res, res, base
  RET  res
ENDPROC

PROC testNanBranch() -> I32
  REG zero:F64, nan:F64, res:I32
  LDI  zero, 0.0
  DIV  nan, zero, zero
  BLT  nan, zero, BAD
  BLE  nan, zero, BAD
  BGT  nan, zero, BAD
  BGE  nan, zero, BAD
  BEQ  nan, nan, BAD
  BNE  nan, nan, GOOD
BAD:
  LDI  res, -1
  RET  res
GOOD:
  LDI  res, 1
  RET  res
ENDPROC

PROC main(args:ARR<STR>) -> VOID
  REG out:REF<PS>, m:STR, c:STR, w:I64, nb:I32
  LDI   m, "boom"
  CALLS c = test.FullRuntime.throwAndCatch(m)
  CALLS w = test.FullRuntime.testWideAndShifts()
  CALLS nb = test.FullRuntime.testNanBranch()
  GETS  out, Sys.out
  CALLV out.println(c)
  CALLV out.println(w)
  CALLV out.println(nb)
  RET
ENDPROC

END
"#
    );
    let (checked, classes) = compile_source(&src, &CompileOptions::default()).unwrap();
    let dis = disassemble_classfile(&classes[0].bytes).unwrap();
    assert!(dis.contains("wide "), "Should emit WIDE opcode for slot > 255");
    let out = run_on_jvm(&checked.fqname, &classes, &[]);
    assert_eq!(out.trim(), "boom\n8\n1");
}

#[test]
fn jvm_verify_jar_classpath_resolution() {
    // Build a real compressed .jar containing mylib/Adder.class and verify classpath.rs reads it
    let lib_src = r#"
MODULE mylib.Adder
CSECT
PROC add3(a:I32, b:I32, c:I32) -> I32
  REG t:I32
  ADD t, a, b
  ADD t, t, c
  RET t
ENDPROC
END
"#;
    let (_, lib_classes) = compile_source(lib_src, &CompileOptions::default()).unwrap();
    let jar_path = std::env::temp_dir().join(format!("jlasm-test-lib-{}.jar", std::process::id()));
    let jar_bytes = build_minimal_zip("mylib/Adder.class", &lib_classes[0].bytes);
    std::fs::write(&jar_path, &jar_bytes).unwrap();

    let app_src = r#"
MODULE myapp.UseJar
IMPORT Sys   = java.lang.System
IMPORT PS    = java.io.PrintStream
IMPORT Adder = mylib.Adder
CSECT
PROC main(args:ARR<STR>) -> VOID
  REG a:I32, b:I32, c:I32, sum:I32, out:REF<PS>
  LDI   a, 10
  LDI   b, 20
  LDI   c, 12
  CALLS sum = Adder.add3(a, b, c)
  GETS  out, Sys.out
  CALLV out.println(sum)
  RET
ENDPROC
END
"#;
    let opts = CompileOptions {
        target_java: 17,
        classpath: vec![jar_path.clone()],
        source_file: None,
    };
    let (checked, app_classes) = compile_source(app_src, &opts).expect("resolve method from .jar");
    let out = run_on_jvm(&checked.fqname, &app_classes, &[jar_path.clone()]);
    let _ = std::fs::remove_file(&jar_path);
    assert_eq!(out.trim(), "42");
}

#[test]
fn jvm_verify_jimage_resolution_java_base_and_other_modules() {
    // Exercises classes NOT in built-in fallback:
    // - java.time.LocalDate (in java.base)
    // - java.math.BigInteger (in java.base)
    // - java.util.logging.Level (in java.logging, resolved via /packages/java.util.logging!)
    let src = r#"
MODULE test.JImageInterop
IMPORT Sys   = java.lang.System
IMPORT PS    = java.io.PrintStream
IMPORT LD    = java.time.LocalDate
IMPORT BI    = java.math.BigInteger
IMPORT Level = java.util.logging.Level

CSECT
PROC main(args:ARR<STR>) -> VOID
  REG y:I32, m:I32, d:I32, date:REF<LD>, yr:I32
  REG six:I64, seven:I64, b1:REF<BI>, b2:REF<BI>, prod:REF<BI>
  REG lvl:REF<Level>, lname:STR, out:REF<PS>

  LDI   y, 2026
  LDI   m, 12
  LDI   d, 25
  CALLS date = LD.of(y, m, d)
  CALLV yr = date.getYear()

  LDI   six, 6L
  LDI   seven, 7L
  CALLS b1 = BI.valueOf(six)
  CALLS b2 = BI.valueOf(seven)
  CALLV prod = b1.multiply(b2)

  GETS  lvl, Level.INFO
  CALLV lname = lvl.getName()

  GETS  out, Sys.out
  CALLV out.println(yr)
  CALLV out.println(prod)
  CALLV out.println(lname)
  RET
ENDPROC
END
"#;
    let (checked, classes) = compile_source(src, &CompileOptions::default())
        .expect("should resolve java.time.LocalDate, BigInteger, and java.logging Level from lib/modules");
    let out = run_on_jvm(&checked.fqname, &classes, &[]);
    assert_eq!(out.trim(), "2026\n42\nINFO");

    // Verify strict signature checking against real LocalDate.class from jimage:
    let bad_src = r#"
MODULE test.BadJImage
IMPORT LD = java.time.LocalDate
CSECT
PROC bad() -> VOID
  REG x:I32
  LDI x, 1
  CALLS LD.doesNotExist(x)
  RET
ENDPROC
END
"#;
    let errs = check_source(bad_src, &CompileOptions::default())
        .expect_err("non-existent method on LocalDate must fail when jimage is present");
    assert!(errs[0].message.contains("No matching static method"));
}

fn build_minimal_zip(entry_name: &str, data: &[u8]) -> Vec<u8> {
    let name = entry_name.as_bytes();
    let compressed = miniz_oxide::deflate::compress_to_vec(data, 6);
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    crc ^= 0xFFFF_FFFF;

    let mut out = Vec::new();
    // Local file header
    out.extend_from_slice(b"PK\x03\x04");
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes()); // deflate
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(&compressed);

    let cd_offset = out.len() as u32;
    // Central directory header
    out.extend_from_slice(b"PK\x01\x02");
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(name);

    let cd_size = (out.len() as u32) - cd_offset;
    // EOCD
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}
