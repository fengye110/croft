# croft keybindings

Every action in croft is reachable from the keyboard. Press `F1` inside croft for the same reference, grouped by pane and scrollable. Press `/` (or `Ctrl+F`) in it to filter the list: type words (each must appear in the keys, the description or the group name), `Enter` keeps the filter, `Esc` clears it, and a further `Esc` closes the view.

Per platform:

* **macOS** — `Cmd` chords need a one-time terminal setup: `croft setup-iterm2` ([iTerm2 key mappings](#iterm2-key-mappings)) or `croft setup-ghostty` ([Ghostty key mappings](#ghostty-key-mappings)).

* **Linux** — `Ctrl` is the command modifier: every `Cmd` chord works with `Ctrl`, the `Cmd+K` chords included. A few need `Super`; see [LINUX.md](LINUX.md#the-command-modifier).

* **Termux/Android** — `Ctrl` is the command modifier: every `Cmd` chord works with `Ctrl`.

* **Touch, no hardware keyboard** — tap the editor, terminal, or Search input to raise the on-screen keyboard, then tap its one-shot `ctrl` / `alt` keys before a letter (`ctrl` then `p` opens Quick Open from the editor; in a focused terminal it reaches the shell). `⌄` dismisses it.

## Global

| Keys | Action |
|------|--------|
| `Ctrl+s` / `Cmd+s` | Save the open file. Tabs with no file behind them (past version, Search Editor, commit, Git Output) are never written; use `File: Save As…` |
| Command Palette: `File: Save As…` | Save the buffer to a prompted path; the tab becomes that file. Missing folders are created; an existing file is never overwritten. Command id: `save_as` |
| Command Palette: `File: Revert File` | Replace the open file's unsaved edits with the text on disk, as one undo step. Command id: `revert_file` |

| A file you have unsaved edits in changes on disk | A prompt asks. `reload` + Enter loads the disk version, saving yours to Local History (TIMELINE); Esc or any other answer keeps your edits |
| Typing `(` `[` `{` or a quote | Auto-closing pairs: the closer is inserted; typing it steps over; a selection is surrounded; backspace in an empty pair deletes both. Settings gear → "Auto Closing Pairs" toggles |
| `Ctrl+q` | Quit (not from a focused terminal, where the key goes to its app). Unsaved changes prompt: `S` / `Enter` save all, `D` discard, `Esc` / `N` cancel |
| `F1` | Open the shortcuts modal; `/` or `Ctrl+F` inside it filters the list |
| `F6` | Cycle focus across panes (tree → editor → terminal → tree) |
| `Alt`+`M` / `Shift+F10` / the `Menu` key | Show Context Menu (`View: Show Context Menu`): open the right-click menu of what has the keys, just below it, as in VS Code. The text at the caret in the editor, the selected Explorer row, the picked COMMITS row, the active terminal pane, the selected capture, or the first problem shown. Every right-click menu also labels `Alt`+`M` at its bottom edge. The menu then takes its own keys: arrows or `Alt`+`J` / `Alt`+`K` (also `Ctrl`+`J` / `Ctrl`+`K`) move the highlight, `Alt`+`N` / `Alt`+`P` move one selectable row down / up and wrap from the last row to the first and back (skipping dividers and headers), `Enter` runs it, `Esc` closes it. The `Menu` key reaches croft only in a terminal that reports it on the kitty keyboard protocol; `Alt`+`M` and `Shift+F10` work everywhere. Command id: `show_context_menu` |
| `Ctrl+Shift+F8` | Screencast Mode (`Developer: Toggle Screencast Mode`): show each key, the command it ran, and clicks. Password and shell input are never shown |
| `Ctrl+b` / `Cmd+b` | Toggle the primary side bar (left pane) |
| `Opt+Ctrl+b` / `Opt+Cmd+b` | Toggle the secondary side bar (the active file's Outline) |
| `Ctrl+j` | Cycle the terminal pane: normal split → maximized → hidden → normal split |
| Command Palette: `View: Toggle Terminal` | Show or hide the terminal panel (two-state toggle; `Ctrl+j` cycles split / maximized / hidden). Command id: `toggle_terminal` |
| `Ctrl+Shift+j` | Maximize the terminal pane; press again to restore. The up chevron in the panel's tab row does the same |
| `Cmd+\` | Split the editor into two side-by-side columns, each with its own tabs. Closing a column's last tab collapses the split |
| `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` | Move the active tab left / right (palette: "View: Move Editor Left" / "View: Move Editor Right"). Pinned tabs stay ahead of the others |
| Drag an editor tab along the tab bar | Reorder the tab |
| Command Palette: `View: Move Editor into Next Group` / `View: Move Editor into Previous Group` | Move the active tab into the next / previous group, opening one if needed. Command ids: `move_editor_to_next_group` / `move_editor_to_previous_group` |
| `Cmd+Opt+←` / `Cmd+Opt+→` | Focus the left / right editor group (or click a column) |
| `Ctrl+p` / `Cmd+p` | Quick Open: fuzzy-search workspace files and open one. By default only the final file name matches (folder names on the path do not); putting `+` anywhere in the query switches to matching file names and folders (search by file & directory), and deleting `+` switches back to file-name-only matching. `↑`/`↓` or `Ctrl+j`/`Ctrl+k` move the selection; `Ctrl+f`/`Ctrl+b` move one page, landing on the new page's first row; `Alt+n`/`Alt+p` move one result down/up and wrap from the last result to the first and back. Append `:236` for a line, `:236:7` for a column, `:236-239` to select those lines. In a focused terminal (the TERMINAL tab), `Ctrl+p` is sent to the running program (the shell's previous-history key, `0x10`) instead of opening Quick Open; `Cmd+p` still opens Quick Open |
| `Ctrl+p` / `Cmd+p`, then `#` | Go to Symbol in Workspace; Enter opens the definition |
| `Ctrl+p` / `Cmd+p`, then `>`, `@` or `:` | The first character picks the mode: `>` runs commands, `@` goes to a symbol in the open file, `:12` goes to line 12. Go to File draws no prompt glyph; its footer lists the `@ symbol`, `> command`, `# workspace` and `: line` modes. Plain Backspace on an empty mode prefix (or deleting the leading `:` in line mode) deletes `>`/`@`/`#`/`:` and returns to Go to File with the remaining text. See [QUICK_OPEN_PREFIX.md](QUICK_OPEN_PREFIX.md) |
| `Ctrl+Shift+p` / `Cmd+Shift+p` | Command Palette: fuzzy-search every command and run it; each shows its keybinding. `↑`/`↓` or `Ctrl+j`/`Ctrl+k` move the selection; `Ctrl+f`/`Ctrl+b` move one page, landing on the new page's first row; `Alt+n`/`Alt+p` move one result down/up and wrap from the last result to the first and back. The surfaces card footer lists these navigation and page keys; the boxed title lists `↑/↓ or Ctrl+J/K`. Plain Backspace at the start of the query deletes the painted `>` prefix and returns to Go to File with the remaining text, also when the palette was opened from the settings gear menu or the editor right-click menu |
| `Ctrl+Shift+e` / `Cmd+Shift+e` | Jump to the Explorer sidebar |
| `Ctrl+Shift+f` / `Cmd+Shift+f` | Jump to the Search sidebar |
| Right-click text → **Find in Files** | Search the selected editor text across the workspace: fills the Search sidebar query and runs it, keeping the current filters and toggles. With no selection, the word at the clicked buffer position (or just left of it) is searched; a multi-line selection searches its first non-blank line; a whitespace-only selection or a click with no word offers no row. When offered it is the first row of the editor right-click menu with Show Definition second, and shows its `Ctrl`+`Alt`+`F` chord (`⌥⌘F` on macOS). Also on the same menu opened by `Alt`+`M` or Shift+F10 (the caret's word when no selection). See [EDITOR_CONTEXT_MENU.md](EDITOR_CONTEXT_MENU.md) |
| `Ctrl+Shift+s` / `Cmd+Shift+s` | Jump to Source Control. `Ctrl+Shift+s` needs a terminal that reports `Shift` (kitty, Ghostty, WezTerm, Alacritty); others save instead. See [LINUX.md](LINUX.md#the-command-modifier) |
| `Ctrl+Alt+g` / `Cmd+Opt+g` | 在编辑器中打开 COMMITS 标签页（命令面板 `Git: Open COMMITS in Editor`，同点击侧栏 COMMITS 标题行 `?` 左侧的 `↗` 图标）。Linux 接受 kitty CSI-u、传统 Meta+Ctrl+G 以及 xterm modifyOtherKeys 的 `CSI 27;7;103~` 编码 |
| `Ctrl+Shift+b` / `Cmd+Shift+b` | Run the build task detected from `.vscode/tasks.json`, Makefile, justfile, package.json, Cargo.toml, pyproject.toml, go.mod or CMakeLists.txt. Saves unsaved editors first (off: `"disable_save_before_debug": true`). Also "Tasks: Run Task", "Tasks: Rerun Last Task" |
| `Ctrl+Shift+d` / `Cmd+Shift+d` | Jump to Run and Debug |
| `Ctrl+Shift+r` / `Cmd+Shift+r` | Jump to Remote (SSH) |
| `Cmd+K` `L` / `Ctrl+K` `L` | Remote: Drop to Local: disconnect and return to the local croft, asking about unsaved changes first. In a focused terminal off macOS, use the palette |
| `Ctrl+Shift+x` / `Cmd+Shift+x` | Jump to Extensions |
| `Ctrl+Shift+m` / `Cmd+Shift+m` | Show the PROBLEMS tab of the bottom panel |
| `F8` / `Shift+F8` | Go to the next / previous matching problem across files. **Developer: Toggle Performance HUD** is available in the palette. |
| `Alt+F8` / `Alt+Shift+F8` | Go to the next / previous matching problem in this file |
| `Up` / `Down`, `PageUp` / `PageDown`, `Enter` in PROBLEMS | Select a diagnostic or related location. Enter opens it and keeps focus in the list. Type to filter. Esc clears the filter, then returns to the editor. |
| Problems commands (palette) | **Problems: Check Whole Project** runs the [project checkers](SETTINGS.md#whole-project-checks). **Problems: Toggle Scope (Open Files / Whole Project)** changes which files appear in the panel and its badge. |
| `Ctrl+Shift+u` / `Cmd+Shift+u` | Show the OUTPUT tab; "Output: Select Channel…" picks its channel. If the desktop's input method takes `Ctrl+Shift+u`, use "View: Show Output" |
| `Cmd+Shift+t` | Focus the terminal pane, showing the panel and its TERMINAL tab (palette: "Terminal: Focus Terminal") |
| `Ctrl+Alt+s` / `Cmd+Opt+s` | Save All: save every tab with unsaved edits, in every split. Tabs that cannot be saved safely are left and counted in the status line |
| `Ctrl+Shift+h` / `Cmd+Shift+h` | Replace in Files: open the Search sidebar with its Replace row focused. In the terminal pane `Ctrl+Shift+h` stays command history; `Cmd+Shift+h` works there too |
| `Ctrl+Alt+f` / `Cmd+Opt+f` | Find in Files: Search: Search Word Under Cursor: fill the Search sidebar query with the word under the editor caret (or a one-line selection) and run the search, keeping the current filters and toggles. The query is not selected and the panel lands out of editing, so navigation keys go straight to the results; press `/`, `Tab`, or click an input to edit, or `Enter` to open the selected result. Bind it in `keybindings.json`, e.g. `{"key": "<leader>gf", "command": "search_word_under_cursor", "when": "vim_normal"}` |
| Click a pinned row in the Explorer's sticky band | Select that ancestor directory and scroll it to the top (right-click opens its context menu) |
| Click activity-bar icons | Switch between Explorer, Search, Source Control, Run and Debug, Remote, Extensions, and Testing |
| Click the File activity icon (top of the activity bar) | Open the File menu: **Open File…**, **Open Folder…**, **Open Recent ▸**, and **Exit** (same unsaved-changes guard as `Ctrl+Q`) |
| File menu → Open Recent | A submenu of recently opened workspaces, newest first (local folders, `.code-workspace` files, and SSH rows tagged `[SSH: host]`). Top row **Reopen Closed Editor** runs the same command as `Cmd`/`Ctrl`+`K` `Shift`+`W`; bottom row **Clear Recently Opened** empties the list. Right/Enter/click opens the submenu, Left/Esc backs out, arrows/Home/End/PageUp/PageDown/wheel move or scroll, Enter/click reopens the highlighted workspace. Long paths are clipped in the middle with `…` |
| Path picker (Open File… / Open Folder…) | Type a path for live auto-complete: ↑/↓ or `Ctrl`+`J`/`Ctrl`+`K` move one row, `Alt`+`N`/`Alt`+`P` move one row down/up and wrap at the ends, `Ctrl`+`F`/`Ctrl`+`B` page down/up with the new page's first selectable row at the top (a group heading above its first row stays with it; `PageUp`/`PageDown` keep their fixed 10-row step), Left/Right and Home/End move the input caret (long paths scroll horizontally to keep the caret visible); Tab / Shift+Tab fills the highlighted suggestion first and then walks the list (wrapping at both ends) while putting each selected path into the input; Enter/click completes an incomplete suggestion without changing the current folder, Enter opens a file suggestion already filled into the input, and Enter confirms a user-typed path ending in `/` (including `/`) immediately; a directory path just filled by Tab opens for browsing instead (so Tab then Enter never re-roots the workspace by accident — use `Ctrl+Enter` / `Select Folder` to confirm it); Enter/click on a `Current folder` row opens it (first row is `..` for the parent folder, default selection skips `..` to the first real entry); `Ctrl+Enter` confirms the typed path or current folder, keeping the picker open with a notice for a missing path or a non-folder; Backspace on an empty input goes to the parent folder; Esc or click outside cancels; wheel scrolls, and the footer `Cancel` / `Open File` / `Select Folder` buttons work |
| Click the settings gear | Open the gear menu: **Color Theme** picker (Croft Black, Croft Loch, Croft Present, Croft Dark Blue, Croft Light, the default Dark 2026, twelve editor-inspired dark themes, High Contrast, High Contrast Light), **Customize Layout**, **Show GitLens: on/off** (quick toggle of the inline blame setting `disable_inline_blame`), **Command Palette** (same as `Cmd`/`Ctrl`+`Shift`+`P`), **Help** (same as `F1`), or **Update** |
| Click the layout icons (top-right of the editor / welcome) | Toggle the primary side bar, toggle the panel, or open the **Customize Layout** popup |
| Drag a seam | Resize the sidebar, the split between editor columns, the editor/terminal split, or the centre divider between a side-by-side diff's two columns (hovering the divider shows `Drag to resize`; both columns keep their minimum width) |

* `Ctrl+s` / `Cmd+s`: a folder of the file's path that is gone (removed by a `git checkout`, say) is created again.
  * A tab with no file behind it (a past version, a Search Editor, a commit, Git Output) is never written, by save or auto save. Saving it closes the tab without asking; `File: Save As…` keeps a copy.

* `Ctrl+q`: Save all stays open, naming each file, when something cannot be saved: an untitled buffer, a file changed on disk, text its encoding cannot hold, a merge with conflicts left, or a file open in two groups with different unsaved text.

* Hot exit: unsaved buffers are backed up a few seconds after the last edit under `~/.cache/croft/hot-exit/`, and the next launch restores them as unsaved tabs. A clean quit, `S` and `D` remove the backup.

* `Ctrl+Alt+s` / `Cmd+Opt+s`: a tab changed on disk, with an encoding that would lose characters, an unresolved merge, or a hex or sheet edit is left for its own `Cmd+S`.

* Quick-pick popups (Quick Open, Command Palette, Go to Symbol in Editor/Workspace, the branch, directory, file/folder path, process and list pickers, and the Go to References/Implementations picker): click a row to open it and wheel to move the selection. `Ctrl`+`J` / `Ctrl`+`K` move one row down/up; `Ctrl`+`F` / `Ctrl`+`B` page down/up with the new page's first selectable row at the top (a group heading above its first row stays with it). `Alt`+`N` / `Alt`+`P` move one result down/up and wrap from the last result to the first and from the first back to the last; a group header stays above its first row and an empty list stays put. `PageUp` / `PageDown` keep their fixed 10-row step. Inside an open picker these chords never trigger the global `Ctrl`+`J` terminal, `Ctrl`+`K` leader, `Ctrl`+`F` find, `Ctrl`+`B` sidebar action or the Search side bar's `Alt`+`P` Preserve Case toggle. The Command Palette's surfaces footer and the F1 sheet list these keys.

* `File: Save As…`: the prompt takes a workspace-relative path, prefilled with the file's own.

* `File: Revert File`: `Cmd`+`Z` brings the edits back; a tab with nothing unsaved is left alone.

* Tabs with no file behind them are never written by auto save either.

* Auto-closing pairs: openers never close before a word. Quotes never close after a word (except a Python string prefix such as `f"` or `rb'`), nor inside a string or comment.

* `Ctrl+q`: an untitled buffer has no file to go to; copy its text out or choose `D`. A file open in two groups with the same unsaved text is saved once.

* Hot exit: a failed backup write is reported in the status line and retried every 5 s. Restored tabs write nothing to their files, and the launch names any file changed on disk since.

* `Ctrl+Shift+F8`: each key shows in a box at the bottom for a moment. Typing gathers into one run, a held key counts (`↓ ×12`), and a `Cmd+K` chord reads as one (`Ctrl+K Z`).

* `Ctrl+Shift+F8`: a paste shows as `Paste`, never its text. Around password or shell input only the surrounding keys show. The box moves to the top while it would cover the caret.

* `Cmd+\`: each column keeps its own tabs, scroll and cursor.

* Dragging a tab: it moves the moment the pointer crosses another tab, and stays active.

* Move Editor into Next / Previous Group: the new group opens to the right / left, and a group left empty closes. The tab's right-click menu has Move Left / Right / Above / Below.

* Quick Open reveals the opened file in the Explorer. A file name with a line, `a.py:12`, is still a file search. The Debug: Attach to Python Process list takes clicks and the wheel too.

* `Ctrl+Shift+s`: under tmux only 3.2 to 3.4 with `extended-keys always` reports the `Shift`.

* `Ctrl+Shift+b`: the task runs in a named terminal pane. Every task and Testing run saves unsaved editors first (VS Code's `task.saveBeforeRun`); with `"disable_save_before_debug": true` the status line names the unsaved files it runs without.

* Remote: Drop to Local returns to the directory you connected from. `Cmd`/`Ctrl`+`Shift`+`L` selects all occurrences on a remote session as it does locally.

* Colour themes: Dark 2026 (the default; VS Code's 2026 dark palette drawn as layered surfaces without pane boxes), Croft Black, Croft Loch (Croft Black drawn as layered surfaces without pane boxes), Croft Present (Croft Loch's layered surfaces with a subtle teal-to-amber ambient radial backdrop glow across all panes), Croft Dark Blue, Croft Light (a light theme that recolors the whole session, host terminal included), High Contrast and High Contrast Light (for low vision).

* Dark themes: Dark 2026, Desert, Desert256, One Dark Pro, Dracula, Monokai, Nord, Gruvbox Dark, Tokyo Night, Catppuccin Mocha, Solarized Dark, GitHub Dark, Darcula.

* Explorer sticky band: scrolled deep in a directory, its ancestor rows pin to the top of the tree.

### `Cmd+K` chords

`Cmd`/`Ctrl`+`K` is a leader: press it, then a second key. As in VS Code, the status bar says it is waiting, the wait ends after 5s or when the window loses focus, and a key that completes no chord, `Esc` included, only cancels it with a "not a command" note. On Linux `Ctrl`+`K` leads everywhere except the terminal pane, the vim-mode editor, an open Quick Open or the open Command Palette (where `Ctrl+K` selects the previous row), and `Cmd` on the second key is `Ctrl` too.

| Keys | Action |
|------|--------|
| `Cmd+K` `Cmd+T` | Open the Color Theme picker |
| `Cmd+K` `G` | Remote: accept the status bar's offer to open a workspace on the host a pane has `ssh`'d into; `Esc` dismisses it. Settings: `disable_remote_offer`, `remote_offer_excluded_hosts` |
| `Cmd+K` `Shift+L` | Agent: New Worktree Lane: creates a worktree on `agent/<slug>`, adds it as a workspace folder and opens a pane there, running the `lane_agent` setting's agent. Close: "Agent: Close Worktree Lane" |
| `Cmd+K` `Shift+C` | Git: Show Commit Actions: the Commit button's `▾` menu, driven by the keyboard. In the terminal `Cmd+K` `Shift+C` keeps copying the last command's output |
| `Cmd+K` `Shift+A` | Git: Show Source Control Actions: Source Control's `⋯` menu, driven by the keyboard (see [Source Control sidebar](#source-control-sidebar)) |
| `Cmd+K` `A` | Session: Participants: who is attached to this persistent session. `Enter` on a row grants/revokes write control or disconnects them |
| `Cmd+K` `Shift+Q` | Session: Detach: leave a persistent session (`croft attach`, `croft remote`) while it keeps running |
| `Cmd+K` `X` | Collab: Cancel AI Stream: stop a `croft pair` collaborator's stream into a shared file and revert its text (same as the gutter's orange `■`) |
| `Cmd+K` `N` | Notes: leave a sticky note on the caret line. `F4` reaches unresolved notes; "Notes: Delete Note" removes one; "Source Control: Export Comments to Pull Request" posts them |
| `Cmd+K` `Q` | Navigator: ask the AI pair programmer about the caret line or the selected lines (also on the gutter and body right-click menus) |
| `Cmd+K` `Y` | Navigator: yield the turn: it reviews the active file with comments only (orange `◆` in the gutter, and the Navigator OUTPUT channel) |
| PROBLEMS row right-click → **Fix with Navigator** (also the last row of the `Cmd+.` Quick Fix picker when the caret sits on a diagnostic, and the palette's **Problems: Fix With Navigator**) | Navigator: fix that diagnostic; its edit streams into the buffer. `Cmd+K X` cancels and reverts it |
| `F4` | Focus the active file's next navigator comment box (wraps) |
| `Shift+F4` | Ignore the focused navigator comment box (or the next one from the caret) |
| (box focused) type / `Backspace` / `←` `→` | Edit the box's reply draft |
| (box focused) `Enter` | Send the reply to the navigator |
| (box focused) `Esc` | Leave the box and return to the buffer |
| `Cmd+K` `→` | Close the tabs to the right of the active one; unsaved tabs stay open |
| `Cmd+K` `Cmd+\` / `Cmd+K` `Opt+↓` / `Cmd+K` `Opt+←` | Split the editor up / down / left: the active file in a new group on that side. `Cmd+K` `Opt+↑` and `Cmd+K` `Opt+→` split up and right too, as `Cmd+Opt+←` / `→` focus the group on that side |
| `Cmd+K` `Shift+Cmd+\` | Split in Group: a second view of the active file beside it, in the same group |
| `Cmd+K` `Shift+←` / `Cmd+K` `Shift+→` / `Cmd+K` `Shift+↑` / `Cmd+K` `Shift+↓` | Move the active tab into the group on that side, opening a group there if there is none |
| `Cmd+K` `Shift+M` | Move the minimap to the editor's other edge |
| `Cmd+K` `S` | Select the active file as the compare anchor |
| `Cmd+K` `C` | Diff the active file against the compare anchor |
| `Cmd+K` `Cmd+D` | File: Compare Active File with Saved: diff the file on disk against the active buffer |
| `Cmd+K` `Cmd+C` | File: Compare Active File with Clipboard: diff the clipboard text against the active buffer |
| `Cmd+K` `W` | Close all editor tabs in every split, keeping pinned and unsaved tabs. `Cmd+K` `Shift+W` reopens them |
| `Cmd+K` `U` | Close the focused group's saved tabs, keeping unsaved and pinned ones |
| `Cmd+K` `E` | Reveal the active file in the Explorer tree |
| `Cmd+K` `O` | Copy into New Window: open the active file in a new terminal window showing just the file (Ghostty / iTerm2 / Terminal; macOS only) |
| `Cmd+K` `Shift+O` | Move into New Window: same, and close the file's tab here (macOS only; save unsaved changes first) |
| `Cmd+K` `Z` | Toggle Zen Mode: hide the activity bar, side bars, panel and status bar, and centre the editor; press again to restore |
| `Esc` `Esc` | Leave Zen Mode (two Escapes in the editor within half a second) |
| `Cmd+K` `V` | Toggle Live Run for the active Python file: re-runs as you pause typing and shows each line's values, output and exceptions (palette: "Python: Toggle Live Run") |
| `Cmd+K` `V` (Markdown) | Markdown: Open Preview to the Side: render the active Markdown file in the next editor group, updating as you type |
| `Cmd+K` `B` | Show the Testing view. There: Enter runs all, `s` stops, `r` re-discovers, `o` opens OUTPUT, `w` watches all; click a test's glyph to run it, its name to open it |
| `Cmd+K` `Enter` | Run the test at the caret (palette: "Testing: Run Test at Cursor") |
| `Cmd+K` `Shift+Enter` | Debug the test at the caret (palette: "Testing: Debug Test at Cursor"); Alt+click a gutter ▷ does the same. A launch.json debugpy configuration with `purpose` `"debug-test"` supplies pytest's settings |
| (palette) | Unbound by default: "Testing: Run All Tests" (`testing_run_all`), "Testing: Run Tests in Current File" (`testing_run_file`), "Testing: Rerun Failed Tests" (`testing_rerun_failed`), "Testing: Rerun Last Run" (`testing_rerun_last`) |
| `Cmd+K` `P` | Pin / unpin the active editor tab (palette: "View: Pin Editor" / "View: Unpin Editor") |
| `Cmd+K` `Cmd+Shift+P` | Python: Select Interpreter for this workspace. The Python status item opens the same picker. |
| `Cmd+K` `Shift+P` | Keep the active preview tab open as a real tab (palette: "View: Keep Editor") |
| `Cmd+K` `H` | Show incoming calls: a picker of the callers of the symbol at the caret; pick one and invoke again to walk up |
| `Cmd+K` `Shift+H` | Show outgoing calls: everything the function at the caret calls; each entry jumps to its definition |
| `Cmd+K` `Shift+U` | Show supertypes: the classes, traits or interfaces the type at the caret extends or implements |
| `Cmd+K` `Shift+D` | Show subtypes: the types that extend or implement the one at the caret |
| `Cmd+K` `Cmd+S` | Keyboard Shortcuts editor. Choose a command, press a shortcut, then press Enter to save or Esc to cancel. Also in Settings |
| `Cmd+K` `Cmd+U` / `Ctrl+K` `Ctrl+U` | **Undo Last Refactoring** from any tab. An intervening edit blocks the whole operation and names the affected file |
| `Cmd+K` `Shift+F` | Open the Search sidebar's query and results as a Search Editor tab; `Enter` or `F12` on a result line opens the match |
| `Cmd+K` `Shift+R` | Search Editor: Rerun: search again with the tab's `# Query:` header |
| `Cmd+K` `Cmd+Z` / `Ctrl+K` `Ctrl+Z` | Undo the last Search Replace All. Restores unchanged files from local history, skipping later edits and unsaved tabs |
| `Cmd+K` `Shift+G` | Toggle inline AI suggestions (off by default). `Tab` accepts the ghost text, `Ctrl+Right` its next word, `Ctrl+Down` its next line, `Esc` dismisses. Uses the `croft pair` model or `ANTHROPIC_API_KEY` |
| Command Palette "Rust: …" | rust-analyzer commands: **Expand Macro Recursively at Caret**, **Locate Parent Module**, **Open Cargo.toml**, **Rebuild Proc Macros and Build Scripts**, **Reload Workspace** |
| `Cmd+K` `Shift+E` | Run the code lens on the caret line (a menu when there are several). "Editor: Toggle CodeLens" hides code lenses |
| `Cmd+K` `Shift+V` | Open the symbol at the caret in its own tab; edits land in the file. Also on an OUTLINE row's right-click menu and `Alt+Enter` in Go to Symbol in Workspace |
| `Cmd+K` `M` | Maximize the active terminal pane across the panel (other terminals move to a right-edge rail); press again to restore |
| `Cmd+K` `F` | Toggle Format on Save: `Cmd+S` formats the file before writing |
| `Cmd+K` `Cmd+L` | Toggle the fold at the cursor: collapse the enclosing block to its header line, or expand it |
| `Cmd+K` `Cmd+0` | Fold All: collapse every foldable block in the buffer |
| `Cmd+K` `Cmd+J` | Unfold All: expand every collapsed block |
| `Cmd+K` `Cmd+/` | Fold All Block Comments: collapse every comment fold |
| `Cmd+K` `Cmd+1` … `Cmd+K` `Cmd+7` | Fold Level 1–7: collapse every fold that many levels deep or deeper, leaving the outer ones open |
| Command Palette: `Fold Recursively` / `Unfold Recursively` | Collapse or expand the fold at the cursor and every fold inside it. Command ids: `fold_recursively` / `unfold_recursively` |
| `Cmd+K` `Cmd+8` / `Cmd+K` `Cmd+9` | Fold / Unfold All Regions: collapse or expand every `#region … #endregion` pair |
| Command Palette: `View: Toggle Indent Guides` | Cycle indentation guides: cursor (default, only the caret block's one guide) → all → off. Setting: `indent_guides` |
| Command Palette: `Editor: Toggle Bracket Pair Colorization` | Colour brackets by nesting depth, unmatched closers in red (on by default; also in Settings) |
| Command Palette: `View: Toggle Render Whitespace` | Cycle whitespace glyphs (`·` spaces, `→` tabs): selection (default) → all → none; also in Settings |
| Command Palette: `View: Change Line Numbers (On, Relative, Interval, Off)` | Cycle the gutter's numbers: on (default) → relative → interval (every tenth line) → off. Setting: `line_numbers` |
| Command Palette: `Debug: Toggle Inline Values` | While stopped in the debugger, lines that mention a local show its current value (on by default; also in Settings) |
| Command Palette: `Workspaces: Add Folder to Workspace` | Pick a folder and add it as another workspace root. Also on a root row's context menu |
| Command Palette: `Workspaces: Remove Folder from Workspace` | Remove the Explorer-selected secondary root folder from the workspace. Also on its context menu |
| Command Palette: `Workspaces: Save Workspace As` | Save the current folder set as a `.code-workspace` file at a prompted path. Over an existing file it asks first and changes only `folders` |
| Command Palette: `Workspaces: Open Workspace from File` | Open the active editor's `.code-workspace`: re-root to its first folder and load its folder set. CLI: `croft project.code-workspace` |
| Mouse wheel | Scroll the pane under the pointer |

* `Cmd+K` `G`: the offer appears when a pane's foreground becomes `ssh <host>` for a host in `~/.ssh/config` and clears when the ssh ends or after 90 s.

* `Cmd+K` `Shift+L`: `lane_agent` in settings.json names an `agents.json` row (built in: claude, codex, aider, gemini); without it the pane is a plain shell. The lane comes back on relaunch, and closing it keeps the lane while a file in it has unsaved edits.

* `Cmd+K` `B`: tests are discovered on first open (`cargo test` for Rust, `pytest` for Python). Click a suite header's play glyph to run the suite, or a row's eye to watch that test or suite (it reruns on every save).

* `Cmd+K` `Shift+Enter`: when the test's last run failed in your own code, croft sets a temporary breakpoint at the assertion and removes it when the session ends.

* "Testing: Run Tests in Current File" runs a pytest file, a cargo module, a go package or a CodeQL test. For a cargo crate root, a `src/bin` file, an integration test and jest/vitest files, use Run All Tests.

* VS Code keybindings to `testing.runAll`, `testing.runCurrentFile`, `testing.reRunFailTests`, `testing.reRunLastRun`, and to `rust-analyzer.expandMacro`, `.parentModule`, `.openCargoToml`, `.rebuildProcMacros` and `.reloadWorkspace`, import onto the matching commands.

* `Cmd+K` `Shift+G`: `CROFT_COMPLETE_MODEL` / `CROFT_COMPLETE_URL` override the model; the key is sent only over https or to this machine. A language server that offers inline completions answers instead, with no model needed.

* `Cmd+K` `F`: a server that has not answered in 2 s, or a second `Cmd+S`, saves the file unformatted.

* `Cmd+K` `G`: the status bar says `Connected to <host> · Open workspace here?`; accepting runs "Remote: Open Workspace on This Pane's Host". A host whose provisioning failed is not offered again for a week.

* `Cmd+K` `Shift+L`: the worktree is cut beside the repo and the pane is named `Lane: <slug>`. The lane's Explorer root row shows the branch and seated agent (`agent/fix-login · ◆ claude ●`).

* "Agent: Close Worktree Lane" also closes the lane's pane (undoable with `Cmd+K Shift+T`) and its tabs.

* `Cmd+K` `Shift+Q`: a read-only participant, or a client of an unresponsive session, can always detach.

* `Cmd+K` `N` (editor focused): in a `--solo` session every participant sees the note under the same line. It follows the line as code moves, takes replies in its box, and its ✕ resolves it; the Explorer shows `✎N` per file.

* `Cmd+K` `Q` opens the instruction box.

* Fix with Navigator: the file opens at the diagnostic, and the navigator is told what was reported, by whom and where, with the server's quick fixes as hints. The row shows a spinner until the turn ends; with no navigator seated the action says so.

* Navigator comment boxes: `F4` moves the caret to the box's line, editing a reply leaves the buffer untouched, and `Enter` sends a comment-only turn.

* `Cmd+K` `W`: close an unsaved tab with `Cmd+W` to be asked about it.

* `Cmd+K` `O`: the new window hides the Explorer and terminal; the current window is untouched.

* Zen Mode restores exactly what was shown before. An `Esc` that closes a popup or clears a selection does not count towards `Esc` `Esc`.

* Live Run: line numbers go green for statements that ran and red for ones that never did.

* Markdown preview to the side: opens a new group to the right when there is none, follows the source as it scrolls, and stays rendered when the file is saved (VS Code's `markdown.showPreviewToSide`).

* Testing view: `s`, the ■ Stop control or "Testing: Cancel Test Run" stops a run or discovery. `o`, or the "see OUTPUT › Test Runner" pointer, opens the Test Runner channel; `↑`/`↓` or the scrollbar scroll.

* Debug Test: pytest runs under the project's venv with the `env`, `cwd`, `args`, `justMyCode` and other settings of the `"debug-test"` configuration. A cargo test runs under lldb-dap with the test name as its filter.

* Debug Test: a breakpoint you set yourself on the assertion line is left alone.

* Run Tests in Current File: a cargo module is named from its path (`src/a/b.rs` is `a::b`). Rerun Failed Tests runs exactly the tests the tree shows failed; Rerun Last Run repeats the last run as it was asked.

* While a test run is going, each Testing command says "Tests are already running".

* `Cmd+K` `Shift+U` / `Shift+D` need a language server with type hierarchy (clangd, gopls, jdtls and others).

* The Keyboard Shortcuts editor shows each command's shortcut and which command would lose it. Enter confirms the change and Esc cancels it. Changes take effect immediately and keep your comments in `keybindings.json`.
* To record a sequence, press Cmd+K (Ctrl+K on Linux), then the second key. For example, `mod+k mod+x` in `keybindings.json` uses the platform modifier for each key.
* Delete on a `(yours)` row removes the displayed binding and restores any default. Backspace also resets the row when the search box is empty.

* Search Editor uses VS Code's `.code-search` layout; several can stay open at once. Rerun uses the header's flags, includes and excludes too, and runs in the background.

* Inline AI suggestions appear after a pause in typing at the end of a line; a multi-line one hangs its further lines under the caret's line. An accepted suggestion is recorded as the navigator's writing.

* When a language server's inline completion rewrites what you typed, the old text is struck through with the new text beside it, and `Tab` replaces it.

* Rust commands are listed while rust-analyzer serves the active file. Expand Macro opens the expansion of the macro call or `#[derive]` under the caret in a Rust tab; Locate Parent Module jumps to the `mod` declaration; Open Cargo.toml opens the crate's manifest.

* Rebuild Proc Macros and Build Scripts, and Reload Workspace, refresh rust-analyzer after proc-macro output or a `Cargo.toml` edit went stale.

* Code lenses are the language server's clickable actions at the end of a symbol's line, such as "▶ Run Test" and "⚙ Debug"; click one to run it.

* `Cmd+K` `Shift+V`: the tab shows only that function or class and follows the symbol as the file changes.

* Folding: `// region` and similar markers count as regions. Without usable language-server fold ranges, folds come from indentation, `#region` pairs and comment runs; Fold All Block Comments then folds runs of two or more full-line comments.

* Indent guides have three modes: cursor (the default, only the focused editor's cursor block's one guide), all (every block, with the cursor's block highlighted), and off. Bracket colours leave brackets in strings and comments plain. Indent guides, bracket colours, whitespace, line numbers and inline values are persisted.

* Relative line numbers: the caret's line shows its number and the rest their distance from it (for Vim counts like `5j`). The caret's number is brighter.

* Inline values (`name = value`) cover the paused function from its header through the stop, refresh per stop and clear on resume.

* Add Folder: the Explorer shows it as a section, Quick Open and search span it with folder-name prefixes, and its language servers start per folder.

* Fold / Unfold Recursively are palette only: VS Code's `Cmd+K Cmd+[` / `]` collapse and restore terminal panes here.

* Remove Folder: the primary root is the launch identity; use Make Root to change it.

* Save Workspace As writes a VS Code-compatible file, with folder paths relative to it where possible.

### Customize Layout

Open it with the **⛶** icon at the top-right of the editor (or the welcome screen), the settings gear → **Customize Layout**, or **View: Customize Layout…** in the Command Palette. Every row is also a palette command; the palette query "layout" lists them all:

| Group | Options |
|-------|---------|
| Visibility | Activity Bar (**View: Toggle Activity Bar Visibility**), Primary Side Bar (`Cmd`/`Ctrl`+`B`), Secondary Side Bar (`Opt`+`Cmd`/`Ctrl`+`B`), Panel (`Ctrl`+`J`), Status Bar (**View: Toggle Status Bar Visibility**), Minimap (`Opt`+`Cmd`/`Ctrl`+`M`) |
| Auto-Hide Side Bar | Off by default. On, the primary side bar collapses when focus moves to the editor or a terminal (**View: Toggle Auto-Hide Side Bar**). See [LAYOUT.md](LAYOUT.md#auto-hide-side-bar) |
| Primary Side Bar Position | Left / Right (moves the activity bar with it); **View: Toggle Primary Side Bar Position** swaps it |
| Panel Alignment | Left / Center / Right / Justify (Justify spans the full width under the side bar); **View: Set Panel Alignment…** |
| Quick Input Position | Top / Center (where Command Palette / Go to File appears); **View: Set Quick Input Position…** |
| Zen Mode | `Cmd`/`Ctrl`+`K` `Z`; `Esc` `Esc` leaves it. Zen centres the editor unless `layout.zen_center_layout` is `false` |
| Centered Layout | Keeps the editor `layout.centered_layout_width` columns wide (120 by default) in the middle of its column; also **View: Toggle Centered Layout** |

Every choice except the side-bar / panel visibility persists across launches in `~/.config/croft/config.json`. While the terminal pane is focused, bare `Ctrl`+`B` goes to the app running there; `Cmd`+`B` always reaches croft.

* The popup stays open while you flip several toggles.

* Auto-Hide Side Bar: a reveal you asked for (`Cmd`/`Ctrl`+`B`, the activity bar, the popup row) is exempt from the next collapse.

## Command Palette

`Cmd`/`Ctrl`+`Shift`+`P` opens the Command Palette: type to fuzzy-search every command, `↑`/`↓` or `Ctrl+j`/`Ctrl+k` to move, `Ctrl+f`/`Ctrl+b` to move one page and select its first row, `Alt+n`/`Alt+p` to move one row down/up and wrap from the last result to the first and back, `Enter` to run, `Esc` to close. The surfaces card footer lists the navigation and page keys, and the boxed title lists `↑/↓ or Ctrl+J/K`. Each command shows its chord on the right; off macOS it reads `Ctrl` for `Cmd`, `Alt` for `Opt`, and `Super` for the few chords [LINUX.md](LINUX.md#the-command-modifier) lists.

| Command | Chord | Action |
|---------|-------|--------|
| Debug: Select and Start Debugging | palette only | Pick a `launch.json` configuration (or "Debug active file") and start it; `F5` and restart then launch that pick. A compound launches every configuration it names |
| Debug: Add Configuration… | palette only (also the last row of the picker above) | Build a configuration from prompts: debugger (Python, Rust / C / C++, Go, JavaScript / TypeScript), launch or attach, then each field. Added to `.croft/launch.json` and selected for `F5` |
| Debug: Restart | `Shift`+`Cmd`+`F5` | Restart the active debug session |
| Debug: Add Conditional Breakpoint | `Shift`+`F9` | Add or edit a conditional breakpoint at the cursor |
| Debug: Add Logpoint | `Shift`+`Alt`+`F9` | Add or edit a logpoint at the cursor: prints the message (`{expr}` interpolates) instead of pausing |
| Debug: Toggle Break on Raised Exceptions | `Alt`+`F9` | Break on raised (not just uncaught) exceptions |
| Debug: Attach to Python Process | `Ctrl`+`F5` | Pick a running CPython 3.14+ process and attach a `pdb` REPL in a croft terminal, using `sudo` when the OS requires it |
| Preferences: Color Theme | `Cmd`+`K` `Cmd`+`T` | Pick the active color theme (also via the settings gear) |
| Session: Participants | `Cmd`+`K` `A` | List who is attached to this multiplayer session (docs/MULTIPLAYER.md); pick one to grant/revoke write control or disconnect. The status bar shows an "N attached" badge |
| Markdown: Run Code Block at Cursor | `Cmd`+`Enter` | Run the runnable fence under the caret in a Markdown source, after a confirm popup. Use the palette when the terminal sends `Ctrl`+`Enter` as `Enter` |
| Select All | `Cmd`+`A` | Select the whole active editor buffer. On Linux use `Ctrl`+`A` |
| View: Focus Left Editor Group / View: Focus Right Editor Group | `Cmd`+`Opt`+`←` / `Cmd`+`Opt`+`→` | Focus the left / right editor group while split. Use the palette on Linux, where `Ctrl`+`Alt`+arrows switch desktop workspaces |
| Terminal: Focus Next Terminal / Terminal: Focus Previous Terminal | `Cmd`+`]` / `Cmd`+`[` | Focus the terminal pane and cycle to the next / previous terminal. Use the palette on Linux, where `Ctrl`+`[` is `Esc` |
| Go to Implementations | `Cmd`+`F12` | Go to the implementors of the trait / interface at the caret. Use the palette on Linux, where `Ctrl`+`F12` is Go to Type Definition |
| C/C++: Switch Header/Source | `Alt`+`O` | Open the counterpart of a C, C++ or Objective-C source or header |
| Explorer: Jump to Directory (zoxide) | `Cmd`+`Z` in the Explorer | Open the zoxide jump popup from any pane. In the Explorer on Linux use `Ctrl`+`Z` |
| Session: Detach | `Cmd`+`K` `Shift`+`Q` | Detach this client; the session keeps running. Run the same `croft attach` / `croft remote` command to reattach |
| File: New Untitled Text File | `Cmd`+`N` (from the editor or the side bar) | A scratch tab (`Untitled-1`, `Untitled-2`, …) with no file behind it; saving asks where to write it |
| File: New File… / File: New Folder… | palette only (`Cmd`+`F` / `Cmd`+`Shift`+`N` while the Explorer is focused) | The Explorer's create prompt from any pane: beside the active file, or in the Explorer selection when the Explorer has focus or no file is open |
| Select All | `Cmd`+`A` | Select the whole active editor buffer. On Linux use `Ctrl`+`A` |
| View: Show Ports / View: Show Captures | palette only | Show and focus the PORTS / CAPTURES tab of the bottom panel |
| Output: Select Channel… | palette only | Pick an OUTPUT channel and show it |
| View: Close Other Editors in Group | `Cmd`+`K` `Shift`+`X` | The tab menu's **Close Others**: close every other tab of the focused group except pinned tabs; other splits are untouched |
| View: Close Editors to the Right in Group / View: Close Saved Editors in Group / View: Close All Editors | `Cmd`+`K` `→` / `Cmd`+`K` `U` / `Cmd`+`K` `W` | The tab menu's **Close to the Right**, **Close Saved** and **Close All** on the active tab (Close All covers every split) |
| View: Split Editor Up / View: Split Editor Down / View: Split Editor Left | `Cmd`+`K` `Cmd`+`\` / `Cmd`+`K` `Opt`+`↓` / `Cmd`+`K` `Opt`+`←` | The tab menu's **Split Up**, **Split Down** and **Split Left** (under **Split & Move**) on the active tab |
| View: Split Editor in Group | `Cmd`+`K` `Shift`+`Cmd`+`\` | The tab menu's **Split in Group** on the active tab |
| View: Move Editor into Group Above / Group Below / Left Group / Right Group | `Cmd`+`K` `Shift`+`↑` / `Shift`+`↓` / `Shift`+`←` / `Shift`+`→` | The tab menu's **Move Above**, **Move Below**, **Move Left** and **Move Right**: the active tab into the group on that side, or a new group there |
| View: Copy Editor into New Window / View: Move Editor into New Window | `Cmd`+`K` `O` / `Cmd`+`K` `Shift`+`O` | The tab menu's **Copy into New Window** / **Move into New Window** on the active tab (macOS only) |
| File: Reveal Active File in Explorer View | `Cmd`+`K` `E` | The tab menu's **Reveal in Explorer View** on the active tab |
| View: Toggle Minimap Side | `Cmd`+`K` `Shift`+`M` | The minimap menu's **Side** rows: the strip to the editor's other edge |
| View: Pin Editor / View: Unpin Editor | `Cmd`+`K` `P` | The tab menu's **Pin** / **Unpin** on the active tab; the palette lists only the one that applies |
| View: Keep Editor | `Cmd`+`K` `Shift`+`P` | The tab menu's **Keep Open**: the preview tab stays when the next file opens (also found as "keep open") |

**Terminal: Search & Replace from Last grep/rg** (palette-only) seeds the Search sidebar from the last `grep`/`rg`/`git grep` command run in the focused terminal (pattern, flags, paths and types) and runs it.

* A search that cannot be reproduced exactly (`-v`, `-L`, `-f FILE`, `-z`, piped input, an unknown type, a path outside the workspace) is refused with the reason.

* An output limit (`| head`, `-m NUM`) is not carried over: the Search panel can list more matches than the terminal showed, so check the results before Replace All.

* The grep/rg search is scoped to the paths and rg `-t`/`-T` types the command searched, resolved from the pane's directory. Case is sensitive unless the command said otherwise.

* Debug: Attach to Python Process uses PEP 768 `sys.remote_exec` (CPython 3.14+).

* View: Close Other Editors in Group is not on VS Code's `⌥⌘T`: iTerm2 keeps that for New Tab and many Linux desktops for a new terminal.

* The Keyboard Shortcuts view shows chords with the same per-platform modifiers as the palette.

* Debug: Add Configuration… asks for name, program, arguments, working directory, environment and pre-launch task to launch; port (Python, Node) or process id (lldb, delve) to attach.

* Debug: Add Configuration…: Enter on a blank optional field skips it; a value that does not fit is refused with the reason and offered back. `.croft/launch.json` is created if needed.

* A key bound in `keybindings.json` to Close Others shows in the tab menu. Bound Pin / Unpin leave a tab already in that state alone.

* View: Show Ports / Show Captures focus the tab, so its keys work at once.

* Search & Replace from Last grep/rg carries `-i`/`-s`/`-S`, `-w`, `-x`, `-F`/`-E`, `-g`; several `-e` patterns become one regex. Case matches the tool (smart case for `-S` and ag).

* In a pipeline or list (`clear; grep -rn x src | head`) it reads the last search. Replace All then covers every seeded match at once (`:cdo`-style).

## Settings, custom keybindings & snippets

All three live under `~/.config/croft/` and open from the Command Palette. Opening one that does not exist yet seeds it with a working example.

| Command | Opens | Notes |
|---------|-------|-------|
| Preferences: Open Settings | a searchable settings hub | Fuzzy-search the toggleable settings; `Enter` flips a toggle. Also opens the Color Theme picker and the JSON files below |
| Preferences: Open Settings (JSON) | `config.json` | Only the keys you set; every other setting stays at its default. Edits apply on the next launch |
| Preferences: Open Keyboard Shortcuts (JSON) | `keybindings.json` | Rebind any palette command; **applies on save** |
| Preferences: Configure User Snippets | `snippets.json` | Define snippets; **applies on save** |

**Custom keybindings.** `keybindings.json` is a JSONC array (`//` and `/* */` comments and trailing commas are fine) of `{ "key": …, "command": … }`:

* `key` is a chord like `ctrl+shift+p`, `cmd+,`, `alt+up`, or `f2`. Modifiers are `ctrl`, `alt`/`opt`, `shift`, `cmd`/`super`, and `mod` (Cmd on macOS, Ctrl elsewhere).

* `command` is a palette command id (see the ids in `Preferences: Open Settings`, e.g. `save_file`, `quick_open`, `toggle_terminal`).

* A bound chord wins over the built-in default for the same chord.

* `when` is optional: `"when": "editor"` fires the chord only while the editor has focus, `"when": "file_tree"` only while the Explorer has focus; there it wins over a row for the same chord with no `when`. `terminal` and `tab_strip` are mouse-only and are refused on a chord with a warning.

Keyboard chords apply while any pane except the terminal is focused, and only when they carry a modifier or are function keys. Mouse gestures bind in the same file under different rules (see [Mouse bindings in `keybindings.json`](#mouse-bindings-in-keybindingsjson)).

In iTerm2, reserved `Cmd` chords must be forwarded first (`croft setup-iterm2`); `Ctrl`/`Alt`/function-key bindings always reach croft. Ghostty forwards everything after `croft setup-ghostty`.

**User snippets.** `snippets.json` uses VS Code's global snippets format (JSONC): an object keyed by name, each with a `prefix` (a string or an array), a `body` (a string or an array of lines), and an optional `scope` (comma-separated language ids).

Type a prefix and press `Tab` to expand it, or pick it from the completion popup and accept with `Enter`/`Tab`. A snippet or file croft cannot read is skipped and named in OUTPUT · Snippets.

In a file no language server takes, completion also offers the words already in the open documents of its language (setting `word_based_suggestions`): Ctrl+Space in a Makefile, a `.env` or a note offers `BUILD_DIRECTORY` once it is typed anywhere.

**Project snippets.** Every `.vscode/*.code-snippets` file and `.croft/snippets.json` in each workspace folder loads too, in the same format. On a prefix both define, your `snippets.json` wins `Tab`; changes to these files apply within a couple of seconds.

The body uses VS Code tab-stop syntax: `$1`, `$2`, … are stops visited in order with `Tab`, `$0` is the final caret, and `${1:name}` seeds a stop with selected placeholder text. A body line's leading `\t` is one indent level, inserted as the file's own indent unit.

Variables: `$TM_FILENAME`, `$TM_FILENAME_BASE`, `$TM_DIRECTORY`, `$TM_FILEPATH`, `$RELATIVE_FILEPATH`, `$WORKSPACE_NAME`, `$WORKSPACE_FOLDER`, `$TM_SELECTED_TEXT`, `$TM_CURRENT_LINE`, `$TM_CURRENT_WORD`, `$TM_LINE_INDEX`, `$TM_LINE_NUMBER`, `$CLIPBOARD`, `$LINE_COMMENT`, `$BLOCK_COMMENT_START`, `$BLOCK_COMMENT_END`, `$RANDOM`, `$RANDOM_HEX` and `$UUID`.

Local date and time: `$CURRENT_YEAR`, `$CURRENT_YEAR_SHORT`, `$CURRENT_MONTH`, `$CURRENT_MONTH_NAME`, `$CURRENT_MONTH_NAME_SHORT`, `$CURRENT_DATE`, `$CURRENT_DAY_NAME`, `$CURRENT_DAY_NAME_SHORT`, `$CURRENT_HOUR`, `$CURRENT_MINUTE`, `$CURRENT_SECOND`, `$CURRENT_SECONDS_UNIX`, `$CURRENT_TIMEZONE_OFFSET`.

When nothing is selected, `$TM_SELECTED_TEXT` is empty and `${TM_SELECTED_TEXT:default}` inserts the default. Unknown variables become placeholders holding their names.

Repeated stops mirror typing, deletion and paste. In `<${1:div}>$2</$1>`, changing `div` updates both tags. Each bare `$1` inherits the first placeholder's default text. Press `Tab` to advance the group or `Esc` to end the session. Mirrored fields insert punctuation literally and stop deletion at the field boundaries.

Regex transforms such as `${TM_FILENAME/(.*)\\..+$/$1/}` stay literal. A choice such as `${1|a,b|}` inserts the first option without opening a picker. `croft import-vscode` warns about both limitations.

* The settings paths are the same on macOS and Linux. A new `config.json` starts empty, and the settings hub stays open after `Enter`.

* Plain typing and the terminal's control keys are never shadowed by a custom chord.

* Snippets: an array `prefix` lets one snippet answer to several words; omit `scope` for every language. An unreadable snippet is skipped and the rest still load; a file that does not parse loads no snippets and says why in OUTPUT · Snippets.

* Project snippets on a shared prefix still show in completion. Their file changes apply whether made in croft or by a `git pull`.

* Snippet bodies: continuation lines are re-indented to the caret. Language-server completions that arrive as snippets expand the same way.

## Explorer (file tree)

| Keys | Action |
|------|--------|
| `↑` / `↓` / `j` / `k` | Move selection down / up one row. After a file preview, follow the selected file until you leave the Explorer |
| `Enter` | Pin the file and focus the editor, or expand or collapse a folder |
| `Ctrl`+`O` | Same activation as `Enter`: open a file and focus the editor; on a folder, expand or collapse it |
| `o` | Collapse the selected file's folder and select that folder row (does not open the file); on a folder it does nothing |
| `/` | Start Explorer name search: the query is shown on the `EXPLORER` header line and matches file/folder names containing the typed text case-insensitively (including inside collapsed folders). The first match is centered in the viewport |
| `Enter` / `n` / `p` / `Esc` (in search) | `Enter` confirms the query, then `n` / `p` jump to the next / previous match with wrap-around; `Esc` cancels search mode and clears the query from the header. Backspace edits the query while typing |
| `→` | Preview a file without leaving the tree; on a folder, expand it |
| Click a file | Preview it with the keyboard still in the tree for F2, Delete and navigation. Double-click pins the tab and focuses the editor. Clicking a folder toggles it and keeps focus in the tree |
| `←` / `h` | Collapse the selected folder; on a selected file, `h` collapses the folder holding it and selects that folder (`←` leaves a file alone) |
| `l` | Expand the selected folder (on a file it does nothing) |
| `Shift`+`↑` / `↓` / `PageUp` / `PageDown` / `Home` / `End` | Extend multi-selection from the anchor row |
| `Shift`+click | Extend multi-selection across a range |
| `Alt`/`Option`+click or `Ctrl`+click | Toggle a single row in or out of the selection |
| `Ctrl`+`A` / `Cmd`+`A` | Select every visible row |
| `Esc` | Clear the multi-selection |
| `Ctrl`+`Enter` on a file | Open and pin it in an adjacent editor, creating a split if needed |
| `Shift`+`Alt`+`F` on a folder | Find in Folder. Search uses `./folder` for simple paths and an exact directory URL for multiple roots or special characters |
| `Shift`+`Alt`+`C` / `Ctrl`+`Alt`+`C` / `Cmd`+`Opt`+`C` | Copy selected absolute paths to the system clipboard, one per line |
| `Ctrl`+`K` `Ctrl`+`Shift`+`C` (Linux) / `Cmd`+`K` `Cmd`+`Shift`+`C` (macOS) / `Ctrl`+`Alt`+`Shift`+`C` / `Cmd`+`Opt`+`Shift`+`C` | Copy selected paths relative to each file’s workspace root |
| `F2` | Rename the selected entry. Typing or pasting replaces the file stem or the whole folder name. Use `Ctrl`+`A` / `Cmd`+`A` to include the extension, or hold `Shift` with arrows, `Home` or `End` to adjust the selection |
| `Ctrl`+`C` / `Cmd`+`C` | Copy selected paths to the explorer clipboard |
| `Ctrl`+`X` / `Cmd`+`X` | Cut selected paths |
| `Ctrl`+`V` / `Cmd`+`V` | Paste into the focused folder (move on Cut, copy on Copy) |
| `Ctrl`+`Z` / `Cmd`+`Z` | Undo the last Explorer file operation (rename, move, copy, create, or delete), or open the zoxide jump popup when there is nothing to undo. In the zoxide popup, `Ctrl`+`J`/`Ctrl`+`K` move one row, `Alt`+`N`/`Alt`+`P` move one row down/up and wrap at the ends, and `Ctrl`+`F`/`Ctrl`+`B` page to the new page's first row; picking a directory re-roots the workspace and `cd`s the terminal. If zoxide or its shell hook is missing, the popup offers setup |
| `Ctrl`+`Shift`+`Z` / `Cmd`+`Shift`+`Z` | Redo the last undone Explorer file operation |
| Drag a row onto a folder | Move the selection into it (`Alt`-drag to copy instead) |
| `Delete` / `Backspace` / `Cmd`+`Backspace` | Move every selected path to the OS Trash after a confirmation popup (`Enter` to trash, `Esc` to keep) |
| `Cmd`+`Opt`+`R` (macOS) / `Ctrl`+`Alt`+`R` (Linux) | Reveal in Finder or open the containing folder locally |
| Right-click | Cut, Copy, Paste, Rename, Delete, Copy Path, Copy Relative Path, Open to the Side, Find in Folder, reveal locally, or open a new integrated terminal in the selected folder or file’s parent. Empty space offers New File and New Folder |
| New File, New Folder or Rename | Enter a relative path such as `src/api/routes.py` to create missing folders. Rename also accepts `../` within the same workspace folder |
| Click the Explorer root-folder icons | New File, New Folder, Refresh Explorer, Collapse Folders; shown while the Explorer is focused. New File / New Folder are also `Cmd+F` / `Cmd+Shift+N` |
| Click the `⋯` button on the EXPLORER title line | Open the "Views and More Actions" menu: toggle the Explorer's sub-views (Open Editors, Folders, Outline, Timeline, and Dependencies when the root has a recognized manifest). Choices persist across launches |
| Click a row in OPEN EDITORS | Activate that editor's tab (unsaved tabs show a dot) |
| Click the Save All icon on the OPEN EDITORS header | Save All (as `Ctrl+Alt+S` / `Cmd+Opt+S`); shown while the section is expanded |
| Click a commit in TIMELINE | Open that commit's diff for the active file in a read-only editor tab |
| Click a local snapshot in TIMELINE | Diff that local-history snapshot (croft takes one on every save) against the working file |
| Command Palette: `Local History: Restore Snapshot` | Write the snapshot shown in the open TIMELINE diff back over the working file |

* Zoxide jump: the popup ranks directories by frecency and shares one database with the shell's `j` command.

* When zoxide is missing, press `y` in the jump popup to install it and add its `j` hook to the displayed shell file. Press `n` or `Esc` to leave both unchanged. The hook is marked `croft zoxide (managed)` in `~/.zshrc` or `~/.bashrc`.

* On supported Linux and macOS hosts, croft checks the [zoxide 0.11.0 release](https://github.com/ajeetdsouza/zoxide/releases/tag/v0.11.0) archive against the SHA-256 digest built into croft and installs the executable at `~/.croft/bin/zoxide`. On Termux it runs `pkg install -y zoxide`. An existing installation on `PATH` takes priority.

* The popup remembers an install failure across launches for the current release and platform. Press `y` to retry. An existing file at the managed destination is left intact.

* If zoxide is installed but your rc has no `zoxide init` line and its list is empty, the popup offers the hook alone, the same way.

* Root-folder icons sit right-aligned on the root folder row. In the `⋯` menu each shown sub-view has a checkmark.

* OPEN EDITORS highlights the active tab.

* Opening a file (click or Enter in the Explorer, Go to File, a tab switch, a search result, or a terminal link) expands every folder holding it and centers its row in the Explorer. The active file row and its parent folder row stay highlighted with the accent band even while the editor has focus. If you later collapse the folder holding the active file yourself, syncing the unchanged active file does not reopen it.

## Search sidebar

| Keys | Action |
|------|--------|
| Type | Live `.gitignore`-aware workspace search as you type, with no cap on matches. Unsaved buffers are searched too. The caption counts every occurrence ("4 results in 2 files") |
| `Ctrl`+`Enter` in the query | Insert a line break (`↵`). A literal line break, an explicit regex line break such as `\n` or dotall `(?s)` searches across lines in UTF-8 files up to 50 MiB. Use `\r?\n` to include CRLF. Rows show the matched line range |
| Click `Aa` / `ab` / `.*` (inset at the right of the search field) | Toggle case-sensitive / whole-word / regex; active toggles show an accent chip |
| `Alt`+`C` / `Alt`+`W` / `Alt`+`R` | Same toggles from any Search input (palette: "Search: Toggle Match Case" / "Toggle Match Whole Word" / "Toggle Use Regular Expression"). On macOS the terminal must send Option as Alt |
| `Alt`+`P` | Toggle Preserve Case for Replace: a match's capitalisation carries over to its replacement (palette: "Search: Toggle Preserve Case") |
| Click the header refresh icon | Re-run the current query |
| Click the header clear icon | Clear the search query and results |
| Click the left chevron (`▸`/`▾`), or `Ctrl`/`Cmd`+`Shift`+`H` from anywhere | Expand / collapse the Replace row (the chord only opens it). While a replacement is typed, each result row previews the match crossed out beside its replacement |
| Click `↶` in the Search header | Undo the most recent Replace All. Each rewritten file also has a labelled checkpoint in its Timeline |
| Type in Replace, then `Enter` or click the replace-all icon | Confirm "Replace N occurrence(s) across M file(s)?": `Enter`/`Y` rewrites on disk, `Esc` cancels. Files with unsaved changes are skipped and named. Regex mode honours `$1`, `$&` and `$$` |
| Click the `...` icon, or `Alt`+`D` in a Search input | Expand / collapse the "files to include" and "files to exclude" glob inputs (palette: "Search: Toggle Search Details") |
| Type globs into include / exclude | Restrict the search to / from matching files (comma-separated; `*.rs` matches at any depth, a folder name covers everything inside it). An invalid glob shows in red above its box |
| `Tab` | Cycle focus through the visible inputs (search → replace → include → exclude) |
| `↑` / `↓` + `Enter`, or click a result | Open the file at the matched line in the preview tab |
| `F3` / `Alt`+`F3` | While the Search side bar is open with results, from any pane: open the next / previous result (wrapping at both ends) in the preview tab without moving keyboard focus. With no results F3 keeps its usual per-pane meaning. The header's clickable `F3` / `Alt+F3` chips beside its actions do the same step |
| `F2` / `F3` | While the Source Control side bar is open with CHANGES files (workspace or history detail), from any pane: open the previous / next CHANGES file's diff without moving keyboard focus. Stops at both ends (no wrap). 顺序随 CHANGES 当前显示方式：平铺按 section 顺序 + 列表原始行序，tree 按目录树完整展开的深度优先显示顺序（目录按名排序，目录内文件保持原顺序；折叠目录不影响 F2/F3 遍历）。The clickable `↑` / `↓` arrows at the right of the CHANGES header do the same (hover: `Previous file in CHANGES (F2)` / `Next file in CHANGES (F3)`). With no CHANGES files, another sidebar view or a hidden sidebar, F2/F3 keep their usual per-pane meaning; modified F2/F3 (Shift/Alt) are not intercepted |
| `Alt`+`J` / `Alt`+`K` | While the Search side bar has focus: open the next / previous result (wrapping at both ends) in the preview tab without leaving the Search side bar, so the keyboard stays on the results instead of switching editor tabs. With no results nothing happens |
| `/` in the non-editing state | Find in Files (`Ctrl`+`Alt`+`F`, right-click Find in Files) lands in result navigation with the query unselected and no field focused. Type nothing into the query until entering editing: `/` focuses the query for editing, `Tab` steps to the next visible input and edits it, or click an input directly. Until then plain characters, Backspace, select-all and paste are ignored, while `Up`/`Down`, `Enter`, `Esc`, F3/`Alt`+F3 and `Alt`+J/`Alt`+K work on the results. In Vim mode `Ctrl`+`W` `h`/`j`/`k`/`l` navigates panes from the non-editing Search side bar like every other side-bar view; while a Search field is editing, `Ctrl`+`W` still deletes the word before the caret |
| Double-click a result | Pin its tab, so the next result opens beside it |

* Two matches on one line count as two results, the same count the Replace All confirmation gives.

* `Alt`+`C` / `W` / `R` on macOS: set iTerm2's Option key to "Esc+". A terminal that types `ç` / `∑` / `®` instead keeps typing them.

* Replace All: `$1` is a capture group, `$&` the whole match, `$$` a dollar. Any other `$NAME` or `$N` that names no group stays as typed; `$10` with fewer than ten groups is `$1` then `0`.

* After Replace All the search re-runs.

* Toggle Search Details is `Alt`+`D`: VS Code's `Ctrl+Shift+J` is croft's maximize-terminal.

* Include / exclude globs: a folder name such as `tests` or `src/widgets` covers everything inside it, `*.{ts,tsx}` is one glob, a glob that doesn't compile shows as `invalid glob: …`, an include box with no valid glob matches nothing, and editing re-runs the search live.

## Source Control sidebar

| Keys | Action |
|------|--------|
| Type in the message box | Edit the commit message; the box grows a row per line up to six, then scrolls. Pasted text keeps its line breaks. Dragging the divider under it resizes it from one row up to the space the panel has available (beyond the six-row automatic-growth cap, still leaving room for the Commit button and change list) |
| Mouse wheel over the message box | Scroll the commit message vertically without moving the caret or editing the text; the scrolled position stays until the next edit or cursor move brings the caret's line back into view (wheel over CHANGES still scrolls the change list, and wheel over COMMITS scrolls the graph) |
| `Enter` / `Shift`+`Enter` / `Alt`+`Enter` | Start a new line in the commit message; `Up` / `Down` move between its lines. `Ctrl`+`Enter` / `Cmd`+`Enter` do nothing — no keyboard shortcut commits |
| `Home` / `End` | Start / end of the caret's line in the commit message; with `Ctrl`, the start / end of the whole message |
| Click ✓ Commit | Commit with the message: only the staged changes when anything is staged, otherwise every tracked change (Commit & Push / Commit & Sync in the caret menu or Command Palette follow the same rule). Commits are mouse-only: pressing `Enter` in the message box only inserts a newline |
| `Tab` / `Shift`+`Tab` | Step between Source Control's REPOSITORIES (shown while several open folders are repositories), message box, change list and COMMITS, in that order (an empty change list is skipped). In history detail the order is the read-only message box (skipped when COMMIT is folded), the CHANGES file list (skipped when empty) and COMMITS. In REPOSITORIES: `Up` / `Down` and `Home` / `End` move, `Enter` or `Space` shows that repository, as a click on its row does. In COMMITS: body 第一行固定为 `working tree`，`Up` / `Down`、`Home` / `End` 和 `PageUp` / `PageDown` 在 working tree 与 commit 行之间移动（`Home` 选 working tree，`End` 选最旧的 commit；进入 COMMITS 且没有任何选中时默认选 working tree）；移动选中后立即像鼠标点击一样更新 CHANGES 与 COMMIT，无需再按 `Enter`（选中 commit 立即打开其历史详情，选中 working tree 立即关闭详情回到可编辑工作区视图，选中未变化的边界按键不重复加载），`Enter` 仍可打开当前选中 commit 的详情，`Left` / `Right` collapse and expand the section. 在 COMMITS 中按 `j` / `k` 沿当前提交的父 / 子提交做分支导航：单候选直接跳转，merge 或分叉节点打开分支选择弹窗（`Enter` 确认跳转、`Esc` 取消）；跳转（含弹窗确认跳转）后立即像点击 commit 行一样加载并显示目标提交的历史详情，CHANGES 与 COMMIT 无需再按 `Enter` 就会更新，键盘焦点仍在 COMMITS；无候选或取消/点击外部关闭弹窗时不跳转、不打开新详情. `R` in REPOSITORIES, the change list or COMMITS refreshes (Command Palette "Git: Refresh") |
| COMMITS 中按 `/` 或 `Ctrl`+`F` | 打开按 commit 号或 commit message 查找弹层（点击标题行右侧查找图标亦可）：输入 commit 号前缀、完整 40 位 hash 或 commit message（不区分大小写；message 支持子串与空格分隔的多词，词顺序无关；前导 `#` 强制仅按 hash 前缀查找；可直接键入、`Ctrl`+`V` / `Cmd`+`V` 或终端括弧粘贴）即自动跳到并居中第一个匹配提交；`Enter` / `F3` / `Ctrl`+`J` / `Ctrl`+`N` / `Down` / `Tab` 下一个匹配，`Shift`+`Enter` / `Shift`+`F3` / `Alt`+`F3` / `Ctrl`+`K` / `Ctrl`+`P` / `Up` / `Shift`+`Tab` 上一个匹配（首尾循环），也可点击 `↑ Prev` / `↓ Next`、匹配行或使用滚轮；`Esc` 或点击弹层外关闭。COMMITS 每行按 摘要 → 提交人 → short commit 号 → 日期 排列；日期按北京时间显示（当年 `M/D`，非当年 `YYYY/M/D`），不再显示 `ago`；侧栏较窄时按 日期 → 提交人 → short commit 号 的优先级隐藏右侧列，保证摘要可读。Find Commit 匹配列表的时间列同样按北京时间显示日期 |
| `Tab` / `Shift`+`Tab` in a folder with no repository | Step between the card's buttons (Initialize Repository, or one Open per repository found in a subfolder) and REPOSITORIES; `Up` / `Down` move between the buttons too. `Enter` or `Space` presses the one with the keys, `R` refreshes. Command Palette "Git: Initialize Repository" is the card's Initialize |
| `Tab`, or `Down` on the message's last line | Move to the change list: `Up` / `Down` select, `Enter` opens the diff, `Space` or `S` stages, `U` unstages, `Backspace`, `Delete` or `D` discards (confirms first), `Tab` returns. `T` toggles the CHANGES file view between flat list and tree (same as clicking the icon at the right of the CHANGES header; the icon shows the target view: `T` in flat view to switch to tree, `F` in tree view to switch back to the flat list; hover: `Switch CHANGES to tree view` / `Switch CHANGES to flat list`). In tree view `Up` / `Down` walk directory rows and files, `Enter` on a directory folds/unfolds it (on a file it opens the diff), and `Left` / `Right` fold/unfold the selected directory (on file rows they keep folding/unfolding the section). Clicking a directory row selects it and folds/unfolds it. 平铺切到 tree 时展开当前选中文件的祖先目录；tree 切回平铺时把选中的目录折算为该目录下第一个文件 |
| `B` in the change list, REPOSITORIES or COMMITS | Fold or unfold the commit composer (message box and Commit button); in history detail, fold or unfold the read-only COMMIT message box (the Message stop keeps plain letters for typing in either mode). Same as clicking the COMMIT header or Command Palette "Git: Toggle Commit Box" |
| Command Palette "Git: Commit" / "Git: Push" / "Git: Pull" / "Git: Sync" / "Git: Checkout to…" / "Git: Stash" | The Commit button's and the menus' actions, each bindable in `keybindings.json` |
| Command Palette "Git: Open Changes" / "Git: Stage Changes" / "Git: Unstage Changes" / "Git: Discard Changes" | Open the diff of, stage, unstage or discard (confirms first) the open file, or a diff tab's file. In the change list they act on the selected row and their keys are the list's own `Enter`, `S`, `U` and `D`. A file with changes in both sections unstages its staged part and stages, opens or discards its unstaged part |
| Click a change row | Open that file's diff against HEAD in a side-by-side diff tab, reused on the next click. Click the right (working-tree) column to edit in place (live diff recomputation, `Cmd/Ctrl+S` saves, `Cmd/Ctrl+Z` undoes, `Esc` leaves editing); the left column stays read-only. With unsaved edits, hunk actions ask for a save first. In history detail, clicking a CHANGES row opens a side-by-side diff whose left/right titles show `<old file name?> @ <parent short hash> ↔ <file name> @ <short hash>` (the left title is `/dev/null` for a root commit; titles use the file name only so deep paths cannot clip the commit hash; in a comparison `<old file name?> @ <left short> ↔ <file name> @ <right short>`; Compare with Working Tree uses `<old file name?> @ <short hash> ↔ <file name> @ working tree`, where the right side is the real working file: `Enter` opens it at that line as an editable text tab whose save refreshes the diff, and `R` / `Alt`+`Right` / the seam `→` reverts the hunk into it, creating missing files and parent directories), reused for the same file |
| 点击 COMMITS 标题行 `?` 左侧的 `↗`，或按 `Ctrl`+`Alt`+`G` / `Cmd`+`Opt`+`G`（命令面板 `Git: Open COMMITS in Editor`） | 把 COMMITS 像打开文件一样作为编辑器标签页打开：编辑区获得完整宽度并显示完整的 `▾ COMMITS ¥ $ All Branches ... ? *` 标题行（编辑器里的标题行不再重复画 `↗`）。该编辑器标签页活动时侧栏不再绘制 COMMITS，Tab 顺序跳过隐藏的 COMMITS；再次点击 `↗` 复用并聚焦已有 COMMITS 标签而不是新建；关闭标签（或切到其他编辑器标签）后侧栏恢复 COMMITS。编辑器标签页里的图保留与侧栏相同的鼠标点击/滚轮/滚动条/右键与键盘操作（方向键、Home/End、PageUp/PageDown、j/k、Enter、f、s、/、Ctrl+F、r）；Tab / Shift+Tab 不离开图，Alt+J/K 仍切换编辑器标签（查找栏打开时同样切换并清理查找栏）；关闭其他标签使 COMMITS 成为活动标签时清理文本查找栏与 Vim 临态；编辑器 COMMITS 中 Ctrl+点击进入比较、Ctrl+Shift+点击仍是 Go Back；Vim 模式用 Alt+W（非 Vim 模式或不在 Vim `Ctrl`+`w` 窗口前缀时用 Ctrl/Cmd+W）关闭标签，Vim 的 `Ctrl`+`w` 仍是窗口前缀，`Ctrl`+`w` `h`/`j`/`k`/`l` 可在 COMMITS 及其它分栏间导航 |
| Click a COMMITS row, or `Enter` in COMMITS | Select the commit and show its history detail in Source Control: CHANGES lists its changed files (`A`/`M`/`D`/`R` badges and line counts); COMMIT shows the full message read-only (no cursor, no text input). It no longer opens the old whole-patch tab. Up / Down, Home / End and PageUp / PageDown scroll the read-only message box, and the mouse wheel over the read-only message box scrolls it too (wheel over CHANGES scrolls the file list); `Up` / `Down` move the CHANGES selection and `Enter` opens the selected file's diff. Hovering the read-only message box shows a tips popup with the complete message (all lines, even when the box is shortened or scrolled). 在 COMMITS 中用方向键、PageUp/PageDown、Home/End 移动选中（以及按 `j` / `k` 分支导航、含分支弹窗确认）时，立即像鼠标点击一样更新 CHANGES 与 COMMIT，无需再按 `Enter`。点击固定在 COMMITS 第一行的 `working tree` 行（或用方向键选中它）立即回到工作区视图：CHANGES 显示当前 working tree 相对 HEAD 的改动，COMMIT 恢复为可编辑输入框与 Commit 按钮，可设置 message 并提交。单 commit 或与 working tree 比较的详情展开时，COMMIT 标题区域显示提交人与详细北京时间 `YYYY-MM-DD HH:MM:SS (+08:00)`（窄侧栏时提交人在标题行、完整时间紧邻下一行），折叠时隐藏详细时间并保持原标题贴底布局；两 commit 比较没有单一作者/时间，不显示该元信息 |
| Click the COMMIT or CHANGES header in history detail, `Left` / `Right` in the CHANGES list, or drag the divider under the read-only message box | Same layout actions as the working tree: clicking COMMIT's header or `B` folds/unfolds the read-only message box (the Message Tab stop leaves the cycle); the read-only message box defaults to as many rows as the message needs (no longer capped at six) while keeping room for the divider, CHANGES header and at least one file row, and dragging the divider under it resizes it from 1 to the layout's available maximum without changing the working-tree composer height (the detail keeps its own height). Hovering the read-only message box shows the full message in a tips popup. Clicking CHANGES's header or `Left` / `Right` folds/unfolds the file list: folded, the header docks at the bottom right above COMMITS and keeps its count and diffstat, rows hide, scrolling/scrollbar drag and `Enter` do nothing. Folding/unfolding COMMIT or dragging its divider never moves COMMITS |
| `Esc` in Source Control history detail | First leave the detail and return to the working CHANGES and editable commit composer (still in Source Control); a second `Esc` switches back to Explorer. Clicking the `✕` at the right of the COMMIT header, leaving Source Control for another sidebar view, or switching repositories leaves the detail too and discards any in-flight detail load. Detail is read-only: `Cmd`/`Ctrl`+`A` and `Cmd`/`Ctrl`+`S` are ignored, and typing (including `Enter`), staging/unstaging/discarding keys do nothing (no Enter shortcut commits in any state) |
| `Alt`+`S` / `Alt`+`U` / `Alt`+`R` in a diff tab | Stage / unstage / revert the change hunk under the cursor even while editing the right side (or `S` / `U` / `R` outside right-side editing; revert confirms first) |
| `S` in a diff tab | Stage the change hunk under the cursor (click a row or `Alt`+`Down` / `Alt`+`Up` to pick it), or only the selected lines when a selection spans rows |
| `u` / `Ctrl`+`U` in a diff tab | Undo / redo the last diff hunk overwrite or revert (recorded for `Alt`+`Right` / `Alt`+`Left`, `R`, and the seam `→` / `←` buttons); also the header's `↶` / `↷` buttons. Works with Vim on or off; Vim's command/search line and pending prefixes keep `u` / `Ctrl`+`U` for typing. Empty stacks report `Nothing to undo` / `Nothing to redo`, and a file changed on disk since the edit is refused with `Undo blocked: <file> changed on disk since that hunk edit` (or `Redo blocked: …`). A dirty text buffer for that file (`Undo blocked: <file> has unsaved changes`) or a target that is no longer a regular file, such as a swapped-in symlink (`Undo blocked: <file> is no longer a regular file`), is refused the same way with the stack kept. `U` (Shift) is also undo here; unstaging a hunk stays on Command Palette "Git: Unstage Hunk" (and `U` in the Source Control change list) |
| `R` in a diff tab | Revert the change hunk under the cursor immediately (the left side's content replaces the right side's hunk). In a Source Control working-tree diff the `→` button painted at each hunk's seam does the same for that hunk; hover it to see `Revert hunk (Alt+Right)` |
| Click `←` in the seam of a two-file diff | Copy that hunk from the right side onto the left file immediately (same as `Alt`+`Left`). Painted when the diff's left side is a writable file; hovering shows `Right over left (Alt+Left)` |
| Vim in a diff tab | Read-only modal navigation, Visual yank and search: `h`/`j`/`k`/`l`, `/`/`?`, `v`/`V` + `y`, `Tab` switches column, `Ctrl`+`w` groups; editing commands are refused. See [Vim in a diff tab](#vim-in-a-diff-tab) |
| `Alt`+`Down` / `Alt`+`Up` in a diff tab | Jump to the next / previous change hunk, centring the landed hunk in the diff body (clamped at the file's ends); within one file it never wraps: at the last/first hunk it switches to the next/previous changed file in CHANGES when there is one, otherwise it stays put. Works with Vim on or off and in every Vim mode (command/search line, pending count/prefix/operator, Visual: the chord runs and leaves clean Normal mode). The retired diff-view `F7` / `Shift`+`F7` / `Ctrl`+`Alt`+arrows / plain `Ctrl`+`↑`/`↓` no longer jump here (conflict buffers and the merge editor keep them) |
| `Alt`+`Right` / `Alt`+`Left` in a diff tab | Overwrite the change hunk under the cursor from the other side, with Vim on or off and in every Vim mode (the chord clears any command/search/pending/Visual state first): Right copies left → right (a two-file diff rewrites the right file; a Source Control working-tree diff reverts the hunk), Left copies right → left (two-file diffs only). Every overwrite is recorded in the diff's undo history (`u` / `Ctrl`+`U` / header `↶` `↷`), bound to that diff view. The footer advertises only the directions the view supports |
| Click `↶` / `↷` / `↑` / `↓` in the diff header | `↶` / `↷` undo / redo the last diff hunk overwrite or revert (hover: `Undo hunk edit (u)` / `Redo hunk edit (Ctrl+U)`; dimmed while that stack is empty); `↑` / `↓` jump to the previous / next change hunk and centre it in the diff body (hover: `Previous change (Alt+Up)` / `Next change (Alt+Down)`). The history pair hides first on narrow panes (11–14 cells keep only `↑`/`↓`; narrower panes paint none) |
| Click `↔` between the diff header titles | Swap the left and right sides of the diff: titles, text, rows and the tab label (hover: `Swap left and right`); click again to restore. Refreshes keep the swapped direction while reading new content. In a swapped two-file diff the seam `←` / `→` (and `Alt+Left` / `Alt+Right`) write the current sides and the same undo/redo stack keeps working across the swap (`u`/`Ctrl+U` and `↶`/`↷` undo/redo in either direction); for any other diff, hunk revert/overwrite and group-by-seat ask to swap back first instead of acting on the old direction |
| Hover a commit short hash in a diff header or tab title | Show that commit's metadata and full message: the first line is `Author: <author>  Date: YYYY-MM-DD HH:MM:SS (+08:00)` and the complete commit message follows (not placed after the message). In the tab strip this works whether the pointer enters the short hash directly or moves onto it from the file name inside the same tab (the dwell restarts as the hover target changes). Non-commit labels (`working tree`, `/dev/null`) show no commit tip |
| Click a `━` tick on the diff's right-hand overview ruler | Jump to that change hunk and centre it in the diff body; hovering shows `Jump to hunk`. Side-by-side diffs with changes reserve the rightmost column for one tick per hunk (red for hunks that remove/replace a line, green for insertion-only hunks); the current hunk's tick (the one the footer `: n/m` counts) is highlighted with the accent chip and follows navigation, clicks and caret moves. Hidden for unified or unchanged diffs, panes too narrow for both columns plus the ruler, or when View: Toggle Overview Ruler is off |
| `F7` / `Shift`+`F7` in an editor tab | Jump to the next / previous change bar in the gutter, wrapping. In a file with conflicts, F7 hops conflicts instead (and `Ctrl`+`↑`/`↓` hops them too, even when a terminal drops `Alt` from `Ctrl`+`Alt`+arrows) |
| Command Palette "Git: Stage Hunk" / "Git: Unstage Hunk" / "Git: Revert Hunk" in an editor tab | Act on the change bar under the caret, against HEAD, without opening a diff. Save first: the hunk is taken from the file on disk |
| Command Palette: `Git: Toggle Inline Blame` | Show/hide the current-line blame annotation (author, age, summary; on by default, persisted; also the settings gear menu's **Show GitLens** quick entry) |
| Command Palette: `Git: Open Commit for Line`, or click the inline blame | Open the changes the caret line's commit made to this file in a read-only side-by-side diff. An uncommitted line opens nothing |
| Command Palette: `Git: Copy Commit Hash for Line` | Copy the full hash of the caret line's commit |
| Rest the mouse on the inline blame | Show a card with the commit's author and email, date, short hash and whole message |
| Command Palette: `Editor: Toggle Provenance` | Show/hide who typed each line: a gutter bar coloured per seat (you, navigator, agent, peer, generated) and the seat's name on the inline blame. Off by default, session-only |
| Command Palette: `Diff: Toggle Ignore Whitespace` | Cycle through off, leading and all whitespace. The displayed lines realign. Hunk actions keep the original text. Turn the filter off to select one half of a realigned replacement. |
| Command Palette: `Diff: Toggle Group by Seat` | In a working-tree diff, mark who wrote each added line: a seat-coloured bar in the right gutter and a per-seat tally in the header. Off by default, per-view |
| `Cmd`+`A` / `Ctrl`+`A`, then `Cmd`+`S` / `Ctrl`+`S` | Select every change, then stage the selection |
| Click `+` on a selected unstaged row | Stage that file |
| Click `↶` on a selected unstaged row | Discard that file (confirms first; deletes untracked files) |
| Click `−` on a selected staged row | Unstage that file |
| Click the branch name | Checkout / Create Branch picker: type to filter, `Enter` to switch, or a new name and `Enter` to create it. `Ctrl`+`J`/`Ctrl`+`K` move one row, `Alt`+`N`/`Alt`+`P` move one row down/up and wrap at the ends, and `Ctrl`+`F`/`Ctrl`+`B` page to the new page's first row. A remote branch checks out as a local tracking branch |
| Click the `▾` caret next to Commit | Quick actions menu: Commit & Push, Push, Pull, Sync (Pull, Push), Checkout / Create Branch, Stash, Pop Stash, View Staged Changes, View Changes vs previous, View Changes vs `<default>`. A click outside it closes it and still lands where it falls; `Esc` closes it |
| `Cmd+K` `Shift+C` (Command Palette "Git: Show Commit Actions") | Open the same quick actions menu from anywhere but the terminal, Source Control coming up first: `Up` / `Down` move, `Enter` runs the row, `Esc` closes |
| Click the `⋯` icon in the header | Open the full Source Control actions menu with fly-out submenus (listed below the table); `Esc` closes |
| `Cmd+K` `Shift+A` (Command Palette "Git: Show Source Control Actions") | Open the same `⋯` menu from anywhere, Source Control coming up first: `Up` / `Down` move, `Enter` or `→` opens a fly-out, `←` leaves it, `Enter` runs the row, `Esc` closes. After a click on `⋯`, the first key shows the highlight |
| 右键 COMMITS 中的一行 | 该 commit 的动作：Cherry-Pick、Revert、Checkout (Detached)、Create Branch Here、Create Tag Here、Reset Current Branch to Here (Soft / Mixed / Hard)、Copy Commit Hash (<该 commit 的完整 commit 号>，菜单标签括号内直接显示该 commit 真实的完整 commit 号，执行时复制该完整 hash)、Copy Commit Message，以及 Compare with Working Tree（进入该 commit 与 working tree 的比较详情：COMMIT 只读显示该 commit 的 message，CHANGES 列出 `git diff <短 hash>` 的差异文件，包含暂存与未暂存的跟踪文件修改、不含未跟踪文件，不打开整份 diff 标签；点击文件打开左为 commit 版本、右为 working 文件的 diff，标题 `<旧文件名?> @ <短 hash>` ↔ `<文件名> @ working tree`，右栏按 `Enter` 打开 working 文件编辑保存并随磁盘刷新，`R` / `Alt`+`Right` / 缝隙 `→` 把左侧 hunk 写回 working 文件，右侧文件或父目录缺失时递归创建）、Select for Compare（设为比较基准并高亮，不改选中行、不进入详情；右键已选为基准的 commit 时显示为 Unselect for Compare，清除基准与高亮）、Compare with Selected (<基准短 hash>，已有基准且不是当前 commit 时显示，进入两 commit 的比较详情：COMMIT 只读显示两条带短 hash 标签的 message，CHANGES 列出两 commit 间的差异文件，点击文件打开左右标题分别为 `<旧文件名?> @ <左短 hash>` 与 `<文件名> @ <右短 hash>` 的单文件 diff；不自动打开整对 diff 标签，成功后保留基准与比较对象高亮) |
| Ctrl+点击 / Cmd+点击 COMMITS 中的另一行或固定的 `working tree` 行 | 两个 commit 之间：进入两 commit 的比较详情，固定按提交时间**较早的在左、较新的在右**，与点击顺序无关（提交时间相同时保留当前选中为左、点击行为右；比较基准/对象高亮仍保留点击时选定的角色）；COMMIT 只读显示两条带短 hash 标签的 message，CHANGES 显示差异文件，点击文件打开左右标题分别为 `<旧文件名?> @ <左短 hash>` 与 `<文件名> @ <右短 hash>` 的单文件 diff；不自动打开标签页。当前选中行保持主高亮，点击行只加次级高亮，不改变选中；比较成功后当前选中行成为比较基准。跨越 commit 行与固定 `working tree` 行时：忽略点击顺序，始终 commit 在左、working tree 在右，进入 commit ↔ working tree 比较详情（状态栏 `Showing changes <commit 短 hash>..working tree`，COMMIT 只读该 commit message，CHANGES 列出 `git diff <commit>` 的差异文件，点击文件打开左为 commit 版本、右为 working 文件的单文件 diff，右键标题 `<旧文件名?> @ <短 hash>` ↔ `<文件名> @ working tree`）；不改变选中行，成功后 commit 端作基准色条、working tree 端作对象色条。没有选中行时等同普通点击；Ctrl+点击当前已选中的同一行不发比较，按普通点击处理（选中 working tree 行即回到可编辑的工作区视图） |
| Discard All Changes | Revert every tracked file to HEAD after a `Y`/`N` confirm (untracked files are kept) |
| Click the header refresh icon | Force an immediate git re-scan |
| Stash, Stash (Include Untracked), Stash Staged | Ask for the stash's name, seeded with the commit box's first line: `Enter` names it, a blank name keeps git's `WIP on <branch>`, `Esc` stashes nothing |
| Command Palette "Git: View Stash…" (also **Stash › View Stash**) | Pick a stash and open its changes, untracked files included, as a patch in a read-only tab, without applying or dropping it |

* Click ✓ Commit (commit): if a tab under the repository has unsaved edits, every commit and stash asks first: `S`/`Enter` Save All & Commit, `C` Commit Anyway with the files as they are on disk, `Esc` cancels.

* The commit message stays in the box until the commit lands; a hook's rejection shows below it.

* View Changes vs `<default>`: everything this branch changed since it left the default branch, uncommitted edits included.

* `⋯` menu: Pull · Push · Clone · Checkout to · Fetch · Show Git Output, and the submenus below. Actions needing a value open an input; actions choosing from a list open a picker.

* **Commit ›** Commit, Commit Staged, Commit All, Amend, Undo Last Commit, Commit & Push, Commit & Sync.

* **Changes ›** Stage All, Unstage All, Discard All. **Pull, Push ›** Sync, Pull Rebase, Push to, Push Force, Publish Branch.

* **Branch ›** Create, Create from, Rename, Delete, Merge, Rebase. **Remote ›** Add, Remove.

* **Stash ›** Stash, Include Untracked, Stash Staged, Apply, Pop Latest, Pop, Drop. **Tags ›** Create, Delete, Push Tags, Delete Remote Tag.

* Undo Last Commit (`git reset --soft HEAD~1`; palette: "Git: Undo Last Commit") puts the commit's changes back in Staged and its message back in the box. It is refused mid-merge or mid-rebase and asks twice when the commit is already pushed.

* Tags: Create asks for an optional message, and one makes an annotated tag; Delete Remote Tag asks before deleting. Palette: "Git: Create Tag", "Git: Push Tags", "Git: Delete Remote Tag".

* COMMITS menu: Reset … Hard warns first and runs when chosen again for the same commit. A cherry-pick or revert that conflicts stops for Git: Continue / Skip / Abort.

* COMMITS 顶部固定行与工作区视图：COMMITS 展开时 body 第一行永远显示 `working tree`（位于所有 commit 之前，空仓库、加载中、分支过滤无匹配、滚动 commit 列表与提交后都保持，不随 commit 行滚动；COMMITS 折叠时隐藏）。点击它或选中后按 `Enter` 回到工作区视图：CHANGES 显示当前 working tree 相对 HEAD 的改动（工作区的暂存/未暂存/未跟踪/冲突分区与行操作），COMMIT 恢复可编辑消息框与 Commit 按钮，可设置 message 并用鼠标点击 ✓ Commit 提交（`git::commit`：有暂存只提交暂存，否则提交全部已跟踪改动，未跟踪文件不提交；Enter 只换行，不提交），状态栏为 `Showing working changes`。进入 COMMITS 无选中时默认选中该行，`Home` 选它、`End` 选最旧 commit，键盘 `Up`/`Down`、`PageUp`/`PageDown`、`Home`/`End` 可在它与 commit 行之间移动，移动选中后立即像鼠标点击一样同步 CHANGES 与 COMMIT（选中 commit 立即加载详情，选中它立即关闭详情回工作区，无需按 `Enter`）。Ctrl+点击它（与当前选中 commit 比较）或先选中它再 Ctrl+点击 commit 都进入 commit ↔ working tree 比较，忽略点击顺序、working tree 始终在右侧（commit 基准色条、working tree 对象色条，选中行不变，加载期间移动选择/改基准/清空图会使旧回调过期，失败不写高亮）。
* COMMITS 详情与比较：点击单个 commit（或 COMMITS 焦点按 `Enter`）在 Source Control 面板进入历史详情态——CHANGES 显示该 commit 的改动文件（A/M/D/R、增删统计），COMMIT 只读显示 message，展开时 COMMIT 标题区域显示提交人与详细北京时间 `YYYY-MM-DD HH:MM:SS (+08:00)`（COMMITS 每行在摘要后、短 hash 前显示提交人列，时间列显示北京时间日期：当年 `M/D`、非当年 `YYYY/M/D`）；点击文件或按 `Enter` 打开只读 side-by-side diff，标题左右分别显示 `<旧文件名?> @ <父提交真实短 hash>` 与 `<文件名> @ <短 hash>`（根提交没有父版本时左侧显示 `/dev/null`；标题只显示文件名；重命名同时传旧/新路径）。Compare with Selected 与 Ctrl+点击（Cmd+点击）进入两 commit 的比较详情：COMMIT 只读显示两条带短 hash 标签的 message，CHANGES 列出两 commit 间差异，点击文件打开左右标题分别为 `<旧文件名?> @ <左短 hash>` 与 `<文件名> @ <右短 hash>` 的单文件 diff；不自动打开整对 diff 标签。Compare with Working Tree 进入该 commit 与 working tree 的比较详情：COMMIT 只读显示该 commit 的 message，CHANGES 列出 `git diff <短 hash>` 的差异文件（包含暂存与未暂存的跟踪文件修改，未跟踪文件不包含），不打开整份 diff 标签；点击 CHANGES 文件打开左栏为 commit 版本、右栏为 working 文件的单文件 diff，标题显示 `<文件名> @ <短 hash>` 与 `<文件名> @ working tree`，右栏可按 `Enter` 打开 working 文件编辑保存并随磁盘刷新，`R` / `Alt`+`Right` / 缝隙 `→` 把左侧 hunk 写回 working 文件并在右侧文件或父目录缺失时递归创建（支持 `u` / `Ctrl`+`U` 撤销重做）。详情态与工作区一致的折叠/调高：点击 COMMIT 标题或按 `B` 折叠只读 message 框，只读 message 框默认按消息行数展开（不再封顶 6 行，并在空间允许时为分隔线、CHANGES 标题与至少一行文件留空间）并可按布局可用空间拖动下方分隔条调高（独立保存，不改工作区提交框），鼠标悬停只读 message 框时 tips 显示完整消息（所有行，不因框高或滚动截断），鼠标滚轮在只读 message 框上滚动消息（首尾 clamp）而在 CHANGES 上滚动文件列表，点击 CHANGES 标题或 `Left`/`Right` 折叠文件列表（折叠标题贴底停在 COMMITS 上方）；CHANGES 标题右侧的 `↑`/`↓` 与 `F2`/`F3` 在工作区和详情态都可切换上一个/下一个文件；diff 标题栏/标签栏的 commit 短号悬停显示提交人与北京时间（第一行 `Author: <author>  Date: YYYY-MM-DD HH:MM:SS (+08:00)`）及其后的完整消息，标题中间的 `↔` 可点击交换左右；两个 commit 比较固定按提交时间老左新右（与点击顺序无关，相同时间保留调用方顺序）；`Esc` 先退出详情再按一次才切回 Explorer，`✕`、离开 Source Control 或切换仓库也退出详情并使进行中的加载过期；详情态禁用工作区写操作快捷键，只读消息区不接受输入。失败信息显示在状态栏；比较详情成功加载后才更新比较基准/对象高亮（Ctrl+点击与 Compare with Selected 成功后都保留基准与对象高亮，基准可继续用于下一次比较），失败、被后续请求取代，或加载期间移动选择/重选基准/Unselect for Compare/清空图时不改动状态也不进入详情；高亮按 commit hash 保持，刷新后按 hash 恢复，普通点击或键盘移动只清掉比较对象、保留基准，Unselect for Compare 或切换仓库时基准与对象全部清空。详见 [COMMIT_COMPARE.md](COMMIT_COMPARE.md)。

* The message box scrolls horizontally when a line outgrows it. `Shift`+`Enter` starts the blank line before the body and trailers.

* Commit: hunks and lines staged by hand go in and the rest stays in the working tree. The commit runs in the background while hooks run; Save All & Commit goes ahead only once every tab is saved.

* Change list: `Up` on the first row also returns to the message box. Opening Source Control always starts in the message box.

* A change row's diff shows unsaved edits.

* Staging selected lines: unselected additions stay out of the index and unselected deletions stay in it.

* Inline blame sits at a fixed 120 display-cell column from the editor text edge, or two cells past the line's end when the line is wider than 120 cells; its hover card stays while the mouse moves along the annotation.

* Provenance: the seat's name on the blame needs `Git: Toggle Inline Blame` on. Lines with no record show nothing; conflict blocks keep their Accept buttons.

* Group by Seat: lines with no record count as `unrecorded`; unchanged lines are not marked.

* Branch picker: `↑`/`↓` navigate. A remote branch (`upstream/feat`) tracks the remote you picked, even when another remote has a branch of the same name.

* View Changes vs `<default>` leaves out the default branch's own later commits.

* Push Tags and Delete Remote Tag use the remote Publish Branch would; Delete Remote Tag picks from that remote's tags. Click a submenu row to fly it out.

* COMMITS menu: Revert uses `--no-edit` (git's own message).

* Stash Apply / Pop / Drop pickers show each stash's name, age and files (`stash@{1}: On main: retry tweak · 5 minutes ago · src/net.rs`).

## Editor: text

| Keys | Action |
|------|--------|
| Arrows, Home, End | Navigate (clears any selection). With word wrap on, Home and End go to the wrapped row's start / end first, and the line's on a second press |
| `Shift`+arrows / `Home` / `End` / `PageUp` / `PageDown` | Extend the selection by the same motion |
| `Ctrl`+`←` / `→` (`Opt`+`←` / `→` on Mac) | Move to the start of the previous word / the end of the next one; `Ctrl`+`Shift`+`←` / `→` selects by word |
| `Ctrl`+`Backspace` / `Ctrl`+`Delete` (`Opt`+`Backspace` / `Opt`+`Delete` on Mac) | Delete the word left / right of the caret (a selection is deleted instead). At the line's start or end it joins the neighbouring line |
| `Ctrl`+`Home` / `Ctrl`+`End` (`Cmd` on Mac) | Go to the start / end of the file; with `Shift`, select to there |
| `Shift`+`Alt`+`→` / `Shift`+`Alt`+`←` | Expand / Shrink Selection: grow every cursor to the next meaningful range, and shrink back the same way. Works without a language server |
| `PageUp` / `PageDown` (`fn`+`↑` / `fn`+`↓` on Mac) | Scroll one viewport |
| Two-finger horizontal swipe, or drag the bar | Pan long lines in code files; the cursor pans the view when it passes either edge |
| Markdown soft-wrap | Markdown files wrap long lines onto the next visual row (no horizontal scrollbar); `↑`/`↓` move by visual row |
| Printable char, Enter, Backspace, Delete | Edit (typing or deleting with a selection replaces it) |
| Typing inside a paired tag | Linked editing (servers like vtsls / html-language-server): editing one HTML/JSX tag name renames its pair; one Undo reverts both |
| `Tab` | Indent: a multi-line selection indents every touched line; otherwise inserts to the next tab stop. The status bar's indent pill shows the detected width and tabs-vs-spaces; click it to override |
| `Shift`+`Tab` | Outdent one level, tab-stop aligned, for the current line or every line a selection touches |
| `Alt`+`↑` / `Alt`+`↓` | Move the current line (or selected block) up / down, carrying the cursor and selection |
| `Shift`+`Alt`+`↑` / `↓` | Copy the current line (or selected block) up / down (palette: Copy Line Up / Down). Command ids: `copy_line_up` / `copy_line_down` |
| `Cmd`/`Ctrl`+`Opt`+`↑` / `↓` | Add a cursor above / below the current one (multi-cursor) |
| `Cmd+K` `Shift+K` / `Ctrl+K` `Shift+K` | Toggle Multi-Cursor Persistence. By default, arrows, Home/End, page and word moves, and Enter act on every caret. Set `multi_cursor_persist` to `false` for collapse on movement. |
| `Ctrl`/`Cmd`+`V` or terminal paste with several carets | Paste one line per caret in document order when the counts match. Otherwise insert the full text at each caret. Snippet mirrors always receive the full text. |
| `Tab` / `Shift`+`Tab` with several carets | Align each caret to its next tab stop or outdent the selected lines. Multiline selections indent by line. |
| `Ctrl`/`Opt`+`Backspace` / `Delete` with several carets | Delete a word to the left or right at each caret. Overlapping ranges are deleted once. |
| `Cmd`/`Ctrl`+`Shift`+`Opt`+`↑`/`↓`/`←`/`→` / `PageUp` / `PageDown` | Column (box) selection, like `Shift`+`Opt`+drag: grow the box one row, one column or one screen, with one selection per row |
| View: Toggle Column Selection Mode (palette) | While on, plain `Shift`+arrows and `Shift`+`PageUp` / `PageDown` grow a column selection; the status bar shows "Column Selection" beside Ln/Col |
| `Insert` | Switch between Insert and Overwrite typing for all tabs: in Overwrite a character replaces the one under the caret. The status bar shows ⎁ and the caret becomes a block |
| `Cmd`+`/` / `Ctrl`+`/` | Toggle line comment for the current line or every line the selection touches |
| `Shift`+`Alt`+`A` | Toggle block comment around the selection (languages with a block comment) |
| `Alt`+`A` | Align Cursors: pad every caret's selection with spaces so that selections in one column start at the same column and are all as long as the longest, then leave them so (also Command Palette "Align Cursors"; with fewer than two carets it does nothing) |
| `Alt`+`F` | Align Cursors (Pad Front): the same padding, all at the front, so the selected text right-aligns into one column |
| `Ctrl`+`Alt`+`A` | Align Cursors Using Tabs: the same alignment with tabs, snapped to the buffer's own tab stops (the indent width from `.editorconfig`, detection or the status bar, not a fixed four) |
| `Ctrl`+`Alt`+`U` | Align Cursors Using Indentation Settings: align with spaces or tabs matching the buffer's current indent style |
| `Ctrl`+`Alt`+`L` | Align Line Last Cursors: pad the front of each affected line so the right-most selection end of every line lands in one column |
| `Alt`+`Z` | Toggle soft word wrap for this file, until the file is reopened |
| `Alt`+`O` | C/C++: Switch Header/Source: open the header of the C, C++ or Objective-C source, or the source of the header. Command id: `switch_header_source` |
| `Cmd`/`Ctrl`+`Shift`+`V` | Markdown: Toggle Preview: switch the active Markdown tab between source and rendered view; arrows / PgUp / PgDn / Home / End / wheel scroll it |
| `Cmd`+`Shift`+`\` | Go to Bracket: jump to the matching bracket; from inside a pair, to the enclosing close. Brackets in strings and comments are skipped |
| `Cmd`+`Opt`+`\` | Select to Bracket: select the region between the matching brackets, including the brackets themselves |
| `Ctrl`+`T` on macOS, `Alt`+`T` on Linux | Transpose the characters before and after the cursor and step right. Several cursors swap in one undo step |
| `Ctrl`+`T` on Linux | Go to Symbol in Workspace |
| `Ctrl`+`E` on Linux | Quick Open |
| `Ctrl`+`H` on Linux | Replace in File. Terminals that send Backspace still delete text |
| `Ctrl`+`Y` on Linux | Redo. Use `Super`+`Y` then `Y` to yank a line |
| `Cmd`+`Opt`+`Shift`+`S` | Convert Indentation to Spaces: replace each tab in leading indentation with one tab width of spaces (4, or 2 in YAML) |
| `Cmd`+`Opt`+`Shift`+`T` | Convert Indentation to Tabs: replace each leading run of one tab width of spaces with a tab, leaving any remainder |
| `Cmd`+`Opt`+`Shift`+`N` | Trim Final Newlines: drop trailing blank lines at the end of the file (always keeping at least one line) |
| `Cmd`+`Opt`+`Shift`+`J` | Join Lines: collapse the selected lines (or the current line with the next) into one, single-spaced |
| `Cmd`+`Opt`+`Shift`+`U` / `L` | Transform the selection (or the word under the cursor) to Uppercase / Lowercase |
| Command Palette "Transform to Title Case" | Capitalise each word of the selection (or the word under the cursor). It has no chord, as in VS Code: `Cmd`+`Opt`+`Shift`+`C` is Copy Relative Path |
| Command Palette "Transform to Snake Case" / "Camel Case" / "Pascal Case" / "Kebab Case" | Rewrite each identifier in the selection (or the word under each caret) as `user_name` / `userName` / `UserName` / `user-name` |
| `Cmd`+`Opt`+`Shift`+`A` / `D` | Sort the selected lines (or the whole file) Ascending / Descending |
| `Cmd`+`Opt`+`Shift`+`W` | Trim Trailing Whitespace: strip trailing spaces and tabs from every line |
| `Cmd`+`Opt`+`=` / `Cmd`+`Opt`+`-` | Increment / decrement the number under the cursor (`+` works for `=`) |
| `Cmd`+`Opt`+`Shift`+`E` | Emmet: Expand Abbreviation: in a markup file, expand the abbreviation before the cursor |
| `Cmd`+`Opt`+`Shift`+`F` | Format Document: reformat the buffer through the language server, as one undo step. In a Prettier project, JS/TS, JSON, CSS, HTML, Markdown and YAML use the project's Prettier |
| `Cmd`+`K` `Cmd`+`F` | Format Selection: reformat only the selected span through the language server, as one undo step. Needs a selection |
| Command Palette "Change Color Presentation" | With the caret on a color value (marked by a `■` swatch): pick an alternative spelling (`#rrggbb`, `rgb()`, `hsl()`, …); applied as one undo step |
| Command Palette "Preferences: Toggle Format on Type" | Off by default. On, typing one of the language server's trigger characters (rust-analyzer: `=`, `.`, `>`, `{`) formats at the caret. Also in Settings |
| `Cmd+K` `F` | Toggle Format on Save: `Cmd+S` formats through the language server before writing (off by default) |
| `Cmd`+`Opt`+`Shift`+`K` | Bookmarks: toggle a bookmark on the cursor's line |
| `Cmd`+`Opt`+`.` / `Cmd`+`Opt`+`,` | Bookmarks: jump to the next / previous bookmark, wrapping around the file |
| `Cmd`+`Opt`+`Shift`+`B` | Bookmarks: clear every bookmark in the file |
| `Cmd+K` `Cmd+M` | Bookmarks: list the bookmarks of the open files; `Enter` jumps to one |
| `Cmd+K` `Shift+B` | Bookmarks: list every bookmark, files that are closed included |
| Click a breadcrumb | Breadcrumbs: a folder or file crumb lists that folder, a symbol crumb lists the symbols beside it; Enter opens or jumps. Type to filter, Backspace widens, Esc clears then closes |
| `Cmd+Shift+.` / `Ctrl+Shift+.` | View: Focus and Select Breadcrumbs: the last crumb's list; Left / Right move to the neighbouring crumb's list |
| Click a sticky-scroll header | Jump to that pinned scope header's line (class, function) |
| Click the gutter fold chevron | Toggle the fold on that line (`▾` expanded, `▸` collapsed). Also `Cmd+K` `Cmd+L`, and palette "Toggle Fold" / "Fold All" / "Unfold All" |
| Arrow keys over a fold | Up and Down step over a collapsed block; an edit or jump that lands inside one opens it |
| Mouse drag | Select text; every other occurrence of a single-line selection highlights in blue |
| Double-click / triple-click | Select the word / the whole line, newline included; dragging after a triple-click extends the selection line by line |
| Click a line number | Select that line; drag down or up the line numbers to select whole lines |
| `Ctrl`+`C` / `Cmd`+`C` | Copy the selection to the system clipboard |
| `Cmd`+`Opt`+`C` / `Ctrl`+`Opt`+`C` | Copy Path: copy the active file's absolute path to the system clipboard (also on the editor tab right-click menu) |
| `Cmd`+`Opt`+`Shift`+`C` / `Ctrl`+`Opt`+`Shift`+`C` | Copy Relative Path: copy the active file's path relative to the workspace root |
| `Ctrl`+`X` / `Cmd`+`X` | Cut the selection |
| `Ctrl`+`V` / `Cmd`+`V` | Paste at the cursor (replaces any selection) |
| `Ctrl`+`Z` / `Cmd`+`Z` | Undo. For a multi-file rename or code action, choose all affected files or just this file. Redo offers the same choice |
| `Shift`+`Ctrl`+`Z` / `Shift`+`Cmd`+`Z` | Redo the most recently undone step; a new edit after an undo discards the redo branch (palette: "Redo") |
| `Cmd`+`A` / `Ctrl`+`A` | Select the entire buffer. Also in the palette and editor context menu alongside Cut, Copy and Paste |
| `Ctrl`+`f` / `Cmd`+`f` | Inline Find bar, pre-filled from the selection or word under the cursor: `Enter`/`F3` forward, `Shift+Enter`/`Shift+F3` back, `Esc` closes; `Alt`+`J`/`Alt`+`K` still switch editor tabs while the find bar is open (switching to COMMITS closes it) |
| `Cmd`+`Opt`+`f` / `Ctrl`+`Alt`+`f` | Find in Files: search the selection or the word under the caret in the Search sidebar |
| `Ctrl`+`H` (off macOS) / Command Palette: Replace in File | Opens the find bar with the replace row: `Tab` switches field, `Enter` in the replace row replaces the current match, `Cmd`+`Opt`+`Enter` (`Ctrl`+`Alt`+`Enter` on Linux) replaces all as one undo step; regex mode supports `$1` |
| `Alt`+`C`, `Alt`+`W`, `Alt`+`R` in Find | Toggle Match Case, Whole Word or Regex. Editor Find, terminal Find and Search keep separate settings. Click `Aa`, `ab` or `.*` for the same actions |
| `Alt`+`P` in Replace | Toggle Preserve Case (`AB`) for replacements |
| `Alt`+`L` in the Find bar | Find in Selection: limit matches and replaces to the selection (the caret's line with none); a lit `≡` shows it. Palette: "Find: Toggle Find in Selection" |
| `Ctrl`+`A` / `Ctrl`+`E` on macOS | Move to start / end of line |
| `Ctrl`+`K` / `Ctrl`+`U` | Kill to line end / start (yanks to clipboard). On Linux (outside vim mode) and Termux `Ctrl`+`K` is the `Cmd+K` leader; use "Kill to End of Line" or bind `kill_to_end_of_line` |
| `Cmd`+`Enter` (or `Cmd`+`o`) / `Cmd`+`Shift`+`Enter` | Insert Line Below / Above: open a new line under / over the current one, inheriting indent (in a Markdown fence `Cmd`+`Enter` runs the block instead) |
| `Enter` in a Markdown list or quote, or a doc comment | Continue it: bullets repeat, numbered items count up, task boxes return unticked, `>` quotes and doc comments carry over. `Enter` on an empty item ends the list |
| `Ctrl`+`Shift`+`o` / `Cmd`+`Shift`+`O` | Go to Symbol in Editor: fuzzy-search the file's symbols and jump (type `:` then a number to go to a line). `Ctrl`+`J`/`Ctrl`+`K` move one row, `Alt`+`N`/`Alt`+`P` move one row down/up and wrap at the ends, and `Ctrl`+`F`/`Ctrl`+`B` page to the new page's first row |
| `Cmd`+`g` `g` | Go to the top of the file. For line N: `Cmd`+`g` N `g`, `Cmd`+`g` N `Enter`, or `Cmd`+`N` `Cmd`+`g` `g`. `Esc` cancels the chord |
| `Cmd`+`Shift`+`G` | Go to the bottom of the file (with a leading count, that line) |
| `Cmd`+`Shift`+`K` / `Ctrl`+`Shift`+`K` | Delete Line: remove every line touched by a cursor or its selection; yanks to clipboard |
| `Cmd`+`y` `y` (Linux `Super`+`y` `y`) | Yank the current line (`Cmd`+`N` `Cmd`+`y` `y` for N lines) |
| `Cmd`+`D` / `Ctrl`+`D` | Add Selection to Next Find Match: select the word under the cursor, then add one occurrence per press (whole words; a selection you made also matches inside other words) |
| `Cmd`+`Shift`+`L` / `Ctrl`+`Shift`+`L` | Select All Occurrences of Find Match: a cursor on every occurrence of the selection (or the word under the cursor) |
| `Shift`+`Alt`+`I` | Add Cursors to Line Ends: one cursor at the end of every line the selection touches |
| `Cmd`+`L` / `Ctrl`+`L` | Expand Line Selection: select the caret's whole line, and one more line per further press. Editor only: a focused terminal keeps `Ctrl`+`L` |
| `Option`+click | Add (or toggle off) a secondary caret at the click |
| `Shift`+`Option`+drag | Column (box) selection: one caret per spanned row |
| `Cmd`+`F2` / `Ctrl`+`F2` | Change All Occurrences of the word under the cursor at once |
| `Esc` | Clear the selection, or collapse multi-cursors back to one |
| `Ctrl`+`Space` | Trigger Suggest: open the completion list at the caret; typing filters, `Enter` / `Tab` accepts, `Esc` closes. Command id: `trigger_suggest`. `"disable_quick_suggestions": true` stops it opening by itself |
| `Cmd`+`.` / `Ctrl`+`.` | Quick Fix: pick one of the language server's code actions at the cursor (auto-import, fix-all, organize imports, refactors); also on the editor right-click menu |
| `Shift`+`Alt`+`O` | Organize Imports in the active file |
| `Shift`+`Alt`+`S` | Source Action… opens the language server's file-wide actions, including Fix All and Remove Unused Imports when available |
| `Cmd`+`Enter` / `Ctrl`+`Enter` (in a `.http`/`.rest` file; iTerm2 maps `Cmd+Enter` to fullscreen and never delivers it, so use `Ctrl+Enter` there) | Send the request under the caret; the response opens as a tab. Palette: **HTTP: Send Request Under Caret**, **HTTP: Cancel Request** (`Esc` or click the status-bar `Sending` chip while in flight), **HTTP: Copy Request as curl**, **HTTP: Switch Environment**. Default timeout is 30 s; change it with `http_request_timeout_secs` (`0` = no timeout) or a per-request `# @timeout <secs>` comment |
| `Cmd`+`.` / `Ctrl`+`.` inside a merge conflict | Resolve Merge Conflict picker: Accept Current / Accept Incoming / Accept Both (palette: "Merge Conflict: Accept Current / Incoming / Both"). Each conflict's header row has the same buttons |
| `F7` / `Shift`+`F7`, or `Ctrl`+`Alt`+`Down` / `Ctrl`+`Alt`+`Up` (macOS `Cmd`+`Opt`+`Down` / `Cmd`+`Opt`+`Up`) in a buffer with conflicts | Jump to the next / previous conflict, wrapping; from inside a conflict block, `Shift`+`F7` / `Ctrl`+`Alt`+`Up` skip that block and land on the previous conflict. While a Vim command/search line or pending prefix is open those keys go to Vim instead; `Ctrl`+`Alt`+`Shift`+`↑`/`↓` keeps the editor's column selection. Plain `Ctrl`+`↑`/`↓` (sent by some terminals/SSH clients when `Alt` is dropped from `Ctrl`+`Alt`+arrows) jumps conflicts the same way; while a completion popup or an inline suggestion is open, plain `Ctrl`+`↑`/`↓` moves through the popup / accepts the next suggested line instead (`Ctrl`+`Alt`+`↑`/`↓` still hops). Terminals/SSH clients that send `Shift`+`F7` as `CSI 31~` are decoded by the patched crossterm parser directly as `Shift`+`F7` (`CSI 29~` stays F14). Clicking a MERGE CONFLICTS entry in Source Control opens the three-way merge editor |
| Command Palette "Merge Conflict: Accept All Current / Incoming" | Resolve every block in the file one way |
| Command Palette "Merge: Complete Merge (stage file)" | Once no conflicts remain: save the buffer and stage the file; refuses while blocks are unresolved |
| Commit while MERGE CONFLICTS lists a file | Refused with "Resolve N merge conflict(s) (…) and stage them before committing". Stage each resolved file (or use Complete Merge) first |
| Command Palette "Merge: Open Merge Editor" | Three-way merge editor: Current and Incoming panes above an editable Result. `F7`/`Shift`+`F7` and `Ctrl`+`Alt`+`↓`/`↑` (macOS `Cmd`+`Opt`+`↓`/`↑`) hop conflicts with wrap (from inside a conflict, `Shift`+`F7`/`Ctrl`+`Alt`+`Up` skip that conflict to the previous one), bare `Alt`+`↑`/`↓` scrolls the source panes, and while a Vim command/search line or pending prefix is open those keys go to Vim instead; `Ctrl`+`Alt`+`Shift`+`↑`/`↓` keeps the editor's column selection; plain `Ctrl`+`↑`/`↓` (sent by some terminals/SSH clients when `Alt` is dropped from `Ctrl`+`Alt`+arrows) hops conflicts the same way (but yields to an open completion popup or inline suggestion; `Ctrl`+`Alt`+`↑`/`↓` still hops); A `Shift`+`F7` sent as `CSI 31~` is decoded as `Shift`+`F7` (`CSI 29~` stays F14). Accept buttons or `[ ]` checkboxes choose sides |
| Command Palette "Merge: Show Base" | Toggle the common-ancestor pane between Current and Incoming in the merge editor |
| Command Palette "Debug: Add Watch Expression" | Add a WATCH row in Run and Debug (also its "+ Add Expression" row), re-evaluated at every stop. The prompt completes Locals and Globals / Statics variables and their struct members from the paused frame (`Tab` / `Ctrl+Space` opens the list, `↑` / `↓` or `Ctrl+J` / `Ctrl+K` choose, `Tab` / `Enter` accept, `Esc` dismisses the list before closing the prompt); typing `port->`, `payload.` or `channels[1].` loads the needed children on demand and completes `port->xx`-style expressions. `✕` removes a row; "Debug: Remove All Watch Expressions" clears all |
| `F2` | Rename Symbol across every file it touches (open tabs are edited in memory and stay unsaved). Command id: `rename_symbol` |
| `F12` / `Ctrl`+click | Go to Definition (`Shift`+`Ctrl`+click navigates back); on a link (a URL, an import specifier) the click follows it. Command id: `go_to_definition` |
| `q`{a-z} … `q` (vim Normal) | Record a keyboard macro into a register: `qa` starts, a bare `q` stops. A red `● REC @a` badge shows in the status bar while recording |
| `@`{a-z} / `@@` (vim Normal) | Replay a register, or repeat the last macro; `3@a` runs it three times. Replay aborts on the first key that errors; a replay longer than 100,000 keys is refused |
| Command Palette "Macro: Start/Stop Recording" | The same recorder without vim mode; its macro is the one Replay Last and `@@` run. Registers and the palette share one store |
| Command Palette "Macro: Replay Last" / "Macro: Replay N Times…" | Replay once, or prompt for a count. Replay aborts on the first key that errors; a replay longer than 100,000 keys is refused |
| `Ctrl`+`-` | Go Back: return to the location before the last navigation jump or file switch (also on the editor right-click menu) |
| `Ctrl`+`Shift`+`-` | Go Forward along the trail Go Back walked. Terminals without the extended keyboard protocol send `Ctrl`+`-`; use the palette there |
| `Cmd+K` `Cmd+Q` | Go to Last Edit Location: jump to the most recent edit across the open editors |
| `Alt`+`F12` | Peek Definition: an excerpt popup at the caret; `Enter` jumps to the definition, `Esc` closes (palette: "Peek Definition") |
| `Alt`+`Shift`+`F12` | Peek References: the same popup for each reference to the symbol at the caret; `Up` / `Down` step, `Enter` jumps, `Esc` closes |
| `Ctrl`+`F10` | Debug: Run to Cursor. With the debugger paused, resume and stop once at the caret line, without leaving a breakpoint behind (also on the editor right-click menu while paused) |
| `Ctrl`+`Shift`+`F10` | Debug: Jump to Cursor. Move the paused execution point to the caret line without running the code in between (Set Next Statement), when the adapter supports `gotoTargets` (also on the editor right-click menu while paused) |
| `Shift`+`F12` | Go to References (project-wide; one use jumps, several open a picker; `Ctrl`+`J`/`Ctrl`+`K` move one row, `Alt`+`N`/`Alt`+`P` move one row down/up and wrap at the ends, and `Ctrl`+`F`/`Ctrl`+`B` page to the new page's first row). Command id: `go_to_references` |
| `Ctrl`+`Shift`+`F12` | Go to Declaration (where the server implements it; hidden for TypeScript). Command id: `go_to_declaration` |
| `Ctrl`+`F12` | Go to Type Definition. Command id: `go_to_type_definition` |
| `Cmd`+`F12` | Go to Implementations of a trait / interface. Command id: `go_to_implementations`. On Linux use `Super`+`F12` or the palette |
| `Up` / `Down` or `Alt+Up` / `Alt+Down` during parameter hints | Cycle overloads when a call has multiple signatures. With completion also open, bare arrows move the completion selection and Alt+arrows switch the overload. `Esc` dismisses the popup. |
| Hover or click/tap (300 ms rest) | Hover popup: any diagnostic at the point first, then type / signature info. On touch screens (Termux), tap an identifier and rest |
| `Alt`+`D` | Show Definition (Show or Focus Hover) for the symbol or problem at the caret; the next key closes it. Same action as the editor right-click menu's Show Definition row. Command id: `show_hover`. `Cmd+K` `Cmd+I` also works outside Vim mode; in Vim mode use `Alt`+`D` or the palette |
| Hover a tab (300 ms dwell) | Tooltip with the tab's full path (tells two same-named files apart) |
| Hover a chrome control (300 ms dwell) | Hint naming the control under the pointer: activity-bar icons, the EXPLORER header toolbar, the Remote / Source Control header actions, and the SEARCH panel's actions and toggles |
| Right-click | Editor symbol menu: the Go to / Rename / Change All actions above, plus Show Definition: the Show Hover popup for the word under the pointer |
| `Cmd`+`E` | Toggle vim mode (see below). On Linux use `Super`+`E` or the Command Palette's "Toggle Vim Mode" |
| `Alt`+`J` / `Alt`+`K` | Switch to the next / previous open editor tab in the focused group, wrapping at the ends (`Tab 1`… in the status line); works in Vim mode too. With a right-click menu open over the editor, these chords move the menu highlight instead |
| `Ctrl`+`W` / `Cmd`+`W` / `Alt`+`W` | Close the active editor tab (no-op on the last tab). Unsaved changes ask first: `S` / `Enter` saves and closes, `D` closes without saving, `Esc` / `N` cancels. `Alt`+`W` works in the editor, including Vim mode; the Search side bar keeps it for Match Whole Word and the terminal passes it to its app |

* Arrows: `Down` on the last line goes to its end and `Up` on the first line to its start.

* `Tab`: the stop width and tabs-vs-spaces are detected from the file on open (VS Code's `editor.detectIndentation`), falling back to the language default (4, or 2 in YAML).

* Format Document: a Prettier project has a Prettier config above the file and `node_modules/.bin/prettier` installed. Format on Save uses Prettier the same way.

* `Enter` in a doc comment: in Rust, JS/TS, C/C++, Java and C#, `Enter` after `/**` opens the block with ` * ` and closes it with ` */`; Rust `///` / `//!` lines continue. Plain `//` comments and fenced code blocks are left alone.

* `.http` / `.rest` files: requests are separated by `###`. `{{variables}}` come from the file's `@name = value` lines, a `.http.env.json` (or `http-client.env.json` and `http-client.private.env.json`) beside the file, or `{{$env.NAME}}`; a variable with no value refuses to send. Requests time out after 30 s by default (`http_request_timeout_secs` in settings, `0` for no timeout, or `# @timeout <secs>` above a request). See [HTTP requests](SETTINGS.md#http-requests) for limits and cancellation.

* HTTP env files may be flat or split into named environments, `{"$shared": {…}, "dev": {…}}`; `$shared` always applies. The request lands in command history with its variables unresolved.

* HTTP requests, downloads, model endpoints and webhooks use the system certificate authorities and bundled Mozilla roots. To supply a private CA bundle, set `SSL_CERT_FILE` or `SSL_CERT_DIR` before starting croft. The configured files or directory replace the system roots for this process. The bundled roots remain available.

* Set `HTTPS_PROXY` or `HTTP_PROXY` for each scheme, `ALL_PROXY` as a fallback and `NO_PROXY` for exceptions. Lowercase names work too. Loopback requests stay direct. An untrusted issuer error identifies the certificate problem without printing a substituted URL.

* Merge editor: non-overlapping edits are resolved for you. Both boxes checked is the combination; "Merge: Accept Combination (Incoming First)" flips the order, "Merge: Ignore (Keep Base)" keeps the ancestor text, and "Reopen as Text" shows the markers.

* Macros: a terminal paste into the editor is recorded and replays as the same paste. Each replay iteration is its own undo step.

* `Ctrl`+`Space`: the list also opens when you begin a word in code (not in a string, a comment or Markdown) and on the language server's trigger characters, such as `.`.

* Close Others, Close to the Right and Close All keep unsaved tabs open and say how many they kept. The tab's `✕`, its context menu's Close and View: Close Editor ask as `Ctrl`+`W` does.

* `Shift`+`Down` / `Shift`+`Up` select through the ends of the file. On macOS, `Ctrl+A` and `Ctrl+E` move to the logical ends of a wrapped line.

* `Ctrl`+`Backspace` / `Ctrl`+`Delete` delete as far as `Ctrl`+`←` / `→` would move.

* Expand Selection: a plain-text file grows line → buffer. Any edit, click or caret change restarts it.

* Linked editing drops when the caret leaves the tag or the edit stops looking like a tag name (space, `>`, newline).

* Column selection follows display cells across tabs, wide characters and emoji. A box edge inside a tab or glyph snaps to the nearer boundary, with ties going right. Short lines get a caret at the end without padding. The box starts at the caret and keeps growing while the carets are the ones it made.

* Overwrite: at the end of a line a character appends; a selection is replaced as usual. The ⎁ sits after the workspace name at the status bar's left end.

* Line comments are language-aware and sit at the block's common indent. `Alt`+`Z` overrides the per-language wrap default.

* Switch Header/Source looks beside the file, across an `include/` ↔ `src/` split, then for the same-named file elsewhere that shares the most folders.

* Markdown preview renders headings, emphasis, lists, quotes, tables, links and fenced code with syntax colours. It opens at the part of the document the source showed and returns there.
* In the preview, `Tab` and `Shift+Tab` highlight the next or previous link and show the target in the status bar. `Enter` follows the link. `Esc` clears the highlight.

* With source and preview side by side, the other pane follows as you scroll and type (`Cmd+K` `V` sets that up). A preview stays a preview when the file changes on disk.

* Go to Bracket: from an opening bracket to its close, and vice versa.

* Transpose: at the end of a line the last character moves across the line break.

* Case transforms split identifiers at `_`, `-` and case changes (`parseHTTPResponse` is `parse_http_response`).

* Format Document uses the server's formatter (rustfmt, ruff, …) and leaves the tab unsaved. Format Selection without a selection refuses with guidance.

* Colour swatches appear only for languages whose server reports colours.

* Format on Type is VS Code's `editor.formatOnType`; it does nothing for a language whose servers list no trigger characters.

* Breadcrumbs show the file path and the enclosing symbol trail at the caret. Filtering is case-insensitive and shows on the list's top border.

* A collapsed fold opens for an edit landing inside it from search, Go to Definition or Go to Line.

* Find highlights the active match in orange and the rest in yellow. Replace advances to the next match; Find in Selection also limits the count.

* Insert Line Below / Above does not split the current line.

* List continuation: `-`, `*` or `+` bullets, `1.` then `2.`, `- [ ] ` task boxes. `/**` closes with ` */` only when nothing below does; `Enter` on a ` * ` line adds the next one.

* Go to line: `Cmd`+`g` N `Enter` is VS Code's Go to Line (`Ctrl`+`G` `25` `Enter`). After N any other key cancels the chord, swallowed with the digits rather than typed.

* Expand Line Selection grows every cursor's selection; VS Code's `expandLineSelection` imports onto it.

* Suggest triggers include TypeScript's `"` and `/` in an import path. `Esc` closes the list for the rest of the word.

* HTTP responses show status, timing and headers as comments, pretty-printed JSON, and rendered images. **HTTP: Switch Environment** picks the environment applied on top of `$shared`; secrets stay in the env file.

* Merge conflicts are tinted green (current) and blue (incoming); a narrow row shows short button labels. The status counts "Conflict k of n".

* Complete Merge moves the file from MERGE CONFLICTS into the staged changes.

* With GPG signing enabled, a private Croft terminal can show a passphrase
  prompt for commits and tags. Set `export GPG_TTY=$(tty)` in the shell
  before starting Croft. Ctrl+C cancels the prompt and the commit, and
  keeps your message. Background Git commands and shared sessions do not
  receive the terminal address. Use a GUI pinentry or cache the passphrase
  with `gpg-agent` in those sessions.

* Commit is refused during a merge because Commit, Commit All, Commit & Push and Commit & Sync can stage on your behalf, which would record the `<<<<<<<` markers.

* Kill to End of Line on Linux: bind `ctrl+k` to `kill_to_end_of_line` in `keybindings.json`.

* Merge editor: the Result is the real buffer, so language features, undo and save apply. Editing it by hand marks that conflict resolved; the header counts "k/n resolved" and Complete Merge refuses until n/n.

* Watch: a changed value highlights and a rejected expression reads `<not available>`. The list lasts for the croft run; values reset when a debug session ends.

* Rename Symbol selects the server's exact symbol range for replacement, and an invalid position fails with the server's own message. A reply that arrives after you typed into a file it edits is refused, with a status saying so.

* Go to Definition into another file keeps the starting tab open, promoting it from preview; Go Back and Go Forward do the same.

* Links: web targets open in the system browser (your own browser in a remote session) and `file://` targets in the editor; any other scheme is refused.

* Macros: the gesture that starts or stops a recording is not recorded. A paste into another pane is skipped and noted in OUTPUT's Macros channel. An aborted replay leaves earlier iterations applied.

* Go Back also returns to the file and line you left when Quick Open, a Search result, the Explorer or a tab switched files.

* Go to Last Edit Location (`Cmd+K` `Cmd+Q`) is distinct from the navigator's `Cmd+K` `Q`.

* Peek popups: a `path:line` header, numbered lines, the definition marked `▶`; references are titled "Reference 2 of 7" and wrap. Any other key closes the popup and keeps its meaning.

* Hover appears after a 300 ms rest; releasing a press keeps it open. Show Definition (`Alt`+`D`) also works on the word the caret ends; plain `Cmd+K` `I` stays broadcast input.

* Control hints cover the EXPLORER toolbar (New File, New Folder, Refresh Explorer, Collapse Folders, Views and More Actions) and the SEARCH actions and toggles (Refresh, Clear Search Results, Match Case, Use Regular Expression, …).

## Editor: vim mode (modal editing)

`Cmd`+`E` toggles a built-in modal layer over the editor, covering the common vim subset, the same local and remote. For full vim with your own plugins, run `nvim` in the shell pane.

The toggle works from any pane and stays on as you switch files. It is saved as `vim_mode` in `config.json`; Settings has the same switch as **Editor: Vim Mode**, and `croft import-vscode` turns it on when VSCodeVim is installed.

A mode pill (`NORMAL` blue, `INSERT` green, `VISUAL` purple) and the active `:`/`/` line show in the status bar. The pill is also a click toggle: clicking it turns vim mode off, and while vim mode is off a dim `VIM` pill in the same slot turns it on. `Cmd`/`Ctrl` shortcuts keep working in Normal mode.

| Keys | Action |
|------|--------|
| `i` `a` `I` `A` `o` `O` | Enter Insert mode (at cursor, after, first non-blank, end of line, open below, open above); `{n}` repeats the insertion |
| `Esc` | Leave Insert/Visual; clear a pending operator or count |
| Insert: `Ctrl`+`h` / `Ctrl`+`w` / `Ctrl`+`u` | Delete the character before the caret, the word before it, or back to the line start |
| Insert: `Ctrl`+`r` `{reg}` | Insert a register's text (`Ctrl`+`r` then `a`, `"`, `+`, `"0`, …) |
| Insert: `Ctrl`+`o` `{command}` | Run one Normal command and return to Insert (`Esc` also returns to Insert) |
| Insert: `Ctrl`+`v` `{char}` | Insert the next character literally |
| `h` `j` `k` `l`, arrows | Move by one cell |
| `Ctrl`+`w` `h` `j` `k` `l` | Focus the adjacent editor split first, then the side bar or bottom panel in that direction (works from the side bar and the live terminal too; in vim mode plain `Ctrl`+`w` no longer reaches the shell) |
| `w` `b` `e`, `W` `B` `E`, `ge` `gE` | Word forward / back / end (small and WORD variants) |
| `0` `^` `$` `g_` | Line start / first non-blank / line end / last non-blank |
| `gg` `G` `{n}G` `{n}%` `{n}\|` | File start / file end / absolute line / percentage / column |
| `f`/`t`/`F`/`T` `{char}`, `;` `,` | Find char on the line, repeat / repeat-reversed |
| `{` `}` `(` `)` | Paragraph / sentence motions |
| `H` `M` `L` | Top / middle / bottom of the visible screen |
| `gj` `gk` `+` `-` `Enter` | Display-line down/up and first non-blank line moves |
| `{n}` prefix | Count for the next motion or operator (`3j`, `2dw`, `5G`) |
| `x` `X` `r` `R` `~` | Delete chars / replace one char / Replace mode / toggle case |
| `d` `y` `c` + motion, text object, or `dd` `yy` `cc` | Delete / yank / change over a motion or object (`dw`, `d$`, `dfx`, `diw`, `ciw`, `daw`, `di"`, `da(`, `dip`, `dit`). `cw` on a word keeps the space after it |
| `>` `<` / `gu` `gU` `g~` / `gc` | Indent / case / comment operators (`>>`, `<<`, `gcc`, `gUiw`, …) |
| `p` `P` | Paste after / before (linewise, charwise and blockwise registers) |
| `"{reg}` prefix | Choose a register: `""`, `"0`, `"-`, `"1`–`"9`, `"a`–`"z`, `"A`–`"Z` (append), `"+`/`"*` (system clipboard), `"_` (black hole) |
| `u` `Ctrl`+`r` | Undo / redo (`{n}u`, `{n}Ctrl`+`r`). A change and everything typed before its `Esc` undo as one step |
| `.` | Repeat the last change; `{n}.` overrides its count |
| `v` `V` `Ctrl`+`v` | Charwise / linewise / blockwise Visual; a motion extends, `d` `y` `c` `I` `A` `r` `p` `>` `<` `gu` `gU` `g~` `gc` operate |
| `m` `{a-zA-Z}`, `'` `{mark}` / `` ` `` `{mark}` | Set a mark; jump to its line (first non-blank) or exact row/column. Special marks: `''` last jump, `'.` last change, `'^` last insertion, `'<`/`'>` last visual start/end |
| `gv` `gi` | Reselect the last visual area / resume Insert at the last insertion point |
| `/` `?` then `Enter`, `n` `N`, `*` `#`, `g*` `g#` | Incremental search forward / back, jump to next / previous match, or search the word under the caret (with or without word boundaries) |
| `:s` `:%s` `:'<,'>s` `/pat/repl/[g][i][c]` | Substitute over the current line, whole buffer, visual range or `{n},{m}` range; `g` all matches on a line, `i` ignore case, `c` confirm each match (`y` `n` `a` `l` `q`) |
| `:w` `:q` `:wq` `:x` `:q!` `:qa`, `:{n}` | Write, close tab, write-and-close, quit-all, or jump to line n. `:q` and `:qa` ask about unsaved changes; `:q!` and `:qa!` discard them without asking |
| `:` / `/` / `?` line editing | `Left`/`Right`/`Home`/`End`/`Delete`, `Ctrl`+`w`/`u`/`a`/`e`, `Up`/`Down` history; `Tab` completes Ex command names and file paths on the `:` line |
| `q` `{reg}` … `q`, `@` `{reg}` / `@@` | Record a macro and replay it (`{n}@a` repeats it) |
| `Ctrl`+`d/u/f/b/e/y` | Half-page, full-page and single-line scrolling |
| `zz` `zt` `zb`, `Ctrl`+`l`, `Ctrl`+`g` | Centre/top/bottom the caret, clear search highlight, show file/line/percent |
| `gd` `gr` `gx` `gf`, `K`, `Ctrl`+`]`, `Ctrl`+`t`, `Ctrl`+`o`/`Ctrl`+`i`, `ZZ` `ZQ` | Definition / references / link / file under caret, hover docs, jumps, save-and-close, discard-and-close |

* The toggle works with no file open, and the next launch starts in the mode you left.

* `u`: `cw`…, `ciw`…, `cc`…, `o`…, `i`… each undo as one step.

* `/` and `?` preview the first match while you type; `Esc` restores the caret and clears the preview.

* `:wq` whose write did not land asks about unsaved changes, as `Cmd+W` and `Ctrl+q` do.

* `vim.leader`, `vim.timeoutlen`, `vim.handle_keys`, `vim.ignorecase`, `vim.smartcase` and VSCodeVim-style `*_mode_key_bindings*` lists are configured in the `vim` object of `config.json` (see `docs/SETTINGS.md`). `keybindings.json` rules with `vim`/`when` (`vim_normal`, `vim_insert`, …) map multi-key sequences; `croft import-vscode` imports VSCodeVim's `vim.*` settings.

Ex commands and editing features not listed here are not supported; an unknown Normal-mode character is swallowed without editing the buffer.

When vim mode is on it supersedes the always-on `Cmd`+`d` `d` / `Cmd`+`g` `g` chords; turn it off to get those back.

### Vim in a diff tab

Read-only diff tabs (commit file diff, Source Control working-tree diff, snapshot diff, Compare with Saved and the unified deleted-file view) use the same Vim key parser, remap engine and `vim`/`vim_normal`/`vim_any_visual` keybinding context as editable buffers, but only read-only intents reach the view. The hidden text buffer, other tabs and the files on disk are never modified.

| Keys | Action |
|------|--------|
| `h` `j` `k` `l`, arrows, `w` `b` `e`, `W` `B` `E`, `ge` `gE`, `0` `^` `$` `g_` `_`, `gg` `G` `{n}G` `{n}%` `{n}\|`, `f`/`t`/`F`/`T` `{char}`, `;` `,`, `{` `}`, `(` `)`, `%`, `H` `M` `L`, `+` `-`, `Ctrl`+`d/f/b/e/y`, `zz` `zt` `zb` | Move the Normal cursor in the active column (the right column by default). Moving past the viewport edge scrolls the diff; the caret stays visible. A unified deleted-file view has a single left column. `Ctrl`+`U` is the diff redo-hunk-edit chord here, not Vim half-page up |
| `Tab` / `Shift`+`Tab` | Switch the side-by-side column (Left ↔ Right). A no-op in a unified deletion view. `Enter` still opens the file and line under the cursor |
| `v` `V` then motion, `y`; `yy` `Y`; `y{motion}` | Visual select and yank text from the active column into Vim registers. Charwise Visual (`v…y`), linewise Visual (`V…y`), `yy`/`Y`, `y$`, `yw` and `{reg}` prefixes work; text objects (`yiw`, …) are refused |
| `/` `?` … `Enter`, `n` `N`, `*` `#` | Incremental search within the active column; `Esc` cancels and restores the starting cursor/selection; `:noh` or `Ctrl`+`l` clears the highlight |
| `:{n}`, `:$`, `:noh`, `:q` / `:q!`, `:qa` / `:qa!` | Jump to a diff row (1-based), close the diff tab, or quit croft (`:qa`/`:qa!` also cover unsaved text tabs) |
| `S` `R` (and bare `s` `r`) | Keep the diff hunk stage / revert actions (under the cursor, or the selected rows in Visual mode) whenever Vim has no pending count, prefix or command line. A pending Vim sequence owns the key (`2s`, `fs`, `:s/...`). `u` / `U` and `Ctrl`+`U` are the diff undo/redo chords (not Vim's `s`/`u` editing, and no longer unstage — unstage is Command Palette "Git: Unstage Hunk") |
| `Ctrl`+`w` `h` `j` `k` `l`, `w` `W`, `s` `v`, `q`, `o` | Window/tab actions run normally (focus splits or panes, split, close the tab, close other groups); after them the diff returns to clean Normal mode |
| Editing keys (`i` `a` `o`, `x`, `dd`, `p`, `J`, `~`, `Ctrl`+`r`, `ZZ`, `:s///`, text objects, …) | Refused with `Diff is read-only`; no Insert/Replace mode, selection or register is left behind. Pending input keeps its Vim meaning (`fu` feeds `f`, `2s` is refused as editing); bare `u` / `U` / `Ctrl`+`U` undo / redo diff hunk edits and never touch the text buffer |

A bare `r` / `R` in a diff remains the hunk revert shortcut (not Vim's replace). `Cmd`/`Ctrl`+`C` still copies the mouse/Visual selection, and `Alt`+`Down` / `Alt`+`Up` jump between hunks, centring the landed hunk in the diff body (clamped at the file's ends) in every Vim mode (the chord clears any command/search/pending/Visual state first). The retired diff-view `F7`/`Shift`+`F7`, `CSI 31~` and `Ctrl`+`Alt`+`↑`/`↓` / plain `Ctrl`+`↑`/`↓` no longer jump here; conflict buffers and the merge editor keep them. Opening a diff on its first hunk centres it the same way once the body is laid out. The `↶`/`↷` history buttons and `↑`/`↓` jump arrows in the header, the seam's `→` revert-block button (Source Control diffs), the seam's `←` overwrite-left button (two-file diffs whose left side is a writable file), the right-hand overview ruler's `━` hunk ticks and dragging the centre seam left/right to resize the two columns also work with the mouse.

In a diff, `Alt`+`Right` copies the hunk under the cursor from the left side onto the right, and `Alt`+`Left` copies it from the right side onto the left; both work with Vim on or off and in every Vim mode (clearing a command/search line, pending count/prefix/operator or Visual selection first). A two-file diff (Compare Selected / Compare With Selected) rewrites either file on disk; a Source Control working-tree diff reverts on Right and refuses Left because its left side is the HEAD snapshot, not a file. Every overwrite/revert is recorded in the diff's undo history: `u` / `U` / `Ctrl`+`U` or the header's `↶` / `↷` buttons restore it (the stack is bound to that diff view, kept across tab switches, capped at 32 edits, and undo/redo refuse to clobber a file changed on disk since the edit; asking a different diff view to undo/redo reports `Nothing to undo` / `Nothing to redo` without discarding the open view's stack, and a view takes over the stack only when it records an edit of its own; a dirty text buffer for the target or a non-regular target such as a symlink is refused with `Undo blocked:` / `Redo blocked:` and the stack kept).

The diff footer shows the shortcuts it offers and, at the far right, the hunk position as `: current/total` (for example `: 2/5`; `: 0/0` with no changes), following the caret or the next change when the caret sits on an unchanged row. The jump chords `Alt`+`↓` next / `Alt`+`↑` prev are always listed; on narrow panes they switch to compact forms and, when even that pair cannot fit, merge into one hint (`Alt+↓ Alt+↑ next/prev`) before any hint is dropped; if the jump pair does not fit, secondary hints are not shown without it. The overwrite chords (`Alt`+`→` left over right / `Alt`+`←` right over left) follow for the directions the diff supports, independent of Vim mode, falling back to compact arrow-direction words such as `left→right` at medium widths.

## Editor: previews

Image tabs (`.png`, `.jpg`, `.jpeg`, `.gif`, `.bmp`, `.webp`, `.ico`, `.tif`, `.tiff`) are read-only; every keystroke is swallowed.

**Rendered log (`.log` / `.ansi` / `.out` / `.txt` / extension-less files whose first 8 KiB carry ANSI colour)**

| Keys | Action |
|------|--------|
| `Up` / `Down`, `PageUp` / `PageDown`, `Home` / `End` (also with `Ctrl`) | Scroll the log a line, a screen, or to the top / the tail. Read-only; it reloads when the file changes, and a view at the tail follows it |
| Highlighting (palette toggle) | Colour plain lines with [tailspin](https://github.com/bensadeh/tailspin): dates, numbers, IPs, URLs, paths, severity keywords and more. "Log: Toggle Highlighting (tailspin)" switches it (setting `disable_log_highlight`, also in Settings) |

* The rendered view opens by itself only for a file carrying ANSI colour in its first 8 KiB. An uncoloured `.log` stays an editable file, coloured the same way in the editor (up to 4 MB).

* "File: Reopen as Preview" opens any plain text file with no grammar in the rendered view; "File: Reopen as Text" goes back.

* Highlighted: dates, durations, numbers, UUIDs, IPs, URLs, paths, quotes, severity keywords (ERROR/WARN/INFO/DEBUG), booleans and null, HTTP methods. Lines that carry their own colours are left as printed.

* An uncoloured `.log` shows as "Log" in the status bar. Reopen as Preview sticks for the tab across reloads. The highlighting toggle applies to every open log and logs opened later.

* A truncated log clamps to what is left.

**PDF (`.pdf`)**

| Keys | Action |
|------|--------|
| `→` / `↓` / `Page Down` / `Space` | Next page |
| `←` / `↑` / `Page Up` | Previous page |
| `Home` / `End` | First / last page |
| Wheel down / up over the page | Next / previous page |
| Click a link on the page | Open it: an external URL opens in the browser, an internal target flips to its page (needs `pdftohtml` from poppler; only links anchored to text are detected) |

**Spreadsheet (`.csv`, `.tsv`, `.xlsx`, `.xls`, `.xlsb`, `.ods`)**

CSV, TSV and xlsx grids are editable; in xlsx, a formula cell needs a second Cmd+S to confirm its overwrite. xls/ods/xlsb are read-only, and row/column structure commands are CSV/TSV only.

| Keys | Action |
|------|--------|
| `↑` / `↓` / `←` / `→` | Move the cell cursor (viewport follows) |
| `PageUp` / `PageDown` | Move a full viewport vertically |
| `Home` / `End` | First / last column; with `Cmd`/`Ctrl` also first / last row (in a SQLite table, of the whole table) |
| Type a character | Start editing the cell, replacing its value |
| `Enter` / `F2` | Edit the cell in place (caret at the end) |
| `Enter` (while editing) | Commit and move down; `Tab` commits and moves right; `Esc` cancels |
| `Delete` | Clear the cell |
| `Ctrl+Z` / `Cmd+Z` | Cancel a pending cell entry or undo one grid edit, row or column change, or sort |
| `Ctrl+Y` / `Ctrl+Shift+Z` / `Cmd+Shift+Z` | Redo an undone grid edit |
| `Cmd+S` | Save. CSV/TSV: unchanged rows are written back byte for byte, and changed rows are quoted the way the file is. xlsx: only the touched cells are written |
| Click a cell | Select it; a second click on the selected cell opens the editor |
| Palette: Sheet: Insert Row Below / Delete Row / Insert Column Right / Delete Column | Structure edits anchored on the selected cell |
| Wheel down / up over the grid | Pan three rows |
| `Tab` / `Shift+Tab` | Switch worksheet (multi-sheet workbooks) or table (SQLite databases, which browse read-only through this grid) |

* `Cmd+S` in a sheet: after an external change it refuses once and the next `Cmd+S` overwrites. To replace your own read-only xlsx, press Save again when prompted. This preserves the permissions. Save All cannot confirm. An xlsx formula cell is held back separately; the `Cmd+S` after its refusal replaces the formula. TSV is never quoted.

* xlsx edits preserve styles, widths and untouched formulas. A changed or added CSV row is quoted as the file is: every field, every field but numbers, or only cells that need it.

* SQLite: `Cmd`/`Ctrl`+`Home` / `End` load the table's first or last 500-row page.

**Hex viewer (any binary file; `File: Reopen as Hex` for the rest)**

Binary files open here automatically, at any size. `File: Reopen as Text` switches back when the content is text.

| Keys | Action |
|------|--------|
| `←` / `→` | Previous / next byte (`Shift` extends the selection) |
| `↑` / `↓` | One row up / down (`Shift` extends) |
| `PageUp` / `PageDown` | One viewport up / down (`Shift` extends) |
| `Home` / `End` | Start / end of the row; with `Cmd`/`Ctrl`: start / end of the file |
| `Cmd+F` (`Ctrl+F`) | Find bytes: hex pairs (`de ad be ef`) or literal text. To find hex-looking text (`1234`, `cafe`) as text, use double quotes (`"1234"`) or search from the text column (`Tab`) |
| `F3` | Find next match (wraps; selects the match) |
| `0-9 a-f` (hex grid) / any character (ASCII gutter) | Overwrite the byte under the cursor; two hex digits complete a byte and advance. Pending edits tint amber until saved |
| `Tab` | Switch typing between the hex grid and the ASCII gutter |
| `Cmd+Z` / `Cmd+Shift+Z` | Undo / redo byte edits |
| `Delete` | Revert the byte under the cursor to its on-disk value |
| `Cmd+S` | Write the changed bytes in place (never rewrites the whole file); refuses once if the file changed on disk, twice overwrites |
| `Esc` | Clear the selection and any half-typed nibble |
| Click / drag (hex grid or ASCII gutter) | Park the cursor / select a byte range |
| Wheel | Scroll three rows |

* Hex find: the status line says whether hex or text was searched for.

**Archive browser (`.zip`, `.jar`, `.whl` and other zip-based packages, `.tar`, `.tar.gz` / `.tgz`, `.tar.xz` / `.txz`, `.tar.bz2` / `.tbz2` / `.tbz`, `.tar.zst` / `.tzst`; misnamed containers detected by content)**

| Keys | Action |
|------|--------|
| `↑` / `↓` / `PageUp` / `PageDown` / `Home` / `End` | Move the member selection |
| `Enter` | Extract the selected member to a scratch copy and open it with its real viewer |
| `E` | Extract the selected member to a folder you pick |
| Click a member | Select it; a second click opens it |

**Audio / video (`.mp3`, `.wav`, `.flac`, `.m4a`, `.mp4`, `.m4v`, `.mov`)**

Open as a read-only info card: format, codec, duration, dimensions, sample rate, channels, bitrate and tags, plus a poster frame for video when `ffmpeg` is installed. `Media: Open in System Player` (palette) plays the file.

**Word documents (`.docx`, `.odt`, `.doc`)**

Open as a rendered read-only document: headings, emphasis, lists, tables and embedded pictures. `File: Reopen as Text` moves on to the underlying container (archive browser / hex).

A Word 97-2003 `.doc` shows its text, headings, lists and tables, without emphasis or pictures. A password-protected or Word 95 document says so instead.

**Jupyter notebooks (`.ipynb`)**

Open as a rendered document (markdown cells, highlighted code with `In [n]` frames, outputs including inline images). `File: Reopen as Text` shows the raw JSON; `File: Reopen as Preview` returns to the render.

Select a cell, then press `Enter` or double-click to edit its source with syntax highlighting. `Esc` commits the edit. `Shift+Enter` commits, runs code and selects the next cell. `Cmd+Enter` runs without advancing. Undo and redo work within the cell until you commit. The committed source change is one notebook undo step. Saving also commits the open edit.

In command mode, `Up`/`Down` or `k`/`j` select cells. Press `a` or `b` to insert code above or below. Use `Shift+A` or `Shift+B` for Markdown. Press `d d` to delete the selected cell, `m` or `y` to change it to Markdown or code, and `Shift+Up` or `Shift+Down` to move it. `Alt+Up` and `Alt+Down` also move a cell. Press `c` to clear its outputs or `Shift+C` to clear all outputs. Change the notebook structure once the run queue is empty. Move embedded attachments out of a Markdown cell before converting it to code.

Click a code cell's `▷` to run it in the notebook's kernel. The first run starts the kernel with a Python that has `jupyter_client` and `ipykernel`: the workspace's `.venv` or `venv`, then `$VIRTUAL_ENV`, then `python3`.

The notebook's `metadata.kernelspec.name` picks the kernel. If this machine does not have that kernel, a picker of the installed kernels opens, and the choice is written to `metadata.kernelspec`.

A running cell can ask for input. In **Notebook input**, `Enter` sends the exact line (including an empty line). `Esc` or a click outside interrupts the cell. Password prompts mask what you type. Progress bars that overwrite a line update in place, including in the saved output.

A running or queued cell shows `In [*]`. Cell edits and outputs are edits to the notebook: `Cmd+S` saves them and `Cmd+Z` takes them back.

Palette: `Notebook: Edit Cell`, `Notebook: Insert Code Cell Above/Below`, `Notebook: Insert Markdown Cell Above/Below`, `Notebook: Delete Cell`, `Notebook: Move Cell Up/Down`, `Notebook: Change Cell to Code/Markdown`, `Notebook: Clear Cell Outputs`, `Notebook: Clear All Outputs`, `Notebook: Run All Cells`, `Notebook: Interrupt Kernel` (stops the running cell and keeps the kernel), `Notebook: Restart Kernel` and `Notebook: Select Kernel`. Closing croft shuts the kernels down.

* `File: Reopen as Text` sticks for the tab. A kernel this machine lacks (a `conda-env-…` or a venv kernel from someone else's machine) opens the picker; it starts on the kernel for the notebook's language, and Save keeps the choice.

* Outputs (text, errors, images) stream into the cell. `Notebook: Select Kernel` picks another installed kernel.

**SVG (`.svg`)**

Opens as a rendered preview. `File: Reopen as Text` switches the tab to the editable XML source; an SVG that fails to parse opens as its source.

* The SVG preview renders shapes, text via system fonts, and embedded images. The Reopen as Text choice sticks for the tab; external edits refresh whichever view it shows.

## Run & Debug

Breakpoint debugging. Adapters by language:

* **Python** — debugpy, set up on first use in a private `~/.croft/debug-venv` (CPython 3.14+). The program runs under the project's own interpreter (the nearest `.venv` / `venv` / `.env` in the workspace, else `python3`); a launch.json `python` overrides it.

* **JavaScript / TypeScript** — under Node via **vscode-js-debug**, whose pinned `js-debug` server is downloaded to `~/.croft/js-debug` on first use. `node` must be on `PATH`, and TypeScript binds through source maps.

* **Browser JavaScript / TypeScript** — launch.json `chrome` / `pwa-chrome` and `msedge` / `pwa-msedge` configs start or attach to Chrome or Edge. `url`, `file`, `webRoot` (default: the workspace folder), `runtimeExecutable`, `runtimeArgs`, `userDataDir` and `pathMapping` pass through; an attach with no `port` uses 9222. With no display it runs with `--headless=new`.

* **Rust / C / C++** — `lldb-dap`, from the Xcode Command Line Tools on macOS or from `PATH` elsewhere (`lldb-dap`, `lldb-dap-18`, legacy `lldb-vscode`). On Linux install the LLVM package (e.g. `apt install lldb`); on macOS breakpoint binding also needs a permitted `debugserver`.

* Python: the project interpreter needs no debugpy and no 3.14. When the program stops on an exception, the Run and Debug panel and the status line name its type and message.

* Browser: "no display" means over SSH, or Linux with no `DISPLAY` or `WAYLAND_DISPLAY`; the status says the browser is headless.

* Rust / C / C++: the binary is built on launch.

croft reads **debug configurations** from `.vscode/launch.json` (JSONC) and `.croft/launch.json` (same schema, for repos that don't want a `.vscode/` directory; it also accepts a bare configuration array).

Mapped fields: `name`, `type` (`python`/`debugpy`, `lldb`/`cppdbg`, `node`/`pwa-node`, `chrome`/`pwa-chrome`, `msedge`/`pwa-msedge`), `request` (`launch`/`attach`), `program`, `module`, `args`, `env`, `envFile`, `cwd`, `preLaunchTask`, `stopOnEntry`, `port` (node and python attach), `processId` (lldb attach), and `breakpoints`. Every other field passes through to the adapter.

* `args` 可以是字符串数组（`["arg1", "two words"]`），也可以写成按空白拆分的字符串（`"arg1 arg2 arg3=xc"`），字符串中可用单/双引号保留参数内空格；未闭合引号会导致配置解析失败。
* 配置字符串（如 `args`、`env`）支持启动时向用户收集输入的 `$(...)` 指令：`$(getstring "提示" timeout=秒 default="默认值")` 取字符串，`$(choice "提示" "opt1 | opt2 | opt3" timeout=秒 default="opt2")` 单选（选项用 `|` 分割，字符串有空格时用单/双引号）。启动配置或 compound 时所有指令去重收集到同一个 `Launch Inputs` 页面；`Tab`/`↑`/`↓` 切字段，`←`/`→` 切选项，`Enter` 提交，`Esc` 取消。`timeout` 到期采用 `default`（choice 未写则第一项），全部字段都按超时默认完成时自动继续启动。
* `env` 中定义的键值可在配置内作为 `${键名}`（或 `${env:键名}`）引用，launch.json 的 `env` 优先于 shell 环境变量；`env` 值可互相引用，循环依赖报错，同名自引用回退 shell 环境变量。除用户输入指令外，配置字符串还支持自动求值（不进入输入页面）的 `$(readfile 路径 default="回退")`（读取工作区文件并裁掉末尾换行）与 `$(shell "命令" timeout=秒 default="回退")`（工作区目录执行命令取 stdout，未写 timeout 默认 10 秒，超时/非零退出/启动失败时用 default，否则报错）。
* `preLaunchTask` matches a Tasks: Run Task label. The launch waits for exit 0, or, for an `"isBackground": true` watch task, for its first build to end with no errors.

* `breakpoints` 在配置启动时设置断点：`"main"`（函数入口）、`"board.c:1777"`（文件第 1777 行）、`"board.c:fun1"`（`board.c` 中 `fun1` 函数起始位置）、`"fun1():11"` 或 `"fun1:11"`（`fun1` 第 11 行，函数名所在行算第 1 行），以及带文件限定的 `"board.c:fun1():11"` / `"board.c:fun1:11"`。不含 `.` 或路径分隔符的 `名字:行号` 按函数相对行解析（`file:line` 请写成 `board.c:1777`、`src/board:1777` 这类路径形式；无扩展名的文件写成 `./Makefile:10` 或带目录路径）。只写文件名（不带目录）时在整个工作区查找；不带文件的函数先查已打开编辑器，再查工作区。解析成功的条目会加入 BREAKPOINTS 列表（包括函数断点），行为与手动设置的断点一致；成功应用的条目与无法解析的条目（以及适配器报告未绑定的函数断点）都会在调试控制台点名提示，且无法解析的条目不阻止启动。

* A `cppdbg` configuration's `environment` and `stopAtEntry` map to `env` and `stopOnEntry`; its gdb-only keys (`MIMode`, `miDebuggerPath`, `setupCommands`, …) have no effect.

* A Python session steps through your own code only unless the configuration sets `"justMyCode": false`.

* A background `preLaunchTask` (such as `tsc --watch` with `$tsc-watch`) keeps running after its first build.

* `cppdbg`: an explicit `env` wins per key, and the debug console names the gdb-only keys that have no effect.

* Adapter-specific keys such as `justMyCode` and `sourceMaps` pass through.

`${workspaceFolder}`, `${file}`, `${fileBasename}`, `${fileBasenameNoExtension}`, `${fileDirname}`, `${fileExtname}`, `${cwd}`, `${pathSeparator}`, and `${env:VAR}` substitute; an unresolvable variable fails the launch with a named error. `console` is forced to `internalConsole`.

**Compounds** (`"compounds": [{ "name": …, "configurations": [...] }]`) are read from the same file and listed in that picker. Selecting one launches every member as its own debug session; "Debug: Switch Session" moves between them.

* Members may be bare names or `{ "folder", "name" }` objects.

* A member that fails to start leaves the others running, and `"stopAll": true` stops the rest when one ends.

* `presentation.hidden` keeps a compound out of the picker; `presentation.group` and `presentation.order` sort it.

* A background member's output reaches the debug console, tagged with its name.

* A compound naming a configuration no launch.json declares reports that member by name. Focus lands on the first member.

* A member's own `preLaunchTask` is skipped, with a status saying so; the compound's task runs first.

* A compound's own `preLaunchTask` is honoured: it runs before the member starts and the launch waits for it to exit 0, chaining with the member's own task if it declares one (VS Code runs both).

* A compound asking only to be hidden launches normally. A `presentation` value of the wrong type (`"hidden": "true"`) is refused and named.

"Debug: Add Configuration…" writes a new entry to `.croft/launch.json`. A `.croft/launch.json` with comments or trailing commas is left alone and the entry is shown for you to paste in; a `.vscode/launch.json` is never touched.

The Run and Debug empty state lists the workspace's visible `launch.json` configurations and compounds directly under the config row, so clicking an entry selects and starts it without opening the picker. When no target has been picked explicitly, the first visible configuration in `.croft/launch.json` is selected automatically, so the primary button and `F5` start it right away (for example `Debug N20 Cortex-M3`); a `.vscode/launch.json` alone does not auto-select. Pick a configuration with "Debug: Select and Start Debugging" or the config row under the panel's button (the full picker also offers "Debug active file — no configuration" and "Add Configuration…"). Picking "Debug active file" keeps the active-file target instead of re-selecting the default. The panel's primary button then shows `Debug <configuration name>` and starts that pick (as `F5` and restart do); with no configuration selected it shows `Debug <file>` for compiled source or `Run <file>` for scripts/executables, and a source extension with a debug adapter stays `Debug` even if the file's permission bits carry `+x`. An edited launch.json is re-read on the next `F5`.

Every launch (`F5`, restart, a picked configuration or compound, Debug Test, the Run button) first saves the unsaved editors (VS Code's `debug.saveBeforeStart`), without format on save. A file changed on disk since it was opened is not overwritten; the status line names it.

Set `"disable_save_before_debug": true` (or VS Code's `"debug.saveBeforeStart": "none"`) to launch without saving.

* The debuggee reads its files from disk, while breakpoints follow the buffer. With saving off, the status line names the unsaved files the launch runs without.

| Keys | Action |
|------|--------|
| `F5` | Start debugging (the selected `launch.json` configuration, or the active file when none is selected), or resume when paused |
| `Shift+F5` | Stop the debug session |
| `Shift+Cmd+F5` | Restart the debug session |
| `Ctrl+F5` | Attach to a running Python process. `Ctrl`+`J`/`Ctrl`+`K` move one row, `Alt`+`N`/`Alt`+`P` move one row down/up and wrap at the ends, and `Ctrl`+`F`/`Ctrl`+`B` page to the new page's first row |
| `F6` | Pause (interrupt) a running program |
| `Cmd+Opt+Shift+G` | Switch to the next debug session of a compound |
| `F9` | Toggle a breakpoint on the cursor's line (a red dot in the gutter) |
| `Shift+F9` | Add or edit a conditional breakpoint on the cursor's line |
| `Shift+Alt+F9` | Add or edit a logpoint on the cursor's line (amber diamond; prints instead of pausing) |
| `Alt+F9` | Toggle break on raised (not just uncaught) exceptions |
| `F10` | Step over (`Alt`+`M` / `Shift+F10` is Show Context Menu, as in VS Code) |
| `F11` / `Shift+F11` | Step into / out (palette: "Debug: Step Into" / "Debug: Step Out"). Command ids: `step_into` / `step_out` |

With the **terminal pane** focused and no debug session live, a bare `F5` / `F9` / `F10` / `F11` goes to the app running in the shell. Modified chords keep their croft meaning everywhere.

The updater's chord is `Ctrl+Shift+F9` (`Cmd+Shift+F9` too); you can also click the status bar's "Update ready" or rebuild pill, or run "Help: Update croft (Relaunch or Rebuild)" from the Command Palette.

It relaunches into a landed update, or rebuilds and reinstalls when croft is older than its source checkout. Otherwise it stages the version the update popup offers, or checks for a newer release.

* `F9` stays Toggle Breakpoint whatever the updater is doing; a breakpoint is pushed live to a running session.

* Updater: "Update ready" relaunches; "⟳ croft abc1234 < repo def5678" rebuilds in the background. With no version on offer it checks now and says what it found, including when there is no internet connection.

* Bare-key forwarding lets process-compose's `F10` Quit and htop's `F9` kill work.

Right-click the editor **gutter** for a breakpoint menu on that line: **Add Breakpoint** / **Remove Breakpoint** and **Add Conditional Breakpoint** / **Edit Condition**.

调试器暂停时，右键编辑器**正文**可选择 **Add to Watch**（取指针所在的变量或成员访问路径，例如 `channels[1].status` 或 `p->head`，存在单行选区时优先使用选区；声明中的数组维度会被省略，例如 `struct lane_port g_ports[2]` 加入 `g_ports`）以及点击行上的 **Add Breakpoint** / **Remove Breakpoint**。`Alt`+`M`、`Shift+F10` 和 `Menu` 键也会在光标处打开同一菜单；这些调试菜单项仅在暂停时出现。

When paused, the Run and Debug panel shows the **call stack** (click a frame to inspect it), an expandable **variables** tree, and a **debug console** with a `❯` **REPL prompt** that evaluates expressions in the selected frame.

Scroll the debug tree with the mouse wheel, drag its scrollbar, or press `PageUp` / `PageDown` from the prompt. `Tab` from an empty prompt or `Shift+Tab` moves to the first or last row. Use the arrows, `Home`, `End` and the page keys to move through rows, `Enter` to open a row and `Esc` to return to the prompt.

The console is mirrored to the OUTPUT panel's **Debug Console** channel, where it can be searched and copied. Hovering a variable in the editor shows its current value.

**BREAKPOINTS** 列表同时显示源码行断点与函数断点（包括 `launch.json` 的 `"breakpoints"` 条目，例如 `rt_hw_board_init`）。点击函数断点行会跳到它的定义；`✕` 或 `Delete` 将其移除。每次启动调试时，成功应用的 `"breakpoints"` 条目会记录到 Debug Console；适配器报告未验证的函数断点会在那里点名并给出原因，而不是静默失败。

The panel's rows take the keys too, as VS Code's VARIABLES, WATCH and CALL STACK lists do:

| Key | Action |
|-----|--------|
| `↑` / `↓` at the prompt | Recall an expression or return to the unsent draft. The last 100 distinct expressions stay in memory per workspace |
| `←` / `→`, `Home` / `End`, `Ctrl+A` / `Ctrl+E` at the prompt | Move the caret or go to the start or end |
| Paste at the prompt | Insert text at the caret. `↵` marks a line break and `⇥` marks a tab. Only `Enter` runs the expression |
| `Tab` with text at the prompt | Ask a supporting debugger for completions in the selected frame. Use `↑` / `↓` to choose, click or press `Tab` or `Enter` to insert, `Esc` to dismiss |
| `Tab` (empty prompt or no completion support) / `Shift+Tab` | Move the keys to the first / last row. `Tab`, `Shift+Tab`, `Esc` or a click on the prompt hand them back, and typing on a row goes to the prompt |
| `↑` / `↓`, `Home` / `End`, `PageUp` / `PageDown` | Move between rows; section headers are skipped |
| `→` / `←` | Expand / collapse a variable or scope; `←` elsewhere steps to the row it sits under |
| `F2` on a variable, `Enter` on a leaf | Set Value when the paused debugger supports assignment. The context menu offers the same action. Variables, watches and inline values refresh after each edit or console evaluation |
| `Enter` / `Space` | What a click on the row does: inspect a frame, expand a variable, jump to a breakpoint, add a watch |
| `Delete` (`Cmd+Backspace` on a Mac) | Stop watching a WATCH row, or remove a BREAKPOINTS row. Plain `Backspace` edits the prompt, as typing does |
| `Alt`+`M` / `Shift+F10` / Menu key | The row's right-click menu: Copy Value, Copy as Expression, Edit Expression, Add to Watch, Remove Expression, Copy Call Stack. Edit Expression opens the same prompt prefilled with the watch expression and replaces it in place (Esc cancels) |
| In the Add Watch Expression / Edit Watch Expression prompt | Typing filters the paused frame's Locals and Globals / Statics variables and their struct members (`arr[0]`, `obj.field`, `port->xx`); a member path such as `port->`, `payload.` or `channels[1].` loads the needed children on demand. `Tab` / `Ctrl+Space` opens the list, `↑` / `↓` or `Ctrl+J` / `Ctrl+K`, `PageUp` / `PageDown` choose, `Tab` / click / `Enter` accepts, and `Esc` dismisses the list first and closes the prompt on the next press. `Enter` on an exact candidate submits; when a candidate changes the text, `Enter` first accepts it and a second `Enter` submits |

* Click a structured watch or use `Enter` or `→` to expand it. Hover to read the full value. Expanded watches reopen at the next pause.
* CONSOLE RESULTS holds the last 32 distinct object expressions at this pause. Expand one to inspect its children without running the command again. Leaving the frame clears these rows and keeps the console transcript.

* Program output keeps its colours (pytest `--color=yes`, chalk, coloured logging) and long lines wrap to the panel's width. The OUTPUT channel shows it at full width, without colour codes.

* The gutter breakpoint menu does not move the cursor.

When the session ends the console output stays on screen. If the program exited without hitting a breakpoint you set, the panel says so.

Gutter marks: the paused line is a yellow `▶`, a breakpoint a red `●`, a conditional breakpoint a red `◆`, and a breakpoint the adapter could not bind a hollow `○`.

Also in the Command Palette: Start / Stop / Pause / Restart Debugging, Toggle Breakpoint, Add Conditional Breakpoint, Continue, Step Over, Step Into, Step Out, Step Into Target (pick which call on the paused line to enter), Toggle Break on Raised Exceptions, and Attach to Python Process.

* Step Into Target: an adapter that cannot list the calls steps into the first. Uncaught exceptions always break.

## Extensions sidebar

Jump here with `Cmd+Shift+X` (or the activity-bar icon, or the Command Palette's "View: Show Extensions"). The panel has three sections:

- **BUILT-IN** — the PDF and CSV viewers, Vim mode, the Color Themes, the language servers (Python, TypeScript, Rust, Go, YAML, JSON, HTML, CSS, Bash, TOML, C, C++) and the debuggers (Python, LLDB, JavaScript), each with a **toggle switch**. Disabling a debugger removes it from F5 for its file types.

- **INSTALLED** — extensions you added (from the catalog below or by dropping a manifest into `~/.config/croft/extensions/<id>/`), also with enable/disable toggles.

- **AVAILABLE** — the curated **MCP server catalog**; **+Add** installs and enables one. Seeded with **Web Fetch**, **Time**, **MarkItDown** (convert a PDF/DOCX/URL to Markdown), and **csvlens** (a terminal spreadsheet viewer for CSV/TSV).

To uninstall an INSTALLED catalog extension, click its **trash button** (🗑) or select the row and press `Delete`; `Enter` on the confirmation popup removes it, `Esc` keeps it. A manifest you added by hand has no trash button and is never deleted; disable it instead.

**MCP sidecar extensions** contribute commands to the Command Palette (`Cmd+Shift+P`). Adding **Web Fetch** gives *"Web: Fetch URL as Markdown"*: it prompts for a URL, fetches it via the `mcp-server-fetch` sidecar and opens the result in a Markdown scratch buffer.

The first time you run a sidecar command, a one-time consent popup shows the exact command croft will run. A tool whose definition has changed since is refused; turning the extension off and on, or uninstalling and re-adding it, approves the new definition.

Disabling the extension removes its commands from the palette.

**Viewer extensions** run a terminal program on a file. Adding **csvlens** gives CSV and TSV files an *Open in csvlens* entry in the Explorer's right-click menu and a *csvlens: Open in csvlens* palette row; either opens the file in a new terminal pane.

Its first run shows the same one-time consent popup. The tool is used from PATH when present; otherwise its pinned release is downloaded.

A filter box at the top narrows all three sections by name, blurb, or id.

| Keys | Action |
|------|--------|
| Type any character | Filter the list (matches name / description / id) |
| `Backspace` | Delete the last filter character |
| `Up` / `Down` | Move the selection |
| `Space` / `Enter` | Flip the selected extension's toggle (on AVAILABLE rows, add it) |
| `Delete` | Uninstall the selected INSTALLED catalog extension (back to AVAILABLE) |
| `Esc` | Clear the filter, or leave the view when it's already empty |
| Click a row | Select it |
| Click the toggle switch | Flip that extension on/off |
| Click the `✕` in the filter box | Clear the filter |
| Hover any row | Tooltip explaining the toggle / `+Add` / how to uninstall |

Disabling takes effect immediately: a disabled PDF/CSV viewer opens that file type as plain text, a disabled Vim makes `Cmd+E` inert, and a disabled language server stops. The choice persists in `~/.config/croft/config.json`.

* Lifecycle: Available → Add → Installed → Enable → provisioned on first use; each step is visible and reversible.

* Toggles are blue when on, grey when off. The trash button sits just left of the toggle; an uninstalled extension drops back to AVAILABLE.

* Hover any row for a tooltip explaining the toggle, `+Add` or the trash button.

* Sidecar servers are installed pinned (via `uv`/`npm`) into croft's managed directory and started on first use. croft queries no remote marketplace.

* A language server turned back on or added starts at once for the files already open.

## Terminal

| Keys | Action |
|------|--------|
| `Alt`+`X` | Send Selection/Line to Terminal: run the editor's selection in the active terminal pane, then Enter: a block goes as one paste (bracketed when the program asked for it), so a `python3`, `psql` or `node` REPL gets it whole. With no selection it runs the caret's line and moves the caret to the next non-blank line, so repeated runs step through a script. With several carets every selection runs, in buffer order and one per line. Focus stays in the editor. Also Command Palette: `Send Selection/Line to Terminal`, and `run_selected_text` in keybindings.json |
| Any key croft does not bind | Forwarded to the shell (arrows, most `Ctrl+letter`, `Alt+x`, function keys) |
| A chord croft binds | **Claimed by croft, whatever pane has focus**; the shell never sees it. Everything else is forwarded. The claimed chords are listed below the table |
| Command Palette: `Terminal: Clear` / `Rename` / `Kill the Active Terminal Instance` / `Split Terminal` / `Create New Terminal (With Profile)` / `Quick Select` / `Enter Copy Mode` / `Show Command History` / `Open Scrollback in Editor` | The terminal's actions as commands, acting on the active pane. A chord bound to one in `keybindings.json` is taken before the shell sees it. Command ids are below the table |
| Command Palette: `Terminal: Run Selected Text in Active Terminal` | Run the editor's selection in the active terminal pane; with no selection, the caret's line, then move to the next non-blank line. Focus stays in the editor. Command id: `run_selected_text` |
| Bare `F5` / `F9` / `F10` / `F11` | Forwarded while the terminal is focused and no debug session is live. Modified, they keep their debug meaning everywhere |
| Mouse drag | Select text; drag past an edge to auto-scroll through history. In a full-screen app that scrolls by repainting, the highlight follows its text |
| `Shift`+click | Extend the existing selection to the clicked cell instead of starting a new one |
| Click / drag inside a full-screen app that tracks the mouse | The app gets the press and release; a drag goes to the app only when it asked for motion. `Shift`+click / `Shift`+drag always selects with croft |
| Mouse wheel | At a shell prompt, scroll the scrollback (any keystroke snaps to the bottom). When a full-screen app tracks the mouse, the wheel scrolls that app; `Shift`+wheel scrolls croft's scrollback |
| `Ctrl`+`B` | Forwarded to the app in the pane while the terminal is focused; the side bar keeps `Cmd`+`B`, the palette and the menu |
| `Ctrl`+`F` | Forwarded to the app in the pane while the terminal is focused (`0x06`: vim page-forward, readline forward-char); Find in terminal keeps `Cmd`+`F` and `Ctrl`+`Alt`+`F` (macOS `Cmd`+`Opt`+`F`) |
| `Ctrl`+`P` | Forwarded to the app in the pane while the terminal is focused (the shell's previous-history key, `0x10`); Quick Open keeps `Cmd`+`P`, and the Command Palette keeps `Ctrl`+`Shift`+`P` from the terminal |
| `Ctrl`+`Q` / `Ctrl`+`V` | Forwarded to the app in the pane while the terminal is focused. Quit keeps `Ctrl`+`Q` from every other pane; paste keeps `Ctrl`+`Shift`+`V`, `Cmd`+`V` and the pane menu |
| `Cmd+F` / `Ctrl+Alt+F` (macOS `Cmd+Opt+F`) | Find in terminal: search the active pane's screen and scrollback; `Enter`/`F3` next, `Shift+Enter`/`Shift+F3` previous, `Esc` closes. In a full-screen app it searches the visible screen only. Plain `Ctrl`+`F` reaches the program in the pane |
| `Cmd+Opt+Up` / `Cmd+Opt+Down` (Linux: `Ctrl+Alt`) | Jump to the previous / next command prompt. Needs shell integration, auto-installed for zsh, bash and fish; opt out with `CROFT_SHELL_INTEGRATION=0`. In the alternate screen (vim, vimdiff, less, …) the chords pass through to the running program instead |
| Click a gutter dot on the pane's left border | Open that finished command's menu (dot: blue for success, red for a non-zero exit), headed by its exit code and runtime: **Copy Output**, **Select Output**, **Re-run Command** |
| `Cmd+K` `Shift+C` / `Shift+S` / `Shift+R` | For the last finished command in the active pane: copy its output, select its output, re-run it |
| `Ctrl+Shift+Y` | Copy mode: move a cursor with vi keys or arrows; `v` / `V` / `Ctrl+V` select characters, lines or a block; `y` or `Enter` copies and exits, `Esc`/`q` exits |
| `Ctrl+Shift+H` | In the terminal pane: search command history across sessions. Type to filter, `Ctrl+R` cycles the scope (all / this directory / failed only), `Enter` types the pick at your prompt |
| `Cmd+K` `Shift+T` | Reopen the closed terminal: for 10s after closing a pane its process and scrollback stay alive, and this brings it back |
| `Cmd+K` `Shift+W` | Reopen the closed editor tab with its pin state, cursor and scroll, back through the last 20 closes; deleted files are skipped |
| `Ctrl+Shift+Space` | Quick select: every URL, path, git SHA, UUID, IP, hex colour/address and long number gets a label. Type it to copy the match, in UPPERCASE to also paste it |
| `Cmd+Enter` (Markdown; `Ctrl+Enter` on Linux) / click `▷` (preview) | Runnable docs: run the `sh`/`bash`/`zsh`/`fish` fence (and `python`/`node` when on PATH) after a confirm popup showing the block, its pane and directory; `Y` runs it. Details below the table |
| `Cmd`/`Ctrl`+`K` `Shift`+`J` | User Menu: your own short list of commands from `~/.config/croft/menu.json` (palette: "Preferences: Open User Menu (JSON)" seeds a starter file), opened as a drop-down over the editor; the same commands head the Command Palette, marked with a star, while its query is empty. A row is `{ "command": "<id>" }` (the ids `keybindings.json` uses; `"label"` renames it, `"pinned": false` keeps it out of the palette), `{ "label": "…", "items": [...] }` for a submenu (one level; a group inside a group is skipped), or `{ "separator": true }`. Only built-in commands are accepted; the file is read each time the menu or palette opens |
| Triggers (no chord) | Output triggers from `~/.config/croft/triggers.json` (palette: "Preferences: Open Terminal Triggers (JSON)", reloaded on save): each rule is a regex plus an action (`highlight`, `notify`, `bell`, `capture`, `redact`). Details below the table |
| Agents: Show Changed Files (palette) | The review queue: one row per agent, with its changed files grouped and counted by workspace root (a worktree lane's group is named by its branch) |
| Agents: Open Agent Lane (palette) | Open the Explorer's AGENT LANE (also in the EXPLORER ⋯ menu): each agent and the files it changed, unreviewed first. Click a file to diff it against its reviewed snapshot |
| Agents: Review a Changed File… (palette) | Pick from every agent lane's files (`●` unreviewed, `+n −m` since review); Enter opens the file's diff against its reviewed snapshot |
| Agent lanes (no chord) | Agents are defined in `~/.config/croft/agents.json` (palette: "Preferences: Open Agent Lanes (JSON)", reloaded on save). Built in: claude, codex, aider, gemini. A row's `launch` is the command a new lane starts |
| Problem matchers (no chord) | Problem matchers from `~/.config/croft/matchers.json` and workspace `.croft/matchers.json` (palette: "Preferences: Open Problem Matchers (JSON)", reloaded on save) turn tool output into PROBLEMS entries. See [MATCHERS.md](MATCHERS.md) |
| `Cmd+K` `I` | Toggle broadcast input: every keystroke and paste goes to every terminal pane. Enabling asks first; receiving panes show a red `⇶` pill; closing down to one pane switches it off |
| `Cmd+K` `Shift+I` | Exclude the active pane from broadcast input (or include it again); it still receives its own typing |
| `Shift+PageUp` / `Shift+PageDown` | Page through the pane's scrollback; `Shift+Home` jumps to the oldest line, `Shift+End` to the live bottom. Depth: 5000 lines by default, `terminal_scrollback` in `config.json` (new panes) |
| Mouse selection (with Copy on Selection) | "Terminal: Copy on Selection" in Settings (VS Code's `terminal.integrated.copyOnSelection`, off by default) copies a finished drag-selection to the clipboard |
| ANSI colors (no chord) | Pane colors use the theme's own 16-color ANSI palette; a theme extension overrides it with a 16-entry `ansi` array in its `[[themes]]` block |
| `imgcat`-style images (no chord) | A program printing an iTerm2 inline image (`imgcat photo.png`) shows the picture at its output row, scrolling with the text. The newest image per pane shows |
| `Cmd+K` `D` | Open the pane's entire scrollback, colours included, in a pinned rendered log tab; the dump is written under `~/.cache/croft/scrollback/`. Output with no colour opens a plain scratch tab instead |
| `Cmd+K` `N` | Annotate the selection: pin a note to the selected output; click the underlined span to read it. `Cmd+K` `N` on a note edits it (blank deletes); `Cmd+K` `Shift+N` deletes. Session-scoped |
| Click the prompt line | Move the shell cursor to the clicked column (zsh, bash and fish). Only at a prompt, only on the cursor's own row |
| Scrolled into long output (no chord) | The command that produced the output pins to the pane's top row with the scroll depth |
| Timestamps (palette toggle) | "Terminal: Toggle Timestamps" shows each row's arrival time (HH:MM:SS) down the right edge; a row that arrived 60s+ after its predecessor is tinted amber |
| Host accents (config) | `host_accents` rules in `config.json` ({"pattern": "prod-*", "accent": "#f14c4c", "badge": "PROD"}) give a pane whose hostname matches an accent border, warning pill and badge; reloaded on saving config.json |
| Progress reports (no chord) | A program reporting progress (OSC `9;4;state;percent`) fills the pane's bottom border as a gauge: blue normal, red on error, yellow paused, a sweeping segment while indeterminate |
| `Cmd+C` / `Ctrl+Shift+c` | Copy the terminal's selection (on a remote session, to the clipboard of the machine you are typing at). In a program that tracks the mouse, **Shift+drag** selects |
| `Cmd+T` / `Ctrl+Shift+t` | Open another terminal beside the current one (each has its own PTY, scrollback, selection) |
| `Cmd+W` / `Ctrl+Shift+w` | Close the active terminal (no-op when one is left; `Ctrl+J` cycles split / maximized / hidden) |
| `Cmd+]` / `Cmd+[` | Cycle to the next / previous terminal (or click one). Palette: "Terminal: Focus Next Terminal" / "Terminal: Focus Previous Terminal", from any pane |
| Click the `⌄` caret (beside `+`) | Open the terminal profile menu: pick a shell (from `/etc/shells` + `$SHELL`) to launch a new pane |
| `Cmd+K` `R` | Rename the active terminal pane (a blank name clears it, restoring the auto label) |
| `Cmd+K` `K` | Clear the active terminal's screen and scrollback |
| `Cmd+K` `M` | Maximize the active terminal across the panel; press again to restore the even split |
| Click the up chevron (right end of the panel's tab row) | Grow the whole panel over the editor, as `Ctrl+Shift+j` does; the down chevron restores it. Shown on every panel tab |
| Click the down chevron (left of the up chevron on the panel's tab row) | Hide the whole bottom panel. Shown on every panel tab |
| Click the `⛶` button (right end of the panel's tab row, left of the chevrons) | Maximize the active pane to the panel's full width; the other terminals move to a rail down the right edge. Shown with two or more terminals |
| Click the `‹` button (left of `-`) | Collapse that pane to a one-column strip. The pane keeps running, and `-` still closes |
| Click a collapsed strip | Give that pane its width back |
| Right-click a collapsed strip | Open the pane menu on the folded pane, which has **Expand Terminal** |
| `Cmd+K` `[` | Collapse the active terminal pane. Collapsing the last expanded pane is refused; `Ctrl+J` cycles split / maximized / hidden |
| `Cmd+K` `]` | Give every collapsed pane its width back |
| Click a rail row | While maximized: make that terminal the maximized pane |
| Wheel over the rail | Scroll the rail when there are more terminals than it has rows |
| Right-click a terminal pane | Pane menu: **Copy**, **Paste**, **Rename Terminal**, **Clear**, **Split Terminal**, **Kill Terminal**, **Quick Select**, **Copy Mode**, **Command History**, **Open Scrollback in Editor**, **Reopen Closed Terminal**, **Maximize Terminal**, **Collapse Terminal**, **Broadcast Input** |
| `Cmd`/`Ctrl` + click a printed URL | Open it. On a remote session a loopback dev-server URL (`http://localhost:3000`) is forwarded over SSH first, then opened in your local browser. OSC 8 hyperlinks work too |
| `Cmd`/`Ctrl` + click a printed `path:line[:col]` | Open that file in the editor at that line and column (compiler errors, test failures, grep hits, Python tracebacks); relative paths resolve against the pane's current directory |

* Chords croft claims from every pane: `Ctrl` + **F J S**, and `Ctrl` + **P** everywhere except a focused terminal (there the shell gets it), plus `Ctrl+Shift` + **B C D E F H J L M O P R S T U V W X Y**.

* Also claimed: `Cmd` + **B C E F K P S T V W**, and `Cmd+Shift` + **B C D E F H L M O P R S T U V W X**.

* Forwarded to the app: `Ctrl+A` `C` `D` `E` `K` `L` `R` `U` `W` `Z`, and `Ctrl+B`, `Ctrl+P`, `Ctrl+Q` and `Ctrl+V` while the terminal pane is focused. `Cmd+B` and `Cmd+P` reach croft from anywhere.

* Terminal command ids: `terminal_clear`, `terminal_rename`, `terminal_kill`, `terminal_split`, `terminal_new_with_profile`, `terminal_quick_select`, `terminal_copy_mode`, `terminal_command_history`, `terminal_open_scrollback`. `croft import-vscode` maps VS Code's `workbench.action.terminal.clear` / `rename` / `kill` / `split` / `newWithProfile` chords to them.

* A chord bound to a `Terminal:` command is taken before the shell sees it while the terminal has focus, and shows in the pane's right-click menu. On Linux this is how to clear or rename from the terminal, where `Ctrl+K` goes to the shell.

* A drag goes to apps that asked for motion (vim with `mouse=a`, lazygit); an app that asked for clicks only (Claude Code) keeps croft's drag-to-select. The wheel scrolls apps that track the mouse (Claude Code, htop, vim with `mouse=a`).

* A double-click over an app that tracks the mouse goes to the app, so word-select is not available there. Full-screen apps that don't track the mouse still get arrow keys.

* A command over 10s that finishes in a pane you are not focused on is announced in the status bar.

* Copy mode motions: `h`/`j`/`k`/`l` or arrows, `w`/`b`/`e` words, `0`/`$` line start/end, `g`/`G` oldest/newest line, `Ctrl+U`/`Ctrl+D` half page, `PageUp`/`PageDown` full page.

* Command history records each command's directory, exit code, duration and time; `↑`/`↓` select, `Esc` closes. Plain `Ctrl+R` still reaches your shell's own reverse search.

* Reopen Closed Editor: the file's undo history comes back while it still holds the text it had when it closed (kept for the last 30 closed files).

* Quick select: paths include `path:line:col`; `Backspace` erases a typed char, `Esc` cancels.

* Runnable docs: a `console` / `shell-session` fence, or a shell fence that opens with a `$ ` prompt, runs only its commands; its other lines are sample output.

* Runnable docs: the block runs in a pane named by the document's path (`<file>:<n>` in the popup), in the document's directory (the workspace root with `{cwd=root}`). A shell block of several lines runs as one script, on past a failing line.

* Runnable docs: blocks that look destructive (`rm -rf`, `sudo`, `curl … | sh`, redirects, `nc`, `chmod`, `--force`, `git reset --hard`) or say `{confirm}` turn the popup red. `{run=false}` removes the `▷`.

* Runnable docs: after a block finishes, its last twelve rows of output and a non-zero exit code appear under the fence in the preview. `{persist}` writes that output back into the document; `{timeout=N}` stops the capture after N seconds without stopping the block.

* Triggers: `highlight` recolours every visible occurrence (per-rule `#rrggbb` fg/bg), `notify` posts a status-bar notice (`\0` whole match, `\1`-`\9` capture groups), `bell` posts a bell notice, and `capture` collects the matching line into the CAPTURES tab.

* Triggers: `redact` masks the match (capture group 1 when the regex has one) as `••••`. A click on the mask reveals it; copies carry the real value unless the rule says `"copy": "masked"`, and the `Cmd+K D` scrollback dump is always masked.

* A built-in redact set is on by default (Settings: "Terminal: Redact Secrets"): AWS keys, `sk-`, `ghp_`/`github_pat_`, GitLab `glpat-`, Slack `xox`, Stripe `sk_live_`/`rk_live_` and Google `AIza` keys, JWTs, bearer tokens and the password in a `scheme://user:password@host` URL. "Terminal: Reveal Redacted Secrets for 10s" lifts the masks briefly.

* Triggers: `notify`, `bell` and `capture` fire once per completed output line, and never inside full-screen apps.

* `agents.json`: a row named like a built-in replaces it.

* Problem matchers are regexes with named groups; `applies_to` globs scope them to matching commands. tasks.json `problemMatcher` (`$gcc`, `$tsc-watch`, inline patterns) is honoured when a task runs.

* Pane menu: **Copy** shows while the pane has a selection, **Kill Terminal** with more than one pane, **Reopen Closed Terminal** while one is in its undo window. When active, the last three rows read **Restore Terminal Split**, **Expand Terminal** and **Exclude from Broadcast**.

* Run Selected Text: a block goes as one paste, so a `python3`, `psql` or `node` REPL gets it whole. Repeated runs with no selection step through a script.

* Selection in a full-screen app: rows covered by the app's chrome (an input box, a floating pill) drop out; a row with an overlay in its middle keeps both ends.

* That selection hides only when no rows remain, reappears as the text scrolls back, and copy still yields all of it. A drag held past an edge forwards wheel ticks, so the app scrolls under the drag.

* Scrollback at a shell prompt is 5000 rows. Find highlights the active match in orange and the rest in yellow; a full-screen app never sees `Cmd+F` / `Ctrl+Alt+F`.

* Prompt navigation parks the prompt at the top of the pane. Shell integration for zsh is a `ZDOTDIR` shim that sources your own dotfiles unchanged.

* Shell integration for bash is the `$ENV` + `--posix` bootstrap on 4.4+; macOS's bash 3.2 reads the same hooks through `--rcfile`.

* Shell integration for fish is a `vendor_conf.d` script that defers to fish 4's native marks and adds hooks only on old fish.

* Copy mode's cursor is a green block. Command history filtering is case-insensitive, duplicates collapse to the newest run, and `Enter` does not run the pick.

* Reopen Closed Terminal: after the 10s window the pane is disposed.

* Quick select labels are short home-row keys; the bottom-most match gets the cheapest.

* Runnable docs: in a transcript the `$ ` prompt (or a `console` fence's root `# `) is stripped. A command continued with `\`, a trailing `|` / `&&`, an open quote or a heredoc keeps its continuation lines; a transcript with no prompt line has no `▷`.

* Runnable docs: every block confirms. A pane sitting idle at a prompt is reused. A block with a control or bidi/zero-width character is never runnable.

* Runnable docs: a block holding a `#` runs as one command, so a comment stays a comment even in zsh without `interactive_comments`.

* Runnable docs: the output note may instead say croft stopped waiting while the block kept running. `{persist}` is the only attribute that changes the file on disk.

* Triggers: `highlight` covers scrollback; click a CAPTURES entry to jump its pane back to that line. The status bar counts masks on screen.

* Built-in AWS redaction covers access key ids, plus the secret access key and session token wherever a variable, config key, JSON field or `aws configure` prompt names them.

* Agents: Show Changed Files: a worktree lane's group is named by its branch (`agent/fix-login 4`), any other root by its folder name (with the parent, or the full path, when names clash).

* A grouped row shows labels and counts (`claude: 6 to review — croft 2; agent/fix-login 4`). A row under one root reads `agent: n to review (a.rs, b.rs)`, with at most three names then `…`.

* A changed file outside every root is counted under "outside the workspace".

* AGENT LANE: clicking an agent's row folds its files. The queue and reviewed marks are kept per workspace across restarts; the section takes no room until an agent has changed something.

* `agents.json` also says which foreground processes are agents and what their prompts look like. Built-ins launch as their own name; a replacing row without `launch` keeps it.

* Problem matchers publish when a command finishes; `background` begins/ends patterns make watch tasks (`tsc --watch`) republish on every recompile.

* Broadcast input (iTerm2's `Cmd+Opt+I`) switches off instantly. In the editor `Alt`+`D` is Show Definition instead (`Cmd+K` `Cmd+I` also works outside Vim mode).

* ANSI palette: output looks the same in every host terminal.

* Inline images hide once scrolled off screen; text printed after an image may sit underneath it.

* Scrollback dump (`Cmd+K` `D`): one file per pane, overwritten on each dump; dumping again rebuilds the tab. Find, selection and copy work there.

* A scrollback dump with no colour is a plain scratch tab: vim mode and block selection apply, and File: Save As… keeps a copy.

* Annotations show a dotted-amber underline that scrolls with the content and survives in scrollback.

* The sticky command header unpins when the view crosses into another command's output or returns to the bottom. Late timestamps also get a warning mark.

* Host accents follow the hostname, so SSH inside the pane changes them.

* Progress gauge: with two or more panes the name pill shows the percent. It clears on the program's state-0 report or when the command finishes.

* A program that has not asked for mouse tracking selects on a plain drag.

* Maximize: the `⛶` button becomes a restore glyph, the rail highlights the active terminal, and switching panes scrolls it into view.

* Collapse: nothing is suspended and no output is lost; clicking anywhere on the strip, not only the `›` chevron at the top, expands it. `Cmd+K` `[` is distinct from `Cmd+[`.

* Printed links: non-loopback links open directly, and OSC 8 hyperlinks (`ls --hyperlink`, modern CLIs) work even when the visible text is not the URL. Paths match `src/x.rs:12:5` and `File "x.py", line 3`.

* Forwarded keys let vim enter visual block, nano search backwards and page down, the shell use XON, and Claude Code background a running command.

Collapse and maximize combine: leaving maximize puts the collapsed strips back. Collapse is not saved with the pane layout.

With two or more panes open, each pane's header shows its live foreground process (`zsh`, `vim`, `node`…); a manual rename overrides that label.

The panel's layout survives restarts: the pane arrangement, each pane's directory and name, and the focused pane are saved per workspace and restored as fresh shells.

* The layout is saved on splits, closes, renames, reorders and at quit. A plain single-shell workspace stores nothing.

* Entering maximize ignores the collapse flags rather than clearing them.

## Ports

The PORTS tab in the bottom panel (palette: "View: Show Ports") lists the loopback ports croft has noticed this session, from terminal output and the shell's processes. A newly announced port also raises a click-only toast in the bottom-right corner.

A port drops off the list when it stops listening. On a remote session, forwarding uses the existing SSH connection; on a local session the only action is to open it.

| Keys | Action |
|------|--------|
| `↑` / `↓` | Move the selection |
| `⏎` | Open the selected port in your browser (forwarding it home first on a remote session) |
| `f` | Forward the selected remote port without opening |
| `c` | Copy the selected port's address |
| `x` | On a forwarded port, stop forwarding it; the row stays. Otherwise dismiss the row, which also stops croft re-detecting that port this session |
| `r` | Request an immediate socket scan |
| Click a port row | Select it; **double-click** opens it in your browser, same as `⏎` |
| Click the toast buttons | `Forward & Open` / `Forward` / `Open` / dismiss, depending on whether the session is remote |

* Ports are found from `http://localhost:PORT` banners and `listening on :PORT` lines, and from a periodic poll of each pane's own processes. Quiet socket scans back off from 3 seconds to at most 30 seconds; terminal activity or pressing `r` restores the 3-second cadence. A port outside them (one a container publishes) is found from terminal output only.

* Remote forwarding opens no second connection. After `x` on a forwarded port you can forward it again.


## Captures

The CAPTURES tab (palette: "View: Show Captures") collects output lines matched by `capture` triggers in `triggers.json`.

With a row selected, `n` (or right-click → "Ask Navigator About This Line", or the palette's "Captures: Ask Navigator About This Line") sends the line, its trigger and the redacted pane rows around it to the Navigator.

When the line carries a `path:line` that resolves to an existing file, that file opens first and the reply lands as a comment box there; otherwise the ask anchors on the active file.

| Keys | Action |
|------|--------|
| `↑` / `↓` | Move the selection |
| `Enter` / click a row | Jump the capturing pane back to that line: the TERMINAL tab activates and the pane scrolls to and selects the line |
| `n` | Ask the Navigator about the selected line (the redacted pane rows around it are included) |
| `x` | Remove the selected entry |
| `c` | Clear the list |
| `Esc` | Focus the editor |

* A `path:line` resolves relative to the pane's directory, then the workspace. With no file open, the ask says so.

## iTerm2 key mappings

`croft setup-iterm2` forwards these `Cmd` chords to croft and moves the conflicting iTerm2 / macOS menu shortcuts to unused alternates. Fully quit iTerm2 (`⌘Q`) and reopen after running it.

| iTerm2 keystroke | What croft does |
|------------------|-----------------|
| `⌘P` | Quick Open |
| `⌘⇧P` | Command Palette |
| `⌘F` | In-editor Find |
| `⌥⌘F` | Find in Files (search the selection or the word under the caret) |
| `⌥⌘↩` | Replace All while the replace row is open |
| `⌘/` | Toggle line comment |
| `⌘.` | Quick Fix (inside a merge conflict, the Accept Current / Incoming / Both picker) |
| `⌥⌘↑` / `⌥⌘↓` | Add a cursor above / below (multi-cursor) |
| `⌘⇧E` / `⌘⇧F` / `⌘⇧S` / `⌘⇧D` / `⌘⇧R` / `⌘⇧X` | Jump to Explorer / Search / Source Control / Run and Debug / Remote / Extensions |
| `⌘⇧L` | Disconnect a remote session |
| `⌘⇧B` | Run the project's build task (auto-detected); iTerm2's View ▸ Show Toolbelt is relocated to `⌃⌘B` |
| `⌘⇧N` | Explorer "New folder" prompt |
| `⌃⇧J` | Maximize the terminal pane |
| `⌥⌘R` | Reveal in Finder: the selected Explorer entry, or the active editor file when the editor is focused (local macOS only) |
| `⌘B` | Toggle the primary side bar |
| `⌘K` | Leader for the `Cmd+K` chords; iTerm2's Edit ▸ Clear Buffer is relocated to `⌥⌘K` |
| `⌘\` | Split the editor |
| `⌘⇧\` | Go to Bracket (jump to the matching bracket) |
| `⌘⌥\` | Select to Bracket |
| `⌘⌥⇧S` / `⌘⌥⇧T` | Convert Indentation to Spaces / Tabs |
| `⌘⌥⇧N` | Trim Final Newlines |
| `⌘⌥⇧J` | Join Lines |
| `⌘⌥⇧U` / `⌘⌥⇧L` | Transform to Uppercase / Lowercase |
| `⌘⌥⇧C` | Copy Relative Path |
| `⌘⌥⇧A` / `⌘⌥⇧D` | Sort Lines Ascending / Descending |
| `⌘⌥⇧W` | Trim Trailing Whitespace |
| `⌘⌥⇧F` | Format Document |
| `⌘K` `F` | Toggle Format on Save |
| `⌘D` | Add Selection to Next Find Match (multi-cursor) |
| `⌘⇧K` | Delete Line |
| `⌥`+click / `⇧⌥`+drag | Add a caret / column (box) selection |
| `⌥⌘←` / `⌥⌘→` | Focus the left / right editor group |
| `⇧⌥⌘` + arrows | Column (box) selection |
| `⌘F12` | Go to Implementations |
| `⌃⇧F12` | Go to Declaration |
| `⌘S` / `⌘C` / `⌘X` / `⌘Z` / `⌘A` | Save / Copy / Cut / Undo / Select All |
| `⌘⇧Z` | Redo |
| `⌘T` / `⌘W` / `⌘]` / `⌘[` | New terminal / close terminal / cycle terminals |

`⌘V` stays on iTerm2's native Paste, and paste works the same over SSH. Without the setup command the `Ctrl`-based chords still work, and you can map `Cmd` chords by hand in iTerm2 → Settings → Profiles → Keys → Key Mappings (e.g. `⌘S` → Send Hex Code `0x13`).

* `⌘K` leads the `Cmd+K` chords (Color Theme, Close to the Right, compare, Close All, Close Saved, Reveal in Explorer View, Move/Copy into New Window).

## Ghostty key mappings

By default Ghostty's own keybinds swallow several croft chords: on macOS (`new_tab`, `goto_tab`, ...) they take `⌘T`, `⌘1`..`⌘9`, and the `Cmd` chords; on Linux they take `Ctrl+Shift+P` / `E` / `F` / `O` / `N` / `Enter` / `J` / `V` (see [LINUX.md](LINUX.md#ghostty-kitty-and-wezterm-default-ctrlshift-binds)). `croft setup-ghostty` adds a managed `keybind` block to your Ghostty config that forwards them via Ghostty's `csi:` action; reload the config (`⌘⇧,` on macOS, `Ctrl+Shift+,` on Linux) or restart Ghostty afterwards.

The config is the last of `config`, `config.ghostty` found in `$XDG_CONFIG_HOME/ghostty` (default `~/.config/ghostty`) and, on macOS, `~/Library/Application Support/com.mitchellh.ghostty`. Only the block between croft's marker comments is rewritten on each run.

* **macOS:** the chord set is identical to the [iTerm2 key mappings](#iterm2-key-mappings) above (`⌘T` / `⌘W` / `⌘[` / `⌘]`, `⌘1`..`⌘9` / `⌘0`, the `⌘F12` family, and user `Cmd` bindings), and `⌘V` stays on Ghostty's native paste. With no Ghostty config, a new `config` is created in `~/Library/Application Support/com.mitchellh.ghostty`.
* **Linux:** opt-in forwards for the colliding `Ctrl+Shift` chords (`P`, `E`, `F`, `O`, `N`, `Enter`, `J`), plus `Ctrl+Alt+V` sending `Ctrl+Shift+V` so Ghostty keeps `Ctrl+Shift+V` for clipboard paste (and keeps `Ctrl+Shift+C` / `T` / `W`). The command lists the Ghostty default actions you give up before asking to confirm. Or leave Ghostty's config untouched and press `Super+Shift+<key>` instead. With no Ghostty config, a new `config` is created in `$XDG_CONFIG_HOME/ghostty`.

## Mouse bindings in `keybindings.json`

Mouse gestures bind in the same array as keys, using a gesture name in `key`
and an optional `when` region:

```jsonc
[
  { "key": "ctrl+click",       "command": "mouse_go_to_definition_at_click" },
  { "key": "alt+click",        "command": "mouse_add_cursor_at_click" },
  { "key": "middle_click",     "command": "search_from_terminal", "when": "terminal" },
  { "key": "alt+wheel_up",     "command": "toggle_word_wrap" }
]
```

**Gestures (six bindable):** `click`, `double_click`, `middle_click`, `right_click`, `wheel_up`, `wheel_down`, each combinable with `ctrl`, `alt`, `shift`. `triple_click` is refused with a warning (see the table below).

**`when` regions:** `editor` (the default when omitted), `terminal`,
`file_tree`, `tab_strip`. The same gesture can mean different things in
different regions.

User bindings resolve *before* the built-in behaviour, so rebinding one takes
it over; a gesture with no binding falls through untouched.

Three commands read the click position and need a mouse binding: `mouse_add_cursor_at_click`, `mouse_go_to_definition_at_click`, and `mouse_open_link_at_click`.

* Run from the palette, they report that they need a mouse binding.

In `tab_strip`, `close_editor`, `close_other_editors`, `close_editors_to_the_right` and `keep_editor` act on the tab under the click. With no binding, a `middle_click` on a tab closes that tab, asking first if it has unsaved edits.

### What croft refuses, and why

A refused row is reported in **OUTPUT · Keybindings** and, on a live reload, summarised in the status bar.

| Refused | Why |
|---|---|
| `cmd+click` / `super+click` | Terminals do not report Cmd/Super with mouse events, so the binding could never fire. Use `ctrl` or `alt`. |
| `triple_click` | Bindings see single and double clicks only (the editor's own triple-click selects a line), so a triple binding would fire on the second click. |
| bare `click` in `editor` or `terminal` | It is how the caret is placed. Bare `click` in `file_tree` or `tab_strip` is allowed. |
| bare `double_click` in `editor` or `terminal` | It is the only way to select a word. A modified double-click (`ctrl+double_click`) is bindable, and bare `double_click` in `file_tree` or `tab_strip` is allowed. |

`mod` means Ctrl for mouse on every platform, unlike keys, where it is Cmd on macOS.

**In terminal panes**, a TUI that has asked for mouse tracking owns the pointer, so user bindings do not fire there; hold `shift` to bypass.

The pane **border** is the exception: a binding there fires however the TUI is tracking.

* On the border, a wheel notch scrolls croft.

`shift` is also part of a gesture's identity: over a tracking TUI a `ctrl+click` binding stays silent, and the row that fires when you hold shift is `ctrl+shift+click`. Bind that spelling for a gesture that works over a full-screen TUI.
