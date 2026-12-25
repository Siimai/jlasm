use clap::{Parser, Subcommand};
use jlasm::classfile::disassemble_classfile;
use jlasm::diag::{format_diagnostics, Diagnostic, JsonSuccess};
use jlasm::{check_source, compile_source, CompileOptions};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

#[derive(Parser)]
#[command(
    name = "jlasm",
    version,
    about = "HLASM-inspired register-oriented JVM assembler"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Assemble a .jlasm file into JVM .class file(s)
    Build {
        /// Input .jlasm source file
        file: PathBuf,
        /// Output directory for emitted .class files
        #[arg(short, long, default_value = ".")]
        output: PathBuf,
        /// Target JVM release version (e.g. 17 -> classfile 61.0)
        #[arg(long, default_value_t = 17)]
        target: u16,
        /// Additional classpath entries (.jar, .jmod, or directories)
        #[arg(long = "classpath", short = 'c', alias = "cp")]
        classpath: Vec<PathBuf>,
        /// Emit machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
    /// Lex, expand macros, parse, and type-check a .jlasm file without emitting bytecode
    Check {
        /// Input .jlasm source file
        file: PathBuf,
        /// Additional classpath entries (.jar, .jmod, or directories)
        #[arg(long = "classpath", short = 'c', alias = "cp")]
        classpath: Vec<PathBuf>,
        /// Emit machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
    /// Assemble to a temporary directory and execute with `java -Xverify:all`
    Run {
        /// Input .jlasm source file
        file: PathBuf,
        /// Target JVM release version
        #[arg(long, default_value_t = 17)]
        target: u16,
        /// Additional classpath entries
        #[arg(long = "classpath", short = 'c', alias = "cp")]
        classpath: Vec<PathBuf>,
        /// Emit machine-readable JSON on compile errors
        #[arg(long)]
        json: bool,
        /// Arguments forwarded to main(String[] args)
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Disassemble a JVM .class file into readable bytecode and StackMapTable output
    Disasm {
        /// Path to a .class file
        file: PathBuf,
    },
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Commands::Build {
            file,
            output,
            target,
            classpath,
            json,
        } => cmd_build(&file, &output, target, classpath, json),
        Commands::Check {
            file,
            classpath,
            json,
        } => cmd_check(&file, classpath, json),
        Commands::Run {
            file,
            target,
            classpath,
            json,
            args,
        } => cmd_run(&file, target, classpath, json, &args),
        Commands::Disasm { file } => cmd_disasm(&file),
    };
    process::exit(code);
}

fn read_source(file: &Path, json: bool) -> Result<String, i32> {
    fs::read_to_string(file).map_err(|e| {
        let d = Diagnostic::error(0, None, None, format!("Failed to read '{}': {}", file.display(), e));
        if json {
            println!("{}", d.format_json());
        } else {
            eprintln!("{}", d.format_human(&file.display().to_string()));
        }
        1
    })
}

fn write_emitted_classes(out_dir: &Path, classes: &[jlasm::emit::EmittedClass]) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::with_capacity(classes.len());
    for cls in classes {
        let rel = format!("{}.class", cls.internal_name);
        let dest = out_dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create directory '{}': {}", parent.display(), e))?;
        }
        fs::write(&dest, &cls.bytes)
            .map_err(|e| format!("Failed to write '{}': {}", dest.display(), e))?;
        paths.push(dest);
    }
    Ok(paths)
}

fn cmd_check(file: &Path, classpath: Vec<PathBuf>, json: bool) -> i32 {
    let src = match read_source(file, json) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let opts = CompileOptions {
        target_java: 17,
        classpath,
        source_file: file.file_name().and_then(|s| s.to_str()).map(|s| s.to_string()),
    };
    match check_source(&src, &opts) {
        Ok(checked) => {
            let mut classes = vec![checked.internal_name.clone()];
            for d in &checked.dsects {
                classes.push(d.internal_name.clone());
            }
            if json {
                let ok = JsonSuccess {
                    status: "ok",
                    module: checked.fqname,
                    classes,
                };
                println!("{}", serde_json::to_string_pretty(&ok).unwrap());
            } else {
                println!(
                    "ok: {} ({} proc(s), {} dsect(s))",
                    checked.fqname,
                    checked.procs.len(),
                    checked.dsects.len()
                );
            }
            0
        }
        Err(diags) => {
            let msg = format_diagnostics(&diags, &file.display().to_string(), json);
            if json {
                println!("{}", msg);
            } else {
                eprintln!("{}", msg);
            }
            1
        }
    }
}

fn cmd_build(
    file: &Path,
    output: &Path,
    target: u16,
    classpath: Vec<PathBuf>,
    json: bool,
) -> i32 {
    let src = match read_source(file, json) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let opts = CompileOptions {
        target_java: target,
        classpath,
        source_file: file.file_name().and_then(|s| s.to_str()).map(|s| s.to_string()),
    };
    match compile_source(&src, &opts) {
        Ok((checked, classes)) => match write_emitted_classes(output, &classes) {
            Ok(written) => {
                if json {
                    let ok = JsonSuccess {
                        status: "ok",
                        module: checked.fqname,
                        classes: written.iter().map(|p| p.display().to_string()).collect(),
                    };
                    println!("{}", serde_json::to_string_pretty(&ok).unwrap());
                } else {
                    for p in written {
                        println!("wrote {}", p.display());
                    }
                }
                0
            }
            Err(e) => {
                let d = Diagnostic::error(0, None, None, e);
                if json {
                    println!("{}", d.format_json());
                } else {
                    eprintln!("{}", d.format_human(&file.display().to_string()));
                }
                1
            }
        },
        Err(diags) => {
            let msg = format_diagnostics(&diags, &file.display().to_string(), json);
            if json {
                println!("{}", msg);
            } else {
                eprintln!("{}", msg);
            }
            1
        }
    }
}

fn cmd_run(
    file: &Path,
    target: u16,
    classpath: Vec<PathBuf>,
    json: bool,
    args: &[String],
) -> i32 {
    let src = match read_source(file, json) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let opts = CompileOptions {
        target_java: target,
        classpath: classpath.clone(),
        source_file: file.file_name().and_then(|s| s.to_str()).map(|s| s.to_string()),
    };
    let (checked, classes) = match compile_source(&src, &opts) {
        Ok(res) => res,
        Err(diags) => {
            let msg = format_diagnostics(&diags, &file.display().to_string(), json);
            if json {
                println!("{}", msg);
            } else {
                eprintln!("{}", msg);
            }
            return 1;
        }
    };

    let tmp_dir = std::env::temp_dir().join(format!("jlasm-run-{}", process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    if let Err(e) = write_emitted_classes(&tmp_dir, &classes) {
        eprintln!("error: {}", e);
        return 1;
    }

    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut cp_parts = vec![tmp_dir.display().to_string()];
    for p in &classpath {
        cp_parts.push(p.display().to_string());
    }
    let cp_str = cp_parts.join(sep);

    let status = Command::new("java")
        .arg("-Xverify:all")
        .arg("-cp")
        .arg(&cp_str)
        .arg(&checked.fqname)
        .args(args)
        .status();

    let _ = fs::remove_dir_all(&tmp_dir);

    match status {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("error: failed to invoke 'java -Xverify:all': {}", e);
            1
        }
    }
}

fn cmd_disasm(file: &Path) -> i32 {
    let bytes = match fs::read(file) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: failed to read '{}': {}", file.display(), e);
            return 1;
        }
    };
    match disassemble_classfile(&bytes) {
        Ok(text) => {
            print!("{}", text);
            0
        }
        Err(e) => {
            eprintln!("error: failed to disassemble '{}': {}", file.display(), e);
            1
        }
    }
}
