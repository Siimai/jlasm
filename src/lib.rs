pub mod ast;
pub mod classfile;
pub mod classpath;
pub mod diag;
pub mod emit;
pub mod lexer;
pub mod macro_exp;
pub mod parser;
pub mod sema;

use crate::classfile::java_version_to_major;
use crate::classpath::Classpath;
use crate::diag::Diagnostic;
use crate::emit::EmittedClass;
use crate::sema::CheckedModule;
use std::path::PathBuf;

pub struct CompileOptions {
    pub target_java: u16,
    pub classpath: Vec<PathBuf>,
    pub source_file: Option<String>,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            target_java: 17,
            classpath: Vec::new(),
            source_file: None,
        }
    }
}

pub fn check_source(source: &str, opts: &CompileOptions) -> Result<CheckedModule, Vec<Diagnostic>> {
    let expanded = macro_exp::expand_macros(source).map_err(|e| vec![e])?;
    let lexed = lexer::lex_lines(&expanded).map_err(|e| vec![e])?;
    let ast = parser::parse_module(&lexed).map_err(|e| vec![e])?;
    let mut cp = Classpath::new(&opts.classpath);
    sema::check_module(&ast, &mut cp)
}

pub fn compile_source(
    source: &str,
    opts: &CompileOptions,
) -> Result<(CheckedModule, Vec<EmittedClass>), Vec<Diagnostic>> {
    let checked = check_source(source, opts)?;
    let major = java_version_to_major(opts.target_java);
    let classes = emit::emit_module(&checked, major, opts.source_file.as_deref())
        .map_err(|e| vec![e])?;
    Ok((checked, classes))
}
