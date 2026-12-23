feature: Quick Open (Ctrl+P) navigates its results with Ctrl+J (next) and Ctrl+K (previous) in addition to the arrow keys.
fix: Quick Open's selected row now highlights across the whole card row, and stays visible on 16-colour terminals (for example `TERM=xterm`) with readable row ink instead of fading into the card body behind the accent bar.
feature: Go to File's footer now lists the `@` symbol, `>` command, `#` workspace and `: line` modes, and Backspace on an empty `@`, `#` or `:` mode prefix returns to Go to File with the remaining query.
feature: Go to File and the Command Palette page through results with Ctrl+F (down) and Ctrl+B (up); the Command Palette also moves with Ctrl+J/Ctrl+K and shows those navigation and page keys in its card footer and title.
