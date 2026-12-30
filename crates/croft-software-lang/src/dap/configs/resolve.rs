//! Resolving a configuration: substitution done, the `envFile` loaded and the mapped
//! fields split out, cppdbg's spellings and the keys lldb-dap ignores, and the adapter
//! family a `type` maps to.

use super::*;

/// Map a launch.json `type` onto the adapter family croft drives. Covers the
/// names the three bundled families are known under in existing repos.
pub fn adapter_for_type(type_name: &str) -> Option<AdapterKind> {
    match type_name {
        "arm-none-eabi-gdb" | "gdb" | "x86_64-gdb" => Some(AdapterKind::GdbMi),
        "cortex-m3" => Some(AdapterKind::CortexM3),
        "write-flash" => Some(AdapterKind::WriteFlash),
        "python" | "debugpy" => Some(AdapterKind::Debugpy),
        "lldb" | "lldb-dap" | "cppdbg" | "codelldb" => Some(AdapterKind::LldbDap),
        "go" => Some(AdapterKind::Delve),
        "node" | "pwa-node" | "node-terminal" | "javascript" => Some(AdapterKind::JsDebug),
        // js-debug drives Chrome and Edge itself (#1410).
        t if browser_type(t).is_some() => Some(AdapterKind::JsDebug),
        _ => None,
    }
}

/// `launch.json` `"breakpoints"` 的一个条目，由字符串形式解析得到：
///
/// - `"main"` —— 函数入口断点
/// - `"board.c:1777"` —— `board.c` 第 1777 行
/// - `"board.c:fun1"` —— `board.c` 中的 `fun1` 函数
/// - `"fun1():11"` / `"fun1:11"` —— `fun1` 的第 11 行（函数名所在行算第 1 行）
/// - `"board.c:fun1():11"` —— 同上，但限定在 `board.c`
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchBreakpoint {
    Function {
        name: String,
    },
    Source {
        path: PathBuf,
        line: u64,
    },
    FileFunction {
        path: PathBuf,
        function: String,
    },
    FunctionLine {
        function: String,
        line: u64,
    },
    FileFunctionLine {
        path: PathBuf,
        function: String,
        line: u64,
    },
}

fn valid_symbol_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphabetic() || matches!(first, '_' | '$')) {
        return false;
    }
    if name.ends_with(':') || name.ends_with('.') {
        return false;
    }
    name.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | ':' | '.'))
}

/// 从左拆分 `file:function`：函数名本身可能带 `::`（`file.cpp:Port::reset`），
/// Windows 盘符路径也含冒号（`C:\src\board.c:fun1`），所以取第一个让右侧
/// 成为合法函数名（可带尾部 `()`）的冒号；`ns::func` 的冒号右侧以 `:` 开头，
/// 不会被误判为文件分隔。
fn split_file_and_function(text: &str) -> Option<(&str, &str)> {
    for (index, _) in text.match_indices(':') {
        let file = text[..index].trim_end();
        let raw = text[index + 1..].trim();
        if file.is_empty() || file.ends_with(':') {
            continue;
        }
        let function = raw.strip_suffix("()").unwrap_or(raw).trim();
        if valid_symbol_name(function) {
            return Some((file, function));
        }
    }
    None
}

fn parse_launch_breakpoint(
    text: &str,
    workspace_folder: &Path,
) -> Result<LaunchBreakpoint, String> {
    let s = text.trim();
    if s.is_empty() {
        return Err(String::from("empty breakpoint"));
    }
    // `[file:]func():line`、`[file:]func:line` 与 `file:line`：最后一个
    // 冒号后是 1-based 行号。
    if let Some((head, tail)) = s.rsplit_once(':')
        && let Ok(line) = tail.trim().parse::<u64>()
    {
        if line == 0 {
            return Err(format!("breakpoint {text:?}: line number must be >= 1"));
        }
        if let Some(func_part) = head.trim().strip_suffix("()") {
            if let Some((file, function)) = split_file_and_function(func_part) {
                return Ok(LaunchBreakpoint::FileFunctionLine {
                    path: absolute_in(file, workspace_folder),
                    function: function.to_string(),
                    line,
                });
            }
            let function = func_part.trim();
            if valid_symbol_name(function) {
                return Ok(LaunchBreakpoint::FunctionLine {
                    function: function.to_string(),
                    line,
                });
            }
            return Err(format!("invalid function breakpoint {text:?}"));
        }
        let file = head.trim();
        if file.is_empty() {
            return Err(format!("invalid breakpoint {text:?}"));
        }
        // `fun1:11`：左侧不含 `.` / 路径分隔符且是合法符号名，视为函数
        // 相对行；`board.c:11`、`src/board:11`、`/abs/board:11` 仍是文件:行。
        if !file.chars().any(|c| matches!(c, '.' | '/' | '\\')) && valid_symbol_name(file) {
            return Ok(LaunchBreakpoint::FunctionLine {
                function: file.to_string(),
                line,
            });
        }
        return Ok(LaunchBreakpoint::Source {
            path: absolute_in(file, workspace_folder),
            line,
        });
    }
    // `file:function`、“文件”里可能含盘符冒号，函数名里可能含 `::`。
    if let Some((file, function)) = split_file_and_function(s) {
        return Ok(LaunchBreakpoint::FileFunction {
            path: absolute_in(file, workspace_folder),
            function: function.to_string(),
        });
    }
    // `main`、`main()` 与 `ns::main`。
    let name = s.strip_suffix("()").unwrap_or(s).trim();
    if !valid_symbol_name(name) {
        return Err(format!("invalid function breakpoint {text:?}"));
    }
    Ok(LaunchBreakpoint::Function {
        name: name.to_string(),
    })
}

fn parse_launch_breakpoints(
    value: Option<&Value>,
    workspace_folder: &Path,
) -> Result<Vec<LaunchBreakpoint>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let array = value
        .as_array()
        .ok_or_else(|| String::from("breakpoints must be an array of strings"))?;
    let mut breakpoints = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let Some(text) = item.as_str() else {
            return Err(format!("breakpoints[{index}] must be a string"));
        };
        breakpoints.push(
            parse_launch_breakpoint(text, workspace_folder)
                .map_err(|e| format!("breakpoints[{index}] {e}"))?,
        );
    }
    Ok(breakpoints)
}

/// A configuration with substitution done and the mapped fields split out,
/// ready to become a DAP request. `extra` carries every field croft didn't
/// map, already substituted, for verbatim passthrough.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConfig {
    pub name: String,
    pub kind: AdapterKind,
    /// The launch.json `type` as written, which picks js-debug's own type.
    pub type_name: String,
    pub request: RequestKind,
    pub program: Option<String>,
    /// debugpy `module` (`"module": "pytest"` style launches).
    pub module: Option<String>,
    pub args: Vec<String>,
    /// `env` merged over `envFile` (explicit `env` wins per key).
    pub env: BTreeMap<String, String>,
    pub cwd: Option<PathBuf>,
    pub pre_launch_task: Option<String>,
    /// The task to run when this configuration's debug run ends (#250),
    /// by the user stopping it or the debuggee finishing, not on relaunch.
    pub post_debug_task: Option<String>,
    pub stop_on_entry: bool,
    pub port: Option<u16>,
    pub process_id: Option<i64>,
    /// `"processId": "${command:pickProcess}"` (#250): the user chooses the
    /// process at launch, so `process_id` is `None` until they have.
    pub pick_process: bool,
    pub extra: Map<String, Value>,
    /// `launch.json` `"breakpoints"` 断点配置，已做变量替换并保留
    /// `board.c:fun1` / `fun1():11` 这类需要再定位到源码行的项。
    pub breakpoints: Vec<LaunchBreakpoint>,
    /// The workspace folder this configuration belongs to (`${workspaceFolder}`).
    pub workspace_folder: PathBuf,
    /// The cppdbg keys lldb-dap ignores (#1394), carried with the resolved
    /// config so every launch path (a preLaunchTask resume, a compound
    /// member) can say so in the debug console once the session starts.
    pub ignored_keys: Vec<&'static str>,
}

/// The fields [`resolve`] consumes; everything else lands in `extra`.
pub(super) const MAPPED_KEYS: &[&str] = &[
    "name",
    "type",
    "request",
    "program",
    "module",
    "args",
    "env",
    "envFile",
    "cwd",
    "preLaunchTask",
    "postDebugTask",
    "stopOnEntry",
    "port",
    "processId",
    "breakpoints",
    // Forced to internalConsole: croft debugs in-process and declines the
    // `runInTerminal` reverse request, so honouring an integratedTerminal
    // console would hang the session at launch.
    "console",
];

/// cppdbg's spellings of mapped fields (#1394): `environment` joins `env`
/// and `stopAtEntry` is `stopOnEntry`.
pub(super) const CPPDBG_MAPPED_KEYS: &[&str] = &["environment", "stopAtEntry"];

/// cppdbg keys for gdb or the C/C++ extension that lldb-dap, which runs a
/// cppdbg configuration in croft, has no use for (#1394).
pub(super) const CPPDBG_IGNORED_KEYS: &[&str] = &[
    "MIMode",
    "miDebuggerPath",
    "miDebuggerArgs",
    "miDebuggerServerAddress",
    "setupCommands",
    "externalConsole",
    "targetArchitecture",
    "symbolSearchPath",
    "additionalSOLibSearchPath",
    "sourceFileMap",
    "visualizerFile",
    "logging",
];

/// The keys of a cppdbg configuration that lldb-dap ignores (#1394), in
/// the order croft lists them, so the debug console can say why a gdb
/// path or a pretty-printer `setupCommands` has no effect. Empty for any
/// other type.
pub fn ignored_cppdbg_keys(cfg: &DebugConfig) -> Vec<&'static str> {
    if cfg.type_name != "cppdbg" {
        return Vec::new();
    }
    CPPDBG_IGNORED_KEYS
        .iter()
        .copied()
        .filter(|k| cfg.raw.contains_key(*k))
        .collect()
}

/// Resolve `cfg` against the editor state: substitute variables, load the
/// `envFile`, and split the mapped fields. Errors are user-facing strings
/// (unknown type, unresolved variable, unreadable envFile).
pub fn resolve(cfg: &DebugConfig, ctx: &SubstCtx) -> Result<ResolvedConfig, String> {
    let kind = adapter_for_type(&cfg.type_name).ok_or_else(|| {
        format!(
            "config \"{}\": unsupported type \"{}\" (cortex-m3, write-flash, arm-none-eabi-gdb, gdb, x86_64-gdb, python, lldb, node, go, chrome and msedge families are supported)",
            cfg.name, cfg.type_name
        )
    })?;
    // `${command:pickProcess}` is not a substitution but a request for a
    // picker at launch (#250), so it is taken out before substitution would
    // reject it as an unknown variable.
    if kind == AdapterKind::WriteFlash {
        if cfg.request != RequestKind::Launch {
            return Err(format!(
                "config \"{}\": write-flash 仅支持 request: \"launch\"",
                cfg.name
            ));
        }
        if cfg.raw.values().any(directives::contains_directive) {
            return Err(directives::WRITE_FLASH_DIRECTIVE_ERROR.into());
        }
        const ALLOWED_KEYS: &[&str] = &[
            "name",
            "type",
            "request",
            "bin",
            "dump-flash",
            "flash-addr",
            "bin-offset",
            "size",
            "chip",
            "sfc",
            "4line",
            "2line",
            "1line",
            "25mhz",
            "uart",
            "unlock",
            "lock-size",
            "lock-offset",
            "relock",
            "ssi-base",
            "sfc-reg-base",
            "sfc-mem-base",
            "gdb-server",
        ];
        let unknown: Vec<&str> = cfg
            .raw
            .keys()
            .map(String::as_str)
            .filter(|k| !ALLOWED_KEYS.contains(k))
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "config \"{}\": unknown write-flash field(s): {}",
                cfg.name,
                unknown.join(", ")
            ));
        }
    }
    if kind == AdapterKind::CortexM3 {
        if cfg.request != RequestKind::Attach
            || [
                "preLaunchTask",
                "postDebugTask",
                "envFile",
                "env",
                "processId",
                "cwd",
                "args",
                "port",
                "module",
            ]
            .iter()
            .any(|key| cfg.raw.contains_key(*key))
        {
            return Err("Cortex-M3 accepts only direct firmware attach".into());
        }
        // M3 在通用求值前拒绝配置字符串里的 `$()` 指令：包括允许字段
        // （target、program 等）里的 $(shell)/$(readfile) 等，防止外部动作
        // 在检查之后被执行，也避免为 M3 配置弹出输入页面。
        if cfg.raw.values().any(directives::contains_directive) {
            return Err(directives::CORTEX_M3_DIRECTIVE_ERROR.into());
        }
    }
    let mut raw_obj = cfg.raw.clone();
    let pick_process = raw_obj
        .get("processId")
        .and_then(Value::as_str)
        .map(str::trim)
        == Some("${command:pickProcess}");
    if pick_process {
        raw_obj.remove("processId");
    }
    // 配置 `env` 既传给被调试进程，也作为 `${key}`（优先于 shell 环境变量）
    // 供配置内引用；env 值可以互相依赖并包含 `$()` 指令，统一在这里求值。
    let raw_env = raw_launch_env(&raw_obj);
    raw_obj.remove("env");
    // 与 `DebugConfig::directives()` 一致：name/type/request 在解析配置时
    // 已经固定，不进入求值，避免其中文本误触发 `$()` 指令或变量展开。
    raw_obj.remove("name");
    raw_obj.remove("type");
    raw_obj.remove("request");
    let evaluator = super::evaluate::ConfigEvaluator::new(&cfg.directive_answers, ctx, raw_env);
    let launch_env = evaluator
        .env_map()
        .map_err(|e| format!("config \"{}\": {e}", cfg.name))?;
    let evaluated = evaluator
        .eval_value(&Value::Object(raw_obj))
        .map_err(|e| format!("config \"{}\": {e}", cfg.name))?;
    let obj = evaluated
        .as_object()
        .expect("evaluation preserves the object");

    let get_str = |key: &str| obj.get(key).and_then(Value::as_str).map(str::to_string);
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    if let Some(env_file) = get_str("envFile") {
        let path = absolute_in(&env_file, &ctx.workspace_folder);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("config \"{}\": envFile {}: {e}", cfg.name, path.display()))?;
        env.extend(parse_env_file(&text));
    }
    // cppdbg's own spelling (#1394): `environment` is a list of
    // `{ name, value }`, under `env`, which wins per key.
    let cppdbg = cfg.type_name == "cppdbg";
    if cppdbg && let Some(list) = obj.get("environment").and_then(Value::as_array) {
        for item in list {
            if let Some(name) = item.get("name").and_then(Value::as_str) {
                let value = match item.get("value") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) | None => String::new(),
                    Some(other) => other.to_string(),
                };
                env.insert(name.to_string(), value);
            }
        }
    }
    // launch.json 的 `env` 覆盖 envFile 与 cppdbg `environment`；值已在
    // `ConfigEvaluator::env_map()` 中完成指令与变量展开。
    env.extend(launch_env);
    let args = match obj.get("args") {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect(),
        // 兼容 `"args": "arg1 arg2 arg3=xc"`：按空格拆分成独立参数，带引号
        // 的参数保留其中空格；未闭合引号作为配置错误返回。
        Some(Value::String(s)) => super::add_configuration::split_args(s)
            .map_err(|e| format!("config \"{}\": {e}", cfg.name))?,
        _ => Vec::new(),
    };
    let port = obj
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok());
    let process_id = match obj.get("processId") {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    let mut extra: Map<String, Value> = obj
        .iter()
        .filter(|(k, _)| !MAPPED_KEYS.contains(&k.as_str()))
        .filter(|(k, _)| !(cppdbg && CPPDBG_MAPPED_KEYS.contains(&k.as_str())))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    // A browser config maps its URLs onto files under `webRoot`, which VS
    // Code defaults to the workspace folder (#1410).
    if browser_type(&cfg.type_name).is_some() && !extra.contains_key("webRoot") {
        extra.insert(
            "webRoot".into(),
            json!(ctx.workspace_folder.to_string_lossy()),
        );
    }
    if cfg.type_name == "node-terminal" && cfg.request == RequestKind::Launch {
        node_terminal_command(&mut extra);
    }
    let mut program = get_str("program");
    if kind == AdapterKind::Delve && cfg.request == RequestKind::Launch {
        resolve_go_auto_mode(&mut extra, &mut program, ctx.file.as_deref());
    }
    let breakpoints = parse_launch_breakpoints(obj.get("breakpoints"), &ctx.workspace_folder)
        .map_err(|e| format!("config \"{}\": {e}", cfg.name))?;
    Ok(ResolvedConfig {
        name: cfg.name.clone(),
        kind,
        type_name: cfg.type_name.clone(),
        request: cfg.request,
        program,
        module: get_str("module"),
        args,
        env,
        // A member from another workspace folder (#1425) runs there when it
        // names no cwd, not in the active folder the launch would default to.
        cwd: get_str("cwd")
            .map(|c| absolute_in(&c, &ctx.workspace_folder))
            .or_else(|| cfg.root.clone()),
        pre_launch_task: get_str("preLaunchTask"),
        post_debug_task: get_str("postDebugTask"),
        stop_on_entry: obj
            .get("stopOnEntry")
            .or_else(|| {
                obj.get("stopAtEntry")
                    .filter(|_| cppdbg || kind == AdapterKind::GdbMi)
            })
            .and_then(Value::as_bool)
            .unwrap_or(kind == AdapterKind::GdbMi && cfg.type_name == "arm-none-eabi-gdb"),
        port,
        process_id,
        pick_process,
        extra,
        breakpoints,
        workspace_folder: ctx.workspace_folder.clone(),
        ignored_keys: ignored_cppdbg_keys(cfg),
    })
}

/// 读取配置 `env` 对象的原始值（保持字符串原文，等待求值器展开指令与变量）；
/// 非字符串标量按现有规则转成字符串。
fn raw_launch_env(obj: &Map<String, Value>) -> BTreeMap<String, String> {
    obj.get("env")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(k, v)| {
                    let value = match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    (k.clone(), value)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Resolve a possibly-relative path against the workspace folder (VS Code
/// resolves `envFile` and `cwd` the same way).
pub fn absolute_in(path: &str, workspace_folder: &Path) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        workspace_folder.join(p)
    }
}

/// Start from the passthrough fields and layer the mapped ones on top, so a
/// mapped field always wins over a duplicate left in `extra`.
pub(super) fn base_arguments(rc: &ResolvedConfig) -> Map<String, Value> {
    let mut args = rc.extra.clone();
    if let Some(p) = &rc.program {
        args.insert("program".into(), json!(p));
    }
    if !rc.args.is_empty() {
        args.insert("args".into(), json!(rc.args));
    }
    if let Some(c) = &rc.cwd {
        args.insert("cwd".into(), json!(c.to_string_lossy()));
    }
    args.insert("stopOnEntry".into(), json!(rc.stop_on_entry));
    args
}

pub(super) fn request_value(command: &str, arguments: Map<String, Value>) -> Value {
    json!({
        "type": "request",
        "command": command,
        "arguments": Value::Object(arguments),
    })
}

#[cfg(test)]
mod write_flash_tests {
    use super::*;
    use crate::dap::configs::parse_launch_json;

    fn ctx() -> SubstCtx {
        SubstCtx {
            workspace_folder: PathBuf::from("/work/n20"),
            file: None,
            inputs: BTreeMap::new(),
            folders: Vec::new(),
        }
    }

    #[test]
    fn write_flash_accepts_valid_fields_and_rejects_typos_attach_and_directives() {
        assert_eq!(adapter_for_type("write-flash"), Some(AdapterKind::WriteFlash));

        let ok_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"Flash N20",
                "type":"write-flash",
                "request":"launch",
                "chip":"n20",
                "ssi-base":"0x30006000",
                "gdb-server":"192.168.70.53:2331",
                "bin":"${workspaceFolder}/a.bin",
                "bin-offset":"10K",
                "size":"10B",
                "flash-addr":"0x10000"
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        let rc = resolve(&ok_cfg, &ctx()).unwrap();
        assert_eq!(rc.kind, AdapterKind::WriteFlash);
        assert_eq!(rc.extra["bin"], "/work/n20/a.bin");
        assert_eq!(rc.extra["ssi-base"], "0x30006000");

        let sfc_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"Flash N20 SFC",
                "type":"write-flash",
                "request":"launch",
                "chip":"n20",
                "sfc":true,
                "sfc-reg-base":"0x10041000",
                "sfc-mem-base":"0x28000000",
                "bin":"${workspaceFolder}/a.bin",
                "flash-addr":"0x10000"
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        let rc_sfc = resolve(&sfc_cfg, &ctx()).unwrap();
        assert_eq!(rc_sfc.kind, AdapterKind::WriteFlash);
        assert_eq!(rc_sfc.extra["sfc"], true);
        assert_eq!(rc_sfc.extra["sfc-reg-base"], "0x10041000");
        assert_eq!(rc_sfc.extra["sfc-mem-base"], "0x28000000");

        let protect_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"Protect Only",
                "type":"write-flash",
                "request":"launch",
                "unlock":true,
                "lock-size":"10k",
                "lock-offset":0,
                "gdb-server":"192.168.70.53:2331"
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        let rc_prot = resolve(&protect_cfg, &ctx()).unwrap();
        assert_eq!(rc_prot.extra["unlock"], true);
        assert_eq!(rc_prot.extra["lock-size"], "10k");
        assert_eq!(rc_prot.extra["lock-offset"], 0);

        let typo_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"Typo",
                "type":"write-flash",
                "request":"launch",
                "bin":"a.bin",
                "bin-ofset":"10K"
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        let err = resolve(&typo_cfg, &ctx()).unwrap_err();
        assert!(err.contains("bin-ofset"), "{err}");

        let attach_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"WrongReq",
                "type":"write-flash",
                "request":"attach",
                "bin":"a.bin"
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        assert!(resolve(&attach_cfg, &ctx()).is_err());

        let directive_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"Dir",
                "type":"write-flash",
                "request":"launch",
                "bin":"$(shell echo a.bin)"
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        assert!(directive_cfg.directives().is_err());
        assert!(resolve(&directive_cfg, &ctx()).is_err());
    }

    #[test]
    fn write_flash_relock_config_validation() {
        let ok_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"Relock",
                "type":"write-flash",
                "request":"launch",
                "bin":"${workspaceFolder}/fw.bin",
                "relock":true
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        let resolved = resolve(&ok_cfg, &ctx()).unwrap();
        assert_eq!(resolved.extra["relock"], true);

        let bad_typo = parse_launch_json(
            r#"{"configurations":[{
                "name":"BadRelockTypo",
                "type":"write-flash",
                "request":"launch",
                "bin":"fw.bin",
                "relok":true
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        let err = resolve(&bad_typo, &ctx()).unwrap_err();
        assert!(err.contains("relok"), "{err}");

        let dump_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"Dump Flash",
                "type":"write-flash",
                "request":"launch",
                "dump-flash":"${workspaceFolder}/out.bin",
                "flash-addr":"0x1000",
                "size":"100k",
                "sfc":true
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        let rc_dump = resolve(&dump_cfg, &ctx()).unwrap();
        assert_eq!(rc_dump.extra["dump-flash"], "/work/n20/out.bin");
        assert_eq!(rc_dump.extra["size"], "100k");

        let bus_cfg = parse_launch_json(
            r#"{"configurations":[{
                "name":"Bus25M",
                "type":"write-flash",
                "request":"launch",
                "bin":"fw.bin",
                "2line":true,
                "25mhz":true,
                "uart":true
            }]}"#,
            ".croft/launch.json",
        )
        .remove(0);
        let rc_bus = resolve(&bus_cfg, &ctx()).unwrap();
        assert_eq!(rc_bus.extra["2line"], true);
        assert_eq!(rc_bus.extra["25mhz"], true);
        assert_eq!(rc_bus.extra["uart"], true);
    }
}
