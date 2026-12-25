use serde::Serialize;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub col: usize,
}

impl Span {
    pub fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub status: &'static str,
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instruction: Option<String>,
    pub message: String,
}

impl Diagnostic {
    pub fn error(line: usize, col: Option<usize>, instruction: Option<String>, message: impl Into<String>) -> Self {
        Self {
            status: "error",
            line,
            col,
            instruction,
            message: message.into(),
        }
    }

    pub fn format_human(&self, file: &str) -> String {
        let loc = match self.col {
            Some(c) if c > 0 => format!("{}:{}:{}", file, self.line, c),
            _ => format!("{}:{}", file, self.line),
        };
        match &self.instruction {
            Some(instr) if !instr.trim().is_empty() => {
                format!("error: {}\n  --> {}\n   | {}", self.message, loc, instr.trim())
            }
            _ => format!("error: {}\n  --> {}", self.message, loc),
        }
    }

    pub fn format_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| {
            format!(
                "{{\"status\":\"error\",\"line\":{},\"message\":{:?}}}",
                self.line, self.message
            )
        })
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for Diagnostic {}

#[derive(Debug, Serialize)]
pub struct JsonSuccess {
    pub status: &'static str,
    pub module: String,
    pub classes: Vec<String>,
}

pub fn format_diagnostics(diags: &[Diagnostic], file: &str, json: bool) -> String {
    if json {
        if diags.len() == 1 {
            diags[0].format_json()
        } else {
            serde_json::to_string_pretty(diags).unwrap_or_else(|_| "[]".to_string())
        }
    } else {
        diags
            .iter()
            .map(|d| d.format_human(file))
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}
