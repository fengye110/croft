//! launch.json 配置求值：把 `$(...)` 指令（用户输入答案、`readfile`、`shell`）
//! 与 `${...}` 变量展开（其中配置 `env` 定义的键优先于 shell 环境变量）。
//!
//! `env` 里的值可以互相引用，也可以包含指令；求值过程按需递归并对循环引用
//! 报错。`readfile` / `shell` 结果与用户答案相同，随后还会按原有 `${...}`
//! 规则展开变量。`$(shell ...)` 只展开 Croft 明确支持的 `${...}`，其余
//! shell 参数展开与 `$VAR` 原样交给 shell；子进程 stdout/stderr 总量设有
//! 上限，超限会终止命令组并按失败处理。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::SubstCtx;
use super::directives::{Directive, DirectiveKind, rewrite_str};
use super::resolve::absolute_in;
use super::substitution::{substitute_shell_command, substitute_with_env};

/// `$(shell ...)` 未写 `timeout` 时的默认超时，避免长驻命令挂住启动流程。
pub(super) const DEFAULT_SHELL_TIMEOUT: Duration = Duration::from_secs(10);

/// `$(shell ...)` 子进程 stdout 与 stderr 合计最多缓存的字节数；超过即
/// 终止整个命令组并按失败处理（有 `default` 用 `default`，否则报错）。
const MAX_SHELL_OUTPUT: usize = 1024 * 1024;

/// 自动指令缓存键：使用展开后的参数（命令/路径）以及超时、默认值。不同
/// `env` 上下文中同一原文可能展开成不同参数，不能只按原文复用结果。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum AutoKey {
    ReadFile {
        path: String,
        default: Option<String>,
    },
    Shell {
        command: String,
        timeout: Duration,
        default: Option<String>,
    },
}

/// 求值上下文：用户输入答案、工作区/文件等 `${...}` 变量，以及配置 `env`
/// 中尚未展开的原始值。
pub(super) struct ConfigEvaluator<'a> {
    answers: &'a BTreeMap<String, String>,
    ctx: &'a SubstCtx,
    raw_env: BTreeMap<String, String>,
    resolved_env: RefCell<BTreeMap<String, String>>,
    env_stack: RefCell<Vec<String>>,
    auto_cache: RefCell<BTreeMap<AutoKey, String>>,
}

impl<'a> ConfigEvaluator<'a> {
    pub(super) fn new(
        answers: &'a BTreeMap<String, String>,
        ctx: &'a SubstCtx,
        raw_env: BTreeMap<String, String>,
    ) -> Self {
        Self {
            answers,
            ctx,
            raw_env,
            resolved_env: RefCell::new(BTreeMap::new()),
            env_stack: RefCell::new(Vec::new()),
            auto_cache: RefCell::new(BTreeMap::new()),
        }
    }

    /// 返回配置 `env` 中所有键求值后的结果（包括配置字段未引用到的键）。
    pub(super) fn env_map(&self) -> Result<BTreeMap<String, String>, String> {
        for name in self.raw_env.keys() {
            self.resolve_env_key(name)?;
        }
        Ok(self.resolved_env.borrow().clone())
    }

    /// 按名查找配置 `env` 的值：`Ok(None)` 表示未定义，由调用方回退 shell。
    fn lookup_env_key(&self, name: &str) -> Result<Option<String>, String> {
        self.resolve_env_key(name)
    }

    fn resolve_env_key(&self, name: &str) -> Result<Option<String>, String> {
        if !self.raw_env.contains_key(name) {
            return Ok(None);
        }
        if let Some(value) = self.resolved_env.borrow().get(name) {
            return Ok(Some(value.clone()));
        }
        {
            let stack = self.env_stack.borrow();
            if let Some(pos) = stack.iter().position(|item| item == name) {
                // 同键自引用（如 `PATH: "${PATH}:/opt"`）回退 shell 环境变量，
                // 允许在 launch env 中基于原值追加；不同键之间的环报错。
                if pos + 1 == stack.len() {
                    return Ok(None);
                }
                let mut chain: Vec<String> = stack[pos..].to_vec();
                chain.push(name.to_string());
                return Err(format!(
                    "cyclic environment reference: {}",
                    chain.join(" -> ")
                ));
            }
        }
        let raw = self.raw_env.get(name).cloned().unwrap_or_default();
        self.env_stack.borrow_mut().push(name.to_string());
        let result = self.eval_str(&raw);
        self.env_stack.borrow_mut().pop();
        let value = result.map_err(|e| format!("env \"{name}\": {e}"))?;
        self.resolved_env
            .borrow_mut()
            .insert(name.to_string(), value.clone());
        Ok(Some(value))
    }

    /// 先按原文替换 `$()` 指令（用户答案来自 `answers`；`readfile` / `shell`
    /// 自动求值，参数先展开变量），再展开 `${...}` 变量。
    pub(super) fn eval_str(&self, text: &str) -> Result<String, String> {
        let replaced = rewrite_str(text, |directive| match &directive.kind {
            DirectiveKind::GetString { .. } | DirectiveKind::Choice { .. } => self
                .answers
                .get(&directive.raw)
                .cloned()
                .ok_or_else(|| format!("{}: no answer for this input directive", directive.raw)),
            DirectiveKind::ReadFile { .. } | DirectiveKind::Shell { .. } => {
                self.eval_auto(directive)
            }
        })?;
        substitute_with_env(&replaced, self.ctx, &|name| self.lookup_env_key(name))
    }

    fn expand_params(&self, text: &str) -> Result<String, String> {
        substitute_with_env(text, self.ctx, &|name| self.lookup_env_key(name))
    }

    fn expand_shell_command(&self, command: &str) -> Result<String, String> {
        substitute_shell_command(command, self.ctx, &|name| self.lookup_env_key(name))
    }

    fn eval_auto(&self, directive: &Directive) -> Result<String, String> {
        let key = match &directive.kind {
            DirectiveKind::ReadFile { path, default } => AutoKey::ReadFile {
                path: self
                    .expand_params(path)
                    .map_err(|e| format!("{}: {e}", directive.raw))?,
                default: default.clone(),
            },
            DirectiveKind::Shell {
                command,
                timeout,
                default,
            } => AutoKey::Shell {
                command: self
                    .expand_shell_command(command)
                    .map_err(|e| format!("{}: {e}", directive.raw))?,
                timeout: timeout.unwrap_or(DEFAULT_SHELL_TIMEOUT),
                default: default.clone(),
            },
            DirectiveKind::GetString { .. } | DirectiveKind::Choice { .. } => {
                unreachable!("user-input directive is handled by answers")
            }
        };
        if let Some(cached) = self.auto_cache.borrow().get(&key) {
            return Ok(cached.clone());
        }
        let value = match &key {
            AutoKey::ReadFile { path, default } => {
                let full = absolute_in(path, &self.ctx.workspace_folder);
                match std::fs::read_to_string(&full) {
                    Ok(content) => Ok(trim_trailing_newlines(&content).to_string()),
                    Err(err) => match default {
                        Some(default) => Ok(default.clone()),
                        None => Err(format!(
                            "{}: cannot read {}: {err}",
                            directive.raw,
                            full.display()
                        )),
                    },
                }
            }
            AutoKey::Shell {
                command,
                timeout,
                default,
            } => match run_shell(command, *timeout, &self.ctx.workspace_folder) {
                Ok(output) => Ok(output),
                Err(err) => match default {
                    Some(default) => Ok(default.clone()),
                    None => Err(format!("{}: {err}", directive.raw)),
                },
            },
        }?;
        self.auto_cache.borrow_mut().insert(key, value.clone());
        Ok(value)
    }

    /// 递归求值一个 JSON 值里的所有字符串。
    pub(super) fn eval_value(&self, value: &Value) -> Result<Value, String> {
        Ok(match value {
            Value::String(text) => Value::String(self.eval_str(text)?),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| self.eval_value(item))
                    .collect::<Result<_, _>>()?,
            ),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| Ok((k.clone(), self.eval_value(v)?)))
                    .collect::<Result<_, String>>()?,
            ),
            other => other.clone(),
        })
    }
}

fn trim_trailing_newlines(text: &str) -> &str {
    text.trim_end_matches(['\r', '\n'])
}

fn format_secs(duration: Duration) -> String {
    let secs = duration.as_secs_f64();
    if secs.fract() == 0.0 {
        format!("{}", secs as u64)
    } else {
        format!("{secs}")
    }
}

fn start_pipe_reader<R: Read + Send + 'static>(
    pipe: Option<R>,
    total: Arc<AtomicUsize>,
    exceeded: Arc<AtomicBool>,
) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 8192];
            loop {
                if exceeded.load(Ordering::SeqCst) {
                    break;
                }
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let before = total.fetch_add(n, Ordering::SeqCst);
                        if before.saturating_add(n) > MAX_SHELL_OUTPUT {
                            let room = MAX_SHELL_OUTPUT.saturating_sub(before);
                            if room > 0 {
                                buf.extend_from_slice(&chunk[..room.min(n)]);
                            }
                            exceeded.store(true, Ordering::SeqCst);
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        }
        let _ = tx.send(buf);
    });
    rx
}

fn kill_shell_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        if pid > 0 {
            // SAFETY: 负 PID 表示只向该子进程组发送 SIGKILL。
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn output_limit_error() -> String {
    format!("shell output exceeded {MAX_SHELL_OUTPUT} bytes")
}

fn run_shell(command: &str, timeout: Duration, cwd: &Path) -> Result<String, String> {
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| format!("shell timeout {}s is too large", format_secs(timeout)))?;
    let mut cmd = shell_command(command);
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // 独立进程组：超时或输出超限后杀整个命令组，避免子进程继续占用输出管道。
        // SAFETY: pre_exec 只调用 async-signal-safe 的 setpgid。
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start shell \"{command}\": {e}"))?;
    let exceeded = Arc::new(AtomicBool::new(false));
    let total = Arc::new(AtomicUsize::new(0));
    let stdout = start_pipe_reader(
        child.stdout.take(),
        Arc::clone(&total),
        Arc::clone(&exceeded),
    );
    let stderr = start_pipe_reader(child.stderr.take(), total, Arc::clone(&exceeded));
    let status = loop {
        if exceeded.load(Ordering::SeqCst) {
            kill_shell_tree(&mut child);
            return Err(output_limit_error());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    kill_shell_tree(&mut child);
                    return Err(format!(
                        "shell command timed out after {}s",
                        format_secs(timeout)
                    ));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("waiting for shell \"{command}\" failed: {e}"));
            }
        }
    };
    let out = stdout
        .recv_timeout(Duration::from_secs(1))
        .unwrap_or_default();
    let err = stderr
        .recv_timeout(Duration::from_secs(1))
        .unwrap_or_default();
    if exceeded.load(Ordering::SeqCst) {
        return Err(output_limit_error());
    }
    if !status.success() {
        let err_text = String::from_utf8_lossy(&err);
        let detail = err_text.trim();
        return Err(if detail.is_empty() {
            format!("shell command failed ({status})")
        } else {
            format!("shell command failed ({status}): {detail}")
        });
    }
    Ok(trim_trailing_newlines(&String::from_utf8_lossy(&out)).to_string())
}

#[cfg(unix)]
fn shell_command(command: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command);
    cmd
}

#[cfg(windows)]
fn shell_command(command: &str) -> Command {
    let mut cmd = Command::new("cmd");
    cmd.arg("/C").arg(command);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::configs::{DebugConfig, SubstCtx, parse_launch_json, resolve};
    use tempfile::tempdir;

    fn config_json(config: serde_json::Value) -> DebugConfig {
        let body = serde_json::json!({ "configurations": [config] }).to_string();
        parse_launch_json(&body, ".croft/launch.json")
            .into_iter()
            .next()
            .expect("config")
    }

    fn ctx_for(workspace: &Path) -> SubstCtx {
        SubstCtx {
            workspace_folder: workspace.to_path_buf(),
            file: None,
            inputs: BTreeMap::new(),
            folders: Vec::new(),
        }
    }

    #[test]
    fn env_values_resolve_references_with_launch_env_over_shell() {
        // SAFETY: 测试专用变量名，仅本测试使用并在结尾清理。
        unsafe {
            std::env::set_var("CROFT_TEST_ENV_PRIORITY", "shell-value");
            std::env::set_var("CROFT_TEST_SHELL_ONLY", "from-shell");
        }
        let ws = tempdir().unwrap();
        let cfg = config_json(serde_json::json!({
            "name": "env", "type": "gdb", "request": "launch",
            "program": "${workspaceFolder}/${P1}",
            "cwd": "${workspaceFolder}",
            "custom": "${P2}",
            "env": {
                "P1": "xx",
                "P2": "${P1} yy",
                "NUM": 42,
                "CROFT_TEST_ENV_PRIORITY": "launch-value",
                "PRIORITY_COPY": "${CROFT_TEST_ENV_PRIORITY}",
                "PRIORITY_ENV_SYNTAX": "${env:CROFT_TEST_ENV_PRIORITY}",
                "SHELL_ONLY": "${CROFT_TEST_SHELL_ONLY}",
                "MY-KEY": "dash"
            },
            "args": [
                "${P1}", "${P2}", "${env:P2}", "${NUM}",
                "${CROFT_TEST_ENV_PRIORITY}", "${PRIORITY_COPY}",
                "${SHELL_ONLY}", "${MY-KEY}", "${env:MY-KEY}",
                "${P1:-fallback}", "${UNSET_CROFT_TEST_ENV:-${P2}}"
            ]
        }));
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        let expected_program = format!("{}/xx", ws.path().display());
        assert_eq!(rc.program.as_deref(), Some(expected_program.as_str()));
        assert_eq!(rc.extra["custom"], "xx yy");
        assert_eq!(rc.env["P1"], "xx");
        assert_eq!(rc.env["P2"], "xx yy");
        assert_eq!(rc.env["NUM"], "42");
        assert_eq!(rc.env["CROFT_TEST_ENV_PRIORITY"], "launch-value");
        assert_eq!(rc.env["PRIORITY_COPY"], "launch-value");
        assert_eq!(rc.env["PRIORITY_ENV_SYNTAX"], "launch-value");
        assert_eq!(rc.env["SHELL_ONLY"], "from-shell");
        assert_eq!(rc.env["MY-KEY"], "dash");
        assert_eq!(
            rc.args,
            [
                "xx",
                "xx yy",
                "xx yy",
                "42",
                "launch-value",
                "launch-value",
                "from-shell",
                "dash",
                "dash",
                "xx",
                "xx yy",
            ]
        );
        // SAFETY: 清理本测试设置的专用环境变量。
        unsafe {
            std::env::remove_var("CROFT_TEST_ENV_PRIORITY");
            std::env::remove_var("CROFT_TEST_SHELL_ONLY");
        }
    }

    #[test]
    fn env_self_reference_falls_back_to_shell_and_cycles_are_rejected() {
        // SAFETY: 测试专用变量名，仅本测试使用并在结尾清理。
        unsafe { std::env::set_var("CROFT_TEST_SELF_REF", "base") };
        let ws = tempdir().unwrap();
        let cfg = config_json(serde_json::json!({
            "name": "self", "type": "gdb", "request": "launch", "program": "app",
            "env": {
                "CROFT_TEST_SELF_REF": "${CROFT_TEST_SELF_REF}:/more",
                "COPY": "${CROFT_TEST_SELF_REF}"
            },
            "args": ["${CROFT_TEST_SELF_REF}", "${COPY}"]
        }));
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        assert_eq!(rc.env["CROFT_TEST_SELF_REF"], "base:/more");
        assert_eq!(rc.env["COPY"], "base:/more");
        assert_eq!(rc.args, ["base:/more", "base:/more"]);
        // SAFETY: 清理本测试设置的专用环境变量。
        unsafe { std::env::remove_var("CROFT_TEST_SELF_REF") };

        let cfg = config_json(serde_json::json!({
            "name": "cycle", "type": "gdb", "request": "launch", "program": "app",
            "env": { "A": "${B} x", "B": "${A}" }
        }));
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(err.contains("config \"cycle\""), "{err}");
        assert!(err.contains("cyclic environment reference"), "{err}");
        assert!(
            err.contains("A -> B -> A") || err.contains("B -> A -> B"),
            "{err}"
        );
    }

    #[test]
    fn env_getstring_answers_are_injected_before_env_and_config_expansion() {
        let ws = tempdir().unwrap();
        let mut cfg = config_json(serde_json::json!({
            "name": "ask", "type": "gdb", "request": "launch", "program": "app",
            "env": {
                "V1": "xx",
                "V2": "${V1} yy",
                "V3": "$(getstring \"prompt\" default=\"def\")",
                "RAW": "$(getstring \"two\" default=\"x y\")"
            },
            "args": ["${V2}", "${V3}", "${RAW}"]
        }));
        let directives = cfg.directives().unwrap();
        let mut prompts: Vec<&str> = directives
            .iter()
            .map(|directive| match &directive.kind {
                DirectiveKind::GetString { prompt, .. } => prompt.as_str(),
                other => panic!("expected getstring, got {other:?}"),
            })
            .collect();
        prompts.sort_unstable();
        assert_eq!(prompts, ["prompt", "two"]);
        for directive in &directives {
            let DirectiveKind::GetString { prompt, .. } = &directive.kind else {
                panic!("expected getstring, got {:?}", directive.kind);
            };
            let answer = if prompt == "prompt" { "hello" } else { "a b" };
            cfg.directive_answers
                .insert(directive.raw.clone(), answer.to_string());
        }
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        assert_eq!(rc.args, ["xx yy", "hello", "a b"]);
        assert_eq!(rc.env["V2"], "xx yy");
        assert_eq!(rc.env["V3"], "hello");
        assert_eq!(rc.env["RAW"], "a b");

        let cfg = config_json(serde_json::json!({
            "name": "unanswered", "type": "gdb", "request": "launch", "program": "app",
            "env": { "V": "$(getstring \"prompt\" default=\"def\")" }
        }));
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(err.contains("no answer for this input directive"), "{err}");
        assert!(err.contains("getstring"), "{err}");
    }

    #[test]
    fn readfile_reads_workspace_file_trims_newlines_and_falls_back_to_default() {
        let ws = tempdir().unwrap();
        std::fs::create_dir_all(ws.path().join("data")).unwrap();
        std::fs::write(ws.path().join("data/version.txt"), "v1.2.3\n\n").unwrap();
        std::fs::write(ws.path().join("data/multi.txt"), "a\nb\n").unwrap();
        let cfg = config_json(serde_json::json!({
            "name": "read", "type": "gdb", "request": "launch", "program": "app",
            "args": [
                "$(readfile data/version.txt default=\"fb\")",
                "$(readfile data/multi.txt)",
                "$(readfile missing.txt default=\"fb\")",
                "$(readfile \"${workspaceFolder}/data/version.txt\" default=\"fb\")"
            ]
        }));
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        assert_eq!(rc.args, ["v1.2.3", "a\nb", "fb", "v1.2.3"]);

        let cfg = config_json(serde_json::json!({
            "name": "readerr", "type": "gdb", "request": "launch", "program": "app",
            "args": ["$(readfile missing.txt)"]
        }));
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(err.contains("config \"readerr\""), "{err}");
        assert!(err.contains("cannot read"), "{err}");
        assert!(err.contains("missing.txt"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn shell_directive_captures_stdout_timeout_and_defaults() {
        let ws = tempdir().unwrap();
        let cfg = config_json(serde_json::json!({
            "name": "shell", "type": "gdb", "request": "launch", "program": "app",
            "env": {
                "V": "verify",
                "SHENV": "$(shell \"printf env-shell\" timeout=2)"
            },
            "args": [
                "$(shell \"printf hello\" timeout=2)",
                "$(shell \"echo first; echo second\")",
                "$(shell \"echo ran > marker.txt; printf ok\")",
                "$(shell \"printf '%s-%s' ${V} ${workspaceFolder}\" timeout=2)",
                "$(shell \"echo noisy >&2; printf clean\")",
                "$(shell \"exit 7\" timeout=2 default=\"nonzero\")",
                "$(shell \"sleep 5\" timeout=0.2 default=\"timed\")",
                "${SHENV}"
            ]
        }));
        let started = Instant::now();
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        let elapsed = started.elapsed();
        let ws_str = ws.path().to_string_lossy().into_owned();
        assert_eq!(rc.args[0], "hello");
        assert_eq!(rc.args[1], "first\nsecond");
        assert_eq!(rc.args[2], "ok");
        assert_eq!(
            std::fs::read_to_string(ws.path().join("marker.txt")).unwrap(),
            "ran\n",
            "shell 命令在工作区目录执行"
        );
        assert_eq!(rc.args[3], format!("verify-{ws_str}"));
        assert_eq!(rc.args[4], "clean");
        assert_eq!(rc.args[5], "nonzero");
        assert_eq!(rc.args[6], "timed");
        assert_eq!(rc.args[7], "env-shell");
        assert_eq!(rc.env["SHENV"], "env-shell");
        assert!(
            elapsed < Duration::from_secs(3),
            "超时未及时生效: {elapsed:?}"
        );

        let cfg = config_json(serde_json::json!({
            "name": "shellfail", "type": "gdb", "request": "launch", "program": "app",
            "args": "$(shell \"exit 7\")"
        }));
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(err.contains("shell command failed"), "{err}");
        let cfg = config_json(serde_json::json!({
            "name": "shelltimeout", "type": "gdb", "request": "launch", "program": "app",
            "args": "$(shell \"sleep 5\" timeout=0.1)"
        }));
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(err.contains("timed out after 0.1s"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn repeated_auto_directive_is_evaluated_once() {
        let ws = tempdir().unwrap();
        let directive = r#"$(shell "echo run >> count.txt; printf once" timeout=2)"#;
        let cfg = config_json(serde_json::json!({
            "name": "cache", "type": "gdb", "request": "launch", "program": "app",
            "env": { "ONCE": directive },
            "args": [directive, directive, "${ONCE}"]
        }));
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        assert_eq!(rc.args, ["once", "once", "once"]);
        assert_eq!(rc.env["ONCE"], "once");
        let count = std::fs::read_to_string(ws.path().join("count.txt")).unwrap();
        assert_eq!(count, "run\n", "相同原文的自动指令只执行一次");
    }

    #[cfg(unix)]
    #[test]
    fn auto_directive_cache_uses_expanded_commands_not_raw_text() {
        // SAFETY: 测试专用变量名，仅本测试使用并在结尾清理。
        unsafe { std::env::set_var("CROFT_TEST_CACHE_ENV", "base") };
        let ws = tempdir().unwrap();
        let cfg = config_json(serde_json::json!({
            "name": "cache-ctx", "type": "gdb", "request": "launch", "program": "app",
            "env": {
                "CROFT_TEST_CACHE_ENV": "prefix-$(shell \"printf %s ${CROFT_TEST_CACHE_ENV}\")",
                "COPY": "$(shell \"printf %s ${CROFT_TEST_CACHE_ENV}\")"
            },
            "args": ["${CROFT_TEST_CACHE_ENV}", "${COPY}"]
        }));
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        assert_eq!(rc.env["CROFT_TEST_CACHE_ENV"], "prefix-base");
        assert_eq!(rc.env["COPY"], "prefix-base");
        assert_eq!(rc.args, ["prefix-base", "prefix-base"]);
        // SAFETY: 清理本测试设置的专用环境变量。
        unsafe { std::env::remove_var("CROFT_TEST_CACHE_ENV") };
    }

    #[cfg(unix)]
    #[test]
    fn shell_command_leaves_shell_syntax_and_shell_variables_to_shell() {
        let ws = tempdir().unwrap();
        let cfg = config_json(serde_json::json!({
            "name": "shell-syntax", "type": "gdb", "request": "launch", "program": "app",
            "env": { "V": "verify" },
            "args": [
                "$(shell 'x=abcd; printf %s ${#x}')",
                "$(shell 'p=/a/b:/c; printf %s ${p#*:}')",
                "$(shell 'printf %s ${1:-fallback}')",
                "$(shell 'test -n \"${IFS}\" && printf set || printf unset')",
                "$(shell 'printf %s ${UNSET_CROFT_SHELL_ONLY:-dflt}')",
                "$(shell 'test -n \"${HOME}\" && printf home-set || printf home-unset')",
                "$(shell 'printf %s ${V}-${workspaceFolder}')"
            ]
        }));
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        let ws_str = ws.path().to_string_lossy().into_owned();
        assert_eq!(rc.args[0], "4");
        assert_eq!(rc.args[1], "/c");
        assert_eq!(rc.args[2], "fallback");
        assert_eq!(rc.args[3], "set");
        assert_eq!(rc.args[4], "dflt");
        assert_eq!(rc.args[5], "home-set");
        assert_eq!(rc.args[6], format!("verify-{ws_str}"));
    }

    #[cfg(unix)]
    #[test]
    fn shell_output_limit_stops_noisy_command_and_uses_default() {
        let ws = tempdir().unwrap();
        let noisy = "while :; do printf '%0500d' 0; done";
        let cfg = config_json(serde_json::json!({
            "name": "cap", "type": "gdb", "request": "launch", "program": "app",
            "args": [format!("$(shell \"{noisy}\" timeout=5 default=\"capped\")")]
        }));
        let started = Instant::now();
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        assert_eq!(rc.args, ["capped"]);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "输出超限必须立即终止命令组，而不是等待 timeout: {:?}",
            started.elapsed()
        );

        let cfg = config_json(serde_json::json!({
            "name": "capfail", "type": "gdb", "request": "launch", "program": "app",
            "args": format!("$(shell \"{noisy}\" timeout=5)")
        }));
        let started = Instant::now();
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(err.contains("output exceeded"), "{err}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
    }

    #[cfg(unix)]
    #[test]
    fn shell_rejects_timeout_that_instant_cannot_add() {
        let ws = tempdir().unwrap();
        let marker = ws.path().join("should-not-run");
        let err = run_shell(
            &format!("echo ran > {}", marker.display()),
            Duration::MAX,
            ws.path(),
        )
        .unwrap_err();
        assert!(err.contains("timeout"), "{err}");
        assert!(
            !marker.exists(),
            "Instant 无法表示的 timeout 必须在启动子进程前报错"
        );
    }

    #[test]
    fn resolve_ignores_directives_in_meta_fields() {
        let ws = tempdir().unwrap();
        let marker = ws.path().join("meta-marker.txt");
        let shell_name = format!("$(shell \"echo ran > {}\")", marker.display());
        let cfg = config_json(serde_json::json!({
            "name": shell_name,
            "type": "gdb", "request": "launch", "program": "app",
            "args": ["ok"]
        }));
        assert!(cfg.directives().unwrap().is_empty(), "元字段不收集指令");
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        assert_eq!(rc.args, ["ok"]);
        assert!(!marker.exists(), "name 中的 $(shell) 不得在 resolve 时执行");

        let cfg = config_json(serde_json::json!({
            "name": "$(getstring \"meta\" default=\"x\")",
            "type": "gdb", "request": "launch", "program": "app"
        }));
        assert!(cfg.directives().unwrap().is_empty());
        assert!(
            resolve(&cfg, &ctx_for(ws.path())).is_ok(),
            "name 中的 $(getstring) 不求值也不报未回答"
        );
    }

    #[test]
    fn cortex_m3_config_rejects_directives_before_generic_evaluation() {
        let ws = tempdir().unwrap();
        let marker = ws.path().join("m3-marker.txt");
        let shell_target = format!("$(shell \"echo ran > {}\")", marker.display());
        let cfg = config_json(serde_json::json!({
            "name": "M3 shell", "type": "cortex-m3", "request": "attach",
            "program": "fw.elf",
            "target": shell_target
        }));
        assert!(
            cfg.directives()
                .unwrap_err()
                .contains("Cortex-M3 accepts only direct firmware attach")
        );
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(
            err.contains("Cortex-M3 accepts only direct firmware attach"),
            "{err}"
        );
        assert!(!marker.exists(), "M3 配置拒绝前不得执行 $(shell)");

        let cfg = config_json(serde_json::json!({
            "name": "M3 read", "type": "cortex-m3", "request": "attach",
            "program": "$(readfile fw.elf default=\"missing\")",
            "target": "127.0.0.1:3333"
        }));
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(
            err.contains("Cortex-M3 accepts only direct firmware attach"),
            "{err}"
        );

        let cfg = config_json(serde_json::json!({
            "name": "M3 ask", "type": "cortex-m3", "request": "attach",
            "program": "fw.elf",
            "target": "$(getstring \"m3\" default=\"localhost:3333\")"
        }));
        assert!(cfg.directives().is_err());
        let err = resolve(&cfg, &ctx_for(ws.path())).unwrap_err();
        assert!(
            err.contains("Cortex-M3 accepts only direct firmware attach"),
            "{err}"
        );

        // 仅使用 `${...}` 变量的 M3 配置仍可正常解析。
        let cfg = config_json(serde_json::json!({
            "name": "M3 vars", "type": "cortex-m3", "request": "attach",
            "program": "${workspaceFolder}/fw.elf",
            "target": "127.0.0.1:3333"
        }));
        let rc = resolve(&cfg, &ctx_for(ws.path())).unwrap();
        assert_eq!(rc.name, "M3 vars");
    }
}
