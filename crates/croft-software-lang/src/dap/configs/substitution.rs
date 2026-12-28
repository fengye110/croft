//! `${...}` variables: what they resolve against, and expanding them in a string or a
//! whole configuration, with an unknown one a hard error.

use super::*;

/// The editor state `${...}` variables resolve against.
#[derive(Debug, Clone)]
pub struct SubstCtx {
    pub workspace_folder: PathBuf,
    /// Active editor file; `None` makes `${file}`-family variables error.
    pub file: Option<PathBuf>,
    /// The user's answers to `${input:id}` (#1424), by id.
    pub inputs: BTreeMap<String, String>,
    /// The workspace's folders as `(name, root)`, for
    /// `${workspaceFolder:name}` (#1425).
    pub folders: Vec<(String, PathBuf)>,
}

/// Expand the supported `${...}` variables in `input`. An unknown or
/// unresolvable variable is a hard error naming it — VS Code launches with
/// the literal text and the program fails obscurely; croft refuses loudly
/// instead (issue #250 acceptance).
///
/// Environment variables follow bash's `${NAME}` / `${NAME:-default}` /
/// `${NAME-default}` syntax along with croft's `${env:NAME}` spelling.
pub fn substitute(input: &str, ctx: &SubstCtx) -> Result<String, String> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = closing_brace(after) else {
            // No closing brace: not a variable, keep the text as written.
            out.push_str(&rest[start..]);
            return Ok(out);
        };
        let var = &after[..end];
        out.push_str(&expand_variable(var, ctx)?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The byte offset of the `}` closing the `${` whose body is `after`,
/// matching nested `${...}` references so `${A:-${B}}` keeps its default
/// intact.
fn closing_brace(after: &str) -> Option<usize> {
    let bytes = after.as_bytes();
    let mut depth = 1usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'$' if i + 1 < bytes.len() && bytes[i + 1] == b'{' => {
                depth += 1;
                i += 2;
                continue;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// A shell-style environment variable name: `[A-Za-z_][A-Za-z0-9_]*`.
fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_builtin_var(var: &str) -> bool {
    matches!(
        var,
        "workspaceFolder"
            | "workspaceRoot"
            | "workspaceFolderBasename"
            | "file"
            | "fileBasename"
            | "fileBasenameNoExtension"
            | "fileDirname"
            | "fileExtname"
            | "cwd"
            | "pathSeparator"
    )
}

/// Whether `var` names a bare process environment variable such as `HOME`
/// rather than one of croft's built-in substitutions or an explicit
/// `${env:...}`. Task expansion leaves these to the shell, which is where a
/// task's `${HOME}` has always been expanded; launch configurations resolve
/// them the way bash does.
pub(crate) fn is_bare_env_ref(var: &str) -> bool {
    is_env_name(var) && !is_builtin_var(var)
}

/// Split a bash-style default expression `NAME:-default` (empty counts as
/// unset) or `NAME-default` (only unset counts) into its parts.
fn env_default(expr: &str) -> Option<(&str, bool, &str)> {
    if let Some((name, default)) = expr.split_once(":-") {
        if is_env_name(name) {
            return Some((name, true, default));
        }
        return None;
    }
    if let Some((name, default)) = expr.split_once('-')
        && is_env_name(name)
    {
        return Some((name, false, default));
    }
    None
}

fn expand_env(expr: &str, whole: &str, ctx: &SubstCtx) -> Result<String, String> {
    if let Some((name, empty_is_unset, default)) = env_default(expr) {
        let found = std::env::var(name)
            .ok()
            .filter(|value| !empty_is_unset || !value.is_empty());
        return match found {
            Some(value) => Ok(value),
            None => substitute(default, ctx),
        };
    }
    if !is_env_name(expr) {
        return Err(format!("${{{whole}}}: unsupported substitution variable"));
    }
    std::env::var(expr).map_err(|_| format!("${{{whole}}}: environment variable not set"))
}

pub(super) fn expand_variable(var: &str, ctx: &SubstCtx) -> Result<String, String> {
    let file = || {
        ctx.file
            .as_deref()
            .ok_or_else(|| format!("${{{var}}}: no active file"))
    };
    match var {
        "workspaceFolder" | "workspaceRoot" => {
            Ok(ctx.workspace_folder.to_string_lossy().into_owned())
        }
        "workspaceFolderBasename" => Ok(ctx
            .workspace_folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()),
        "file" => Ok(file()?.to_string_lossy().into_owned()),
        "fileBasename" => Ok(file()?
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()),
        "fileBasenameNoExtension" => Ok(file()?
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()),
        "fileDirname" => Ok(file()?
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()),
        "fileExtname" => Ok(file()?
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default()),
        "cwd" => Ok(ctx.workspace_folder.to_string_lossy().into_owned()),
        "pathSeparator" => Ok(String::from(std::path::MAIN_SEPARATOR_STR)),
        _ => {
            if let Some(id) = var.strip_prefix("input:") {
                return ctx
                    .inputs
                    .get(id.trim())
                    .cloned()
                    .ok_or_else(|| format!("${{{var}}}: no answer for this input"));
            }
            if let Some(expr) = var.strip_prefix("env:") {
                return expand_env(expr, var, ctx);
            }
            // `${workspaceFolder:web}` (#1425): the root of the workspace
            // folder named `web`, as multi-root configurations write it.
            if let Some(name) = var.strip_prefix("workspaceFolder:") {
                return folder_root(&ctx.folders, name)
                    .map(|r| r.to_string_lossy().into_owned())
                    .ok_or_else(|| format!("${{{var}}}: no workspace folder is named \"{name}\""));
            }
            if env_default(var).is_some() || is_env_name(var) {
                return expand_env(var, var, ctx);
            }
            Err(format!("${{{var}}}: unsupported substitution variable"))
        }
    }
}

/// Recursively expand `${...}` in every string of `v` (object values and
/// array elements included), so passthrough fields get substitution too.
pub(super) fn substitute_value(v: &Value, ctx: &SubstCtx) -> Result<Value, String> {
    Ok(match v {
        Value::String(s) => Value::String(substitute(s, ctx)?),
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|x| substitute_value(x, ctx))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| Ok((k.clone(), substitute_value(x, ctx)?)))
                .collect::<Result<_, String>>()?,
        ),
        other => other.clone(),
    })
}
