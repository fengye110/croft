//! `launch.json` 中的 `$(...)` 指令：`getstring` / `choice` 需要向用户收集输入，
//! `readfile` / `shell` 在启动解析配置时自动求值。
//!
//! 指令直接写在配置字符串里，例如：
//!
//! ```text
//! "$(getstring "serial" timeout=4 default="11")"
//! "$(choice "mode" "opt1 | opt2 | opt3")"
//! "$(readfile "data/version.txt" default="xx")"
//! "$(shell "printf hi" timeout=10 default="yy")"
//! ```
//!
//! 启动配置前把所有需要用户输入的指令收集起来交给用户一次性输入，再把
//! 答案填回原来的位置；相同的交互指令按原文去重，只问一次并替换它出现的
//! 每一处。`DebugConfig::directives()` 只返回这些输入指令，但会解析并校验
//! 配置里所有 `$(...)` 指令的语法（包括自动求值的 `readfile` / `shell`）。
//! `Directive::raw` 作为交互指令的收集与回答键，并用于报错时指明原文；
//! 自动指令的结果按展开后的参数缓存（见 `evaluate.rs`）。

use std::time::Duration;

use super::*;

/// 一条解析后的 `$(...)` 指令；`raw` 是配置里完整的 `$(...)` 原文，作为
/// 交互指令的收集与回答键，并在自动求值失败时用于错误信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    pub raw: String,
    pub kind: DirectiveKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectiveKind {
    GetString {
        prompt: String,
        default: Option<String>,
        timeout: Option<Duration>,
    },
    Choice {
        prompt: String,
        options: Vec<String>,
        default: Option<String>,
        timeout: Option<Duration>,
    },
    /// `$(readfile 路径 default="回退")`：启动解析配置时读取文件内容。
    ReadFile {
        path: String,
        default: Option<String>,
    },
    /// `$(shell "命令" timeout=秒 default="回退")`：启动解析配置时执行
    /// shell 命令并取 stdout。
    Shell {
        command: String,
        timeout: Option<Duration>,
        default: Option<String>,
    },
}

impl Directive {
    /// 是否需要进入统一输入页面询问用户；`readfile` / `shell` 在解析配置时
    /// 自动求值，不询问用户。
    pub fn is_input(&self) -> bool {
        matches!(
            self.kind,
            DirectiveKind::GetString { .. } | DirectiveKind::Choice { .. }
        )
    }
}

impl DebugConfig {
    /// 当前配置里需要向用户询问的 `$(getstring ...)` / `$(choice ...)` 指令，
    /// 按出现顺序去重；同时校验配置里所有 `$(...)` 指令（包括自动求值的
    /// `readfile` / `shell`）的语法。Cortex-M3 配置只允许 `${...}` 变量，
    /// 任何 `$()` 指令在收集输入前直接拒绝，避免打开输入页面或触发自动动作。
    pub fn directives(&self) -> Result<Vec<Directive>, String> {
        if self.type_name == "cortex-m3" && self.raw.values().any(contains_directive) {
            return Err(CORTEX_M3_DIRECTIVE_ERROR.to_string());
        }
        if self.type_name == "write-flash" && self.raw.values().any(contains_directive) {
            return Err(WRITE_FLASH_DIRECTIVE_ERROR.to_string());
        }
        let mut out = Vec::new();
        for (key, value) in &self.raw {
            // name/type/request 在解析配置时已经固定，不参与 raw 替换。
            if matches!(key.as_str(), "name" | "type" | "request") {
                continue;
            }
            collect_in_value(value, &mut out)?;
        }
        Ok(out)
    }
}

/// 递归收集 `value` 里所有需要用户输入的指令；同一原文只保留首次出现。
/// 所有 `$(...)` 指令都会被解析，因此这里也会校验 `readfile` / `shell` 的
/// 参数语法。
pub fn collect_in_value(value: &Value, out: &mut Vec<Directive>) -> Result<(), String> {
    match value {
        Value::String(text) => collect_in_str(text, out),
        Value::Array(items) => {
            for item in items {
                collect_in_value(item, out)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for item in map.values() {
                collect_in_value(item, out)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Cortex-M3 配置里出现 `$()` 指令时的拒绝信息；输入收集与 `resolve` 的
/// M3 早退检查共用。
pub(super) const CORTEX_M3_DIRECTIVE_ERROR: &str =
    "Cortex-M3 accepts only direct firmware attach (no $(...) directives in configuration strings)";

/// `write-flash` 配置沿用 Cortex-M3 的 `$()` 指令限制。
pub(super) const WRITE_FLASH_DIRECTIVE_ERROR: &str =
    "write-flash does not allow $(...) directives in configuration strings";

/// 递归检查 `value` 的任意字符串中是否出现 `$(` 指令标记；不解析、不执行。
/// Cortex-M3 在通用求值前用它在所有字段（含允许字段）拒绝 `$()` 指令。
pub(super) fn contains_directive(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains("$("),
        Value::Array(items) => items.iter().any(contains_directive),
        Value::Object(map) => map.values().any(contains_directive),
        _ => false,
    }
}

/// 扫描 `text` 中每个 `$()` 指令并用 `replace` 的返回值替换，其余文本原样
/// 保留。只解析原始文本里的指令，替换结果不会被再次扫描。
pub(super) fn rewrite_str(
    text: &str,
    mut replace: impl FnMut(&Directive) -> Result<String, String>,
) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("$(") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = directive_end(after)?;
        let raw = &rest[start..start + 2 + end + 1];
        let directive = parse_directive(raw)?;
        out.push_str(&replace(&directive)?);
        rest = &rest[start + 2 + end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn collect_in_str(text: &str, out: &mut Vec<Directive>) -> Result<(), String> {
    rewrite_str(text, |directive| {
        if directive.is_input() && !out.iter().any(|existing| existing.raw == directive.raw) {
            out.push(directive.clone());
        }
        Ok(String::new())
    })
    .map(|_| ())
}

/// 找到 `$(` 对应的 `)`（相对于开括号之后的字节位置），跳过引号内的内容。
fn directive_end(after_open: &str) -> Result<usize, String> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in after_open.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match quote {
            Some(q) => {
                if c == '\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                ')' => return Ok(i),
                _ => {}
            },
        }
    }
    Err(String::from("unclosed $( input directive"))
}

/// 把指令内部按空白切成参数；单/双引号包住的字符串保留其中的空白，并
/// 允许用反斜杠转义引号或反斜杠。`key="value"` 这种写法会拼成一个参数。
fn tokenize(body: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        if next == q || next == '\\' {
                            cur.push(next);
                        } else {
                            cur.push('\\');
                            cur.push(next);
                        }
                    } else {
                        cur.push('\\');
                    }
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                    in_token = true;
                } else if c.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                } else {
                    cur.push(c);
                    in_token = true;
                }
            }
        }
    }
    if quote.is_some() {
        return Err(String::from("unclosed quote in input directive"));
    }
    if in_token {
        tokens.push(cur);
    }
    Ok(tokens)
}

fn parse_directive(raw: &str) -> Result<Directive, String> {
    let body = &raw[2..raw.len().saturating_sub(1)];
    let tokens = tokenize(body)?;
    let Some((command, args)) = tokens.split_first() else {
        return Err(String::from("empty $( input directive"));
    };
    let kind = match command.as_str() {
        "getstring" => parse_getstring(args)?,
        "choice" => parse_choice(args)?,
        "readfile" => parse_readfile(args)?,
        "shell" => parse_shell(args)?,
        other => return Err(format!("unknown input directive \"{other}\"")),
    };
    Ok(Directive {
        raw: raw.to_string(),
        kind,
    })
}

fn parse_getstring(args: &[String]) -> Result<DirectiveKind, String> {
    let Some(prompt) = args.first() else {
        return Err(String::from("getstring expects a prompt string"));
    };
    let mut default = None;
    let mut timeout = None;
    for token in &args[1..] {
        if let Some(value) = token.strip_prefix("timeout=") {
            timeout = Some(parse_timeout(value)?);
        } else if let Some(value) = token.strip_prefix("default=") {
            default = Some(value.to_string());
        } else {
            return Err(format!("getstring: unexpected argument \"{token}\""));
        }
    }
    Ok(DirectiveKind::GetString {
        prompt: prompt.clone(),
        default,
        timeout,
    })
}

fn parse_choice(args: &[String]) -> Result<DirectiveKind, String> {
    let Some(prompt) = args.first() else {
        return Err(String::from("choice expects a prompt string"));
    };
    let mut option_parts = Vec::new();
    let mut default = None;
    let mut timeout = None;
    for token in &args[1..] {
        if let Some(value) = token.strip_prefix("timeout=") {
            timeout = Some(parse_timeout(value)?);
        } else if let Some(value) = token.strip_prefix("default=") {
            default = Some(value.to_string());
        } else {
            option_parts.push(token.clone());
        }
    }
    let mut options = Vec::new();
    for option in option_parts.join("|").split('|') {
        let option = option.trim();
        if !option.is_empty() {
            options.push(option.to_string());
        }
    }
    if options.is_empty() {
        return Err(String::from("choice expects at least one option"));
    }
    if let Some(default) = &default
        && !options.iter().any(|option| option == default)
    {
        return Err(format!(
            "choice: default \"{default}\" is not one of \"{}\"",
            options.join(" | ")
        ));
    }
    Ok(DirectiveKind::Choice {
        prompt: prompt.clone(),
        options,
        default,
        timeout,
    })
}

fn parse_readfile(args: &[String]) -> Result<DirectiveKind, String> {
    let Some(path) = args.first() else {
        return Err(String::from("readfile expects a path"));
    };
    if path.is_empty() {
        return Err(String::from("readfile expects a path"));
    }
    let mut default = None;
    for token in &args[1..] {
        if let Some(value) = token.strip_prefix("default=") {
            default = Some(value.to_string());
        } else {
            return Err(format!("readfile: unexpected argument \"{token}\""));
        }
    }
    Ok(DirectiveKind::ReadFile {
        path: path.clone(),
        default,
    })
}

fn parse_shell(args: &[String]) -> Result<DirectiveKind, String> {
    let Some(command) = args.first() else {
        return Err(String::from("shell expects a command"));
    };
    if command.is_empty() {
        return Err(String::from("shell expects a command"));
    }
    let mut timeout = None;
    let mut default = None;
    for token in &args[1..] {
        if let Some(value) = token.strip_prefix("timeout=") {
            timeout = Some(parse_timeout(value)?);
        } else if let Some(value) = token.strip_prefix("default=") {
            default = Some(value.to_string());
        } else {
            return Err(format!("shell: unexpected argument \"{token}\""));
        }
    }
    Ok(DirectiveKind::Shell {
        command: command.clone(),
        timeout,
        default,
    })
}

/// `timeout=` 的合理上限：一天。既避免 `Duration` 溢出，也保证
/// `Instant::checked_add` 在所有平台都能表示该截止时间。
const MAX_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);

fn parse_timeout(value: &str) -> Result<Duration, String> {
    let secs: f64 = value
        .trim()
        .parse()
        .map_err(|_| format!("invalid timeout \"{value}\""))?;
    if !secs.is_finite() || secs < 0.0 {
        return Err(format!("invalid timeout \"{value}\""));
    }
    let timeout =
        Duration::try_from_secs_f64(secs).map_err(|_| format!("invalid timeout \"{value}\""))?;
    if timeout > MAX_TIMEOUT {
        return Err(format!("invalid timeout \"{value}\""));
    }
    Ok(timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::configs::{SubstCtx, parse_launch_json, resolve};
    use std::collections::BTreeMap;

    fn config_with_args(args: &str) -> DebugConfig {
        let text = serde_json::json!({
            "configurations": [{
                "name": "t",
                "type": "gdb",
                "request": "launch",
                "program": "app",
                "args": args,
            }]
        })
        .to_string();
        parse_launch_json(&text, ".croft/launch.json")
            .into_iter()
            .next()
            .expect("config")
    }

    fn ctx() -> SubstCtx {
        SubstCtx {
            workspace_folder: PathBuf::from("/work/proj"),
            file: None,
            inputs: BTreeMap::new(),
            folders: Vec::new(),
        }
    }

    fn input_prompt(directive: &Directive) -> &str {
        match &directive.kind {
            DirectiveKind::GetString { prompt, .. } | DirectiveKind::Choice { prompt, .. } => {
                prompt
            }
            other => panic!("expected an input directive, got {other:?}"),
        }
    }

    #[test]
    fn parses_getstring_and_choice_with_quoted_bare_and_option_fields() {
        let cfg = config_with_args(r#"$(getstring "hello" timeout=4 default="11")"#);
        let directives = cfg.directives().unwrap();
        assert_eq!(directives.len(), 1);
        assert_eq!(
            directives[0].raw,
            r#"$(getstring "hello" timeout=4 default="11")"#
        );
        assert_eq!(
            directives[0].kind,
            DirectiveKind::GetString {
                prompt: String::from("hello"),
                default: Some(String::from("11")),
                timeout: Some(Duration::from_secs(4)),
            }
        );

        let cfg =
            config_with_args(r#"$(choice "mode" "opt1 | opt2 | opt3" timeout=2.5 default="opt2")"#);
        let directives = cfg.directives().unwrap();
        assert_eq!(
            directives[0].kind,
            DirectiveKind::Choice {
                prompt: String::from("mode"),
                options: vec![
                    String::from("opt1"),
                    String::from("opt2"),
                    String::from("opt3"),
                ],
                default: Some(String::from("opt2")),
                timeout: Some(Duration::from_secs_f64(2.5)),
            }
        );

        // 字符串可以不加引号；有空格时必须用单/双引号。choice 剩余参数
        // 可以合成一个带竖线的字符串，也可以拆成多个参数。
        let cfg = config_with_args(
            "$(getstring hello default=11 timeout=0) $(choice '选择模式' fast safe default=safe)",
        );
        let directives = cfg.directives().unwrap();
        assert_eq!(directives.len(), 2);
        assert_eq!(
            directives[0].kind,
            DirectiveKind::GetString {
                prompt: String::from("hello"),
                default: Some(String::from("11")),
                timeout: Some(Duration::ZERO),
            }
        );
        assert_eq!(
            directives[1].kind,
            DirectiveKind::Choice {
                prompt: String::from("选择模式"),
                options: vec![String::from("fast"), String::from("safe")],
                default: Some(String::from("safe")),
                timeout: None,
            }
        );

        // 引号内的转义引号与空格保留。
        let mut out = Vec::new();
        collect_in_value(
            &Value::String(String::from(r#"$(getstring "say \"hi\"" default='a b')"#)),
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out[0].kind,
            DirectiveKind::GetString {
                prompt: String::from("say \"hi\""),
                default: Some(String::from("a b")),
                timeout: None,
            }
        );

        // 多个带竖线的参数都按 | 分割并去掉空白。
        let cfg = config_with_args(r#"$(choice "m" "a | b" "c | d")"#);
        let directives = cfg.directives().unwrap();
        assert_eq!(
            directives[0].kind,
            DirectiveKind::Choice {
                prompt: String::from("m"),
                options: vec![
                    String::from("a"),
                    String::from("b"),
                    String::from("c"),
                    String::from("d"),
                ],
                default: None,
                timeout: None,
            }
        );
    }

    #[test]
    fn collects_nested_directives_in_order_deduplicates_and_skips_meta_fields() {
        let cfg = parse_launch_json(
            r#"{ "configurations": [{
                "name": "$(choice \"meta\" \"x | y\")",
                "type": "gdb",
                "request": "launch",
                "program": "${workspaceFolder}/app",
                "args": [
                    "$(getstring \"a\" default=\"1\")",
                    "prefix $(getstring \"a\" default=\"1\") suffix",
                    "$(choice \"m\" \"x | y\")",
                    "$(readfile data/version.txt default=\"fb\")",
                    "$(shell \"printf hi\" timeout=2 default=\"yy\")"
                ],
                "env": { "A": "$(getstring \"b\")" }
            }] }"#,
            ".croft/launch.json",
        )
        .remove(0);
        let directives = cfg.directives().unwrap();
        let prompts: Vec<&str> = directives.iter().map(input_prompt).collect();
        assert_eq!(prompts, ["a", "m", "b"]);
        assert!(
            directives.iter().all(Directive::is_input),
            "自动求值的 readfile/shell 不进入输入页面"
        );
    }

    #[test]
    fn parses_readfile_and_shell_directives_and_filters_them_from_input_forms() {
        let mut out = Vec::new();
        collect_in_value(
            &Value::String(String::from(
                r#"x $(readfile "data/version.txt" default="fb") y $(shell 'printf hi' timeout=2.5 default="yy") z $(getstring "ask")"#,
            )),
            &mut out,
        )
        .unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(input_prompt(&out[0]), "ask");

        let text =
            r#"$(readfile "data/version.txt") $(shell 'printf hi' timeout=2.5 default="yy")"#;
        let mut kinds = Vec::new();
        let rewritten = rewrite_str(text, |directive| {
            kinds.push(directive.clone());
            Ok(directive.raw.clone())
        })
        .unwrap();
        assert_eq!(rewritten, text);
        assert_eq!(kinds.len(), 2);
        assert_eq!(
            kinds[0].kind,
            DirectiveKind::ReadFile {
                path: String::from("data/version.txt"),
                default: None,
            }
        );
        assert!(!kinds[0].is_input());
        assert_eq!(
            kinds[1].kind,
            DirectiveKind::Shell {
                command: String::from("printf hi"),
                timeout: Some(Duration::from_secs_f64(2.5)),
                default: Some(String::from("yy")),
            }
        );
        assert!(!kinds[1].is_input());

        // 无空白的裸参数可省略引号；自动指令同样不进入页面，但语法会被校验。
        let cfg = config_with_args(
            "$(readfile data/version.txt default=fb) $(shell printf timeout=0 default=no)",
        );
        assert!(cfg.directives().unwrap().is_empty());
        let raw = cfg.raw["args"].as_str().unwrap();
        let mut kinds = Vec::new();
        rewrite_str(raw, |directive| {
            kinds.push(directive.clone());
            Ok(String::new())
        })
        .unwrap();
        assert_eq!(
            kinds[0].kind,
            DirectiveKind::ReadFile {
                path: String::from("data/version.txt"),
                default: Some(String::from("fb")),
            }
        );
        assert_eq!(
            kinds[1].kind,
            DirectiveKind::Shell {
                command: String::from("printf"),
                timeout: Some(Duration::ZERO),
                default: Some(String::from("no")),
            }
        );
    }

    #[test]
    fn resolve_applies_answers_to_args_env_and_preserves_array_arguments() {
        // env 里重复出现同一 getstring：只收集一次，替换时得到同一答案。
        let text = serde_json::json!({
            "configurations": [{
                "name": "t", "type": "gdb", "request": "launch",
                "program": "${workspaceFolder}/app",
                "args": "-l $(getstring \"serial\" default=\"11\") $(choice \"mode\" \"opt1 | opt2 | opt3\" default=\"opt2\")",
                "env": { "SERIAL": "$(getstring \"serial\" default=\"11\")" }
            }]
        });
        let mut cfg = parse_launch_json(&text.to_string(), ".croft/launch.json").remove(0);
        let directives = cfg.directives().unwrap();
        assert_eq!(directives.len(), 2);
        cfg.directive_answers
            .insert(directives[0].raw.clone(), String::from("22"));
        cfg.directive_answers
            .insert(directives[1].raw.clone(), String::from("opt3"));
        let rc = resolve(&cfg, &ctx()).unwrap();
        assert_eq!(rc.args, ["-l", "22", "opt3"]);
        assert_eq!(rc.env.get("SERIAL").map(String::as_str), Some("22"));

        // 数组元素的答案保留内部空格，不按 args 字符串的空白再拆分。
        let mut cfg = parse_launch_json(
            r#"{ "configurations": [{
                "name": "t", "type": "gdb", "request": "launch", "program": "app",
                "args": ["$(getstring \"x\")"],
                "env": { "P": "prefix $(getstring \"x\") suffix" }
            }] }"#,
            ".croft/launch.json",
        )
        .remove(0);
        let raw = cfg.directives().unwrap()[0].raw.clone();
        cfg.directive_answers.insert(raw, String::from("two words"));
        let rc = resolve(&cfg, &ctx()).unwrap();
        assert_eq!(rc.args, ["two words"]);
        assert_eq!(
            rc.env.get("P").map(String::as_str),
            Some("prefix two words suffix")
        );

        // 指令答案先替换，随后仍会按原有 `${...}` 规则展开变量。
        let mut cfg = config_with_args(r#"$(getstring "dir" default="${workspaceFolder}")"#);
        let raw = cfg.directives().unwrap()[0].raw.clone();
        cfg.directive_answers
            .insert(raw, String::from("${workspaceFolder}"));
        let rc = resolve(&cfg, &ctx()).unwrap();
        assert_eq!(rc.args, ["/work/proj"]);
    }

    #[test]
    fn resolve_without_an_answer_names_the_unanswered_directive() {
        let cfg = config_with_args(r#"$(getstring "serial" default="11")"#);
        assert!(cfg.directives().unwrap().len() == 1);
        let err = resolve(&cfg, &ctx()).unwrap_err();
        assert!(err.contains("no answer for this input directive"), "{err}");
        assert!(err.contains("$(getstring"), "{err}");
    }

    #[test]
    fn malformed_directives_report_clear_errors() {
        for (args, expected) in [
            (r#"$(foo "x")"#, "unknown input directive"),
            ("$(  )", "empty $( input directive"),
            ("$(getstring)", "getstring expects a prompt string"),
            (r#"$(getstring "x" timeout=abc)"#, "invalid timeout"),
            (r#"$(getstring "x" timeout=-1)"#, "invalid timeout"),
            (
                r#"$(getstring "x" timeout=18446744073709551616)"#,
                "invalid timeout",
            ),
            (r#"$(getstring "x" timeout=86401)"#, "invalid timeout"),
            (r#"$(getstring "x" timeout=NaN)"#, "invalid timeout"),
            (r#"$(getstring "x" timeout=inf)"#, "invalid timeout"),
            (r#"$(getstring "x" extra)"#, "unexpected argument"),
            (r#"$(choice "p")"#, "choice expects at least one option"),
            (
                r#"$(choice "p" " |  | ")"#,
                "choice expects at least one option",
            ),
            (r#"$(choice "p" "a | b" default="c")"#, "not one of"),
            (r#"$(getstring "x""#, "unclosed $( input directive"),
            (
                r#"$(getstring "x" default="a)"#,
                "unclosed $( input directive",
            ),
            ("$(readfile)", "readfile expects a path"),
            (r#"$(readfile "")"#, "readfile expects a path"),
            (
                r#"$(readfile "a" timeout=2)"#,
                "readfile: unexpected argument",
            ),
            ("$(shell)", "shell expects a command"),
            (r#"$(shell "")"#, "shell expects a command"),
            (r#"$(shell "echo a" timeout=abc)"#, "invalid timeout"),
            (r#"$(shell "echo a" timeout=-1)"#, "invalid timeout"),
            (
                r#"$(shell "echo a" timeout=18446744073709551616)"#,
                "invalid timeout",
            ),
            (r#"$(shell "echo a" timeout=1e19)"#, "invalid timeout"),
            (r#"$(shell "echo a" extra)"#, "shell: unexpected argument"),
            (r#"$(shell echo a)"#, "shell: unexpected argument"),
        ] {
            let cfg = config_with_args(args);
            let err = cfg.directives().unwrap_err();
            assert!(
                err.contains(expected),
                "args={args:?}: expected {expected:?} in {err:?}"
            );
        }
    }

    #[test]
    fn timeout_parse_accepts_limit_and_rejects_overflowing_or_non_finite_values() {
        assert_eq!(parse_timeout("86400").unwrap(), MAX_TIMEOUT);
        for value in [
            "18446744073709551616",
            "1e19",
            "1e309",
            "inf",
            "NaN",
            "-1",
            "86400.1",
        ] {
            let err = parse_timeout(value).unwrap_err();
            assert!(err.contains("invalid timeout"), "value={value:?}: {err:?}");
        }
    }
}
