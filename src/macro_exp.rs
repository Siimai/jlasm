use crate::diag::Diagnostic;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct SourceLine {
    pub line_num: usize,
    pub text: String,
}

#[derive(Debug, Clone)]
struct MacroDef {
    name: String,
    params: Vec<String>,
    body: Vec<String>,
    def_line: usize,
}

const MAX_EXPANSION_DEPTH: usize = 64;

/// Strip `; ...` comments outside string literals, and treat full-line `*` comments as empty.
fn strip_comment(line: &str) -> &str {
    let trimmed = line.trim_start();
    if trimmed.starts_with('*') || trimmed.starts_with(';') {
        return "";
    }
    let mut in_str = false;
    let mut escape = false;
    for (idx, ch) in line.char_indices() {
        if in_str {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
        } else if ch == '"' {
            in_str = true;
        } else if ch == ';' {
            return &line[..idx];
        }
    }
    line
}

/// Split macro argument list by commas (respecting string literals and nested parens/brackets/angles).
fn split_macro_args(s: &str) -> Vec<String> {
    let s = s.trim();
    if s.is_empty() {
        return Vec::new();
    }
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut escape = false;
    let mut depth = 0usize;

    for ch in s.chars() {
        if in_str {
            cur.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
        } else {
            match ch {
                '"' => {
                    in_str = true;
                    cur.push(ch);
                }
                '(' | '[' | '<' => {
                    depth += 1;
                    cur.push(ch);
                }
                ')' | ']' | '>' => {
                    depth = depth.saturating_sub(1);
                    cur.push(ch);
                }
                ',' if depth == 0 => {
                    args.push(cur.trim().to_string());
                    cur.clear();
                }
                _ => cur.push(ch),
            }
        }
    }
    if !cur.trim().is_empty() || !args.is_empty() {
        args.push(cur.trim().to_string());
    }
    args
}

/// Parse macro prototype line: `NAME &P1, &P2` or `NAME &P1 &P2`.
fn parse_macro_header(line: &str, line_num: usize) -> Result<(String, Vec<String>), Diagnostic> {
    let code = strip_comment(line).trim();
    let mut parts = code.splitn(2, char::is_whitespace);
    let name = parts
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return Err(Diagnostic::error(
            line_num,
            None,
            Some(line.to_string()),
            "Expected macro name after MACRO directive",
        ));
    }
    let rest = parts.next().unwrap_or("").trim();
    let mut params = Vec::new();
    if !rest.is_empty() {
        for raw in rest.split(|c: char| c == ',' || c.is_whitespace()) {
            let p = raw.trim();
            if p.is_empty() {
                continue;
            }
            if !p.starts_with('&') || p.len() < 2 {
                return Err(Diagnostic::error(
                    line_num,
                    None,
                    Some(line.to_string()),
                    format!("Macro parameter '{}' must start with '&'", p),
                ));
            }
            params.push(p.to_string());
        }
    }
    Ok((name, params))
}

/// Expand all MACRO/MEND definitions and macro invocations in the source text.
pub fn expand_macros(source: &str) -> Result<Vec<SourceLine>, Diagnostic> {
    let raw_lines: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l))
        .collect();

    let mut macros: HashMap<String, MacroDef> = HashMap::new();
    let mut pass1_lines: Vec<SourceLine> = Vec::new();

    let mut i = 0;
    while i < raw_lines.len() {
        let (line_num, line) = raw_lines[i];
        let code = strip_comment(line).trim();
        let first_word = code.split_whitespace().next().unwrap_or("");

        if first_word.eq_ignore_ascii_case("MACRO") {
            let rest_on_same_line = code[first_word.len()..].trim();
            let (name, params) = if !rest_on_same_line.is_empty() {
                parse_macro_header(rest_on_same_line, line_num)?
            } else {
                i += 1;
                while i < raw_lines.len() && strip_comment(raw_lines[i].1).trim().is_empty() {
                    i += 1;
                }
                if i >= raw_lines.len() {
                    return Err(Diagnostic::error(
                        line_num,
                        None,
                        Some(line.to_string()),
                        "Unexpected end of file inside MACRO definition",
                    ));
                }
                parse_macro_header(raw_lines[i].1, raw_lines[i].0)?
            };

            let mut body = Vec::new();
            let mut found_mend = false;
            i += 1;
            while i < raw_lines.len() {
                let (_, body_line) = raw_lines[i];
                let body_code = strip_comment(body_line).trim();
                if body_code.eq_ignore_ascii_case("MEND") {
                    found_mend = true;
                    break;
                }
                body.push(body_line.to_string());
                i += 1;
            }
            if !found_mend {
                return Err(Diagnostic::error(
                    line_num,
                    None,
                    Some(line.to_string()),
                    format!("Unterminated MACRO '{}' (missing MEND)", name),
                ));
            }
            macros.insert(
                name.clone(),
                MacroDef {
                    name,
                    params,
                    body,
                    def_line: line_num,
                },
            );
            i += 1;
            continue;
        }

        pass1_lines.push(SourceLine {
            line_num,
            text: line.to_string(),
        });
        i += 1;
    }

    if macros.is_empty() {
        return Ok(pass1_lines);
    }

    let mut sysndx: usize = 0;
    let mut out = Vec::with_capacity(pass1_lines.len());
    for sl in pass1_lines {
        expand_line(&sl, &macros, &mut sysndx, 0, &mut out)?;
    }
    Ok(out)
}

fn expand_line(
    sl: &SourceLine,
    macros: &HashMap<String, MacroDef>,
    sysndx: &mut usize,
    depth: usize,
    out: &mut Vec<SourceLine>,
) -> Result<(), Diagnostic> {
    if depth > MAX_EXPANSION_DEPTH {
        return Err(Diagnostic::error(
            sl.line_num,
            None,
            Some(sl.text.clone()),
            "Maximum macro expansion depth exceeded (possible recursive macro)",
        ));
    }

    let code = strip_comment(&sl.text).trim();
    if code.is_empty() {
        out.push(sl.clone());
        return Ok(());
    }

    // Check optional leading `LABEL:`
    let (label_opt, rest) = if let Some(first_tok) = code.split_whitespace().next() {
        if first_tok.ends_with(':') && first_tok.len() > 1 {
            (Some(first_tok), code[first_tok.len()..].trim())
        } else {
            (None, code)
        }
    } else {
        (None, code)
    };

    let mut parts = rest.splitn(2, char::is_whitespace);
    let opcode = parts.next().unwrap_or("");
    let args_str = parts.next().unwrap_or("").trim();

    if let Some(mdef) = macros.get(opcode) {
        let args = split_macro_args(args_str);
        if args.len() != mdef.params.len() {
            return Err(Diagnostic::error(
                sl.line_num,
                None,
                Some(sl.text.clone()),
                format!(
                    "Macro '{}' (defined at line {}) expects {} argument(s), got {}",
                    mdef.name,
                    mdef.def_line,
                    mdef.params.len(),
                    args.len()
                ),
            ));
        }

        *sysndx += 1;
        let ndx_str = format!("{:04}", *sysndx);

        if let Some(lbl) = label_opt {
            out.push(SourceLine {
                line_num: sl.line_num,
                text: lbl.to_string(),
            });
        }

        // Build replacement pairs sorted by descending length so `&A1` replaces before `&A`.
        let mut pairs: Vec<(&str, &str)> = mdef
            .params
            .iter()
            .zip(args.iter())
            .map(|(p, a)| (p.as_str(), a.as_str()))
            .collect();
        pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

        for body_line in &mdef.body {
            let mut expanded = body_line.replace("&SYSNDX", &ndx_str);
            for (p, a) in &pairs {
                expanded = expanded.replace(p, a);
            }
            let child = SourceLine {
                line_num: sl.line_num,
                text: expanded,
            };
            expand_line(&child, macros, sysndx, depth + 1, out)?;
        }
        return Ok(());
    }

    out.push(sl.clone());
    Ok(())
}
