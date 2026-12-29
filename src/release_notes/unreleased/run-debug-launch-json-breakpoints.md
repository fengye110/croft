feature: `.croft/launch.json`（及 `.vscode/launch.json`）配置新增 `"breakpoints"` 字段，启动调试时按 `"main"`（函数入口）、`"board.c:1777"`（文件:行）、`"board.c:fun1"`（文件中的函数起始位置）、`"fun1():11"`（函数名行算第 1 行的相对行号）和 `"board.c:fun1():11"` 设置断点并显示在 BREAKPOINTS 列表；只写文件名时在工作区中查找，无文件限定的函数先查已打开文件再查工作区，无法解析的条目在调试控制台提示且不阻止启动。
fix: 调试控制台中的配置断点应用结果与解析警告不再加冗长的 `config "<配置名>": ` 前缀，直接显示 `breakpoint ...` / `function breakpoint ...` 等内容。
