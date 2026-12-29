feature: `.croft/launch.json` 与 `.vscode/launch.json` 的 `"args"` 支持字符串形式（如 `"arg1 arg2 arg3=xc"`），按空白拆分为独立启动参数，单/双引号内保留空格；数组形式保持不变。
