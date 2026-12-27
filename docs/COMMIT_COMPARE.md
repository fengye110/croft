# COMMITS 图中的提交详情与比较

Source Control 的 COMMITS 图支持查看单个 commit、两个 commit 的比较，以及
单个 commit 与 working tree 的比较，并在 Source Control 面板内进入「历史
详情态」：CHANGES 列出改动的文件，COMMIT 只读显示 message(s)，点击某个文件
才打开该文件的 side-by-side diffview。不再为单个 commit 打开整份补丁标签页，
也不再为两个 commit 的比较或 `Compare with Working Tree` 自动打开整份 diff
标签页。COMMITS 展开时，body 第一行固定显示 `working tree`；点击它回到工作区
视图（可编辑 COMMIT 并提交），Ctrl+点击它与当前选中的 commit 比较（忽略顺序，
working tree 始终在右侧）。

## 固定的 working tree 行（工作区视图）

* COMMITS 标题下方的第一行永远绘制 `● working tree`，位于所有 commit 之前，
  空仓库、加载中、分支过滤后没有匹配 commit、滚动 commit 列表以及提交后都保持
  在固定位置（不随 commit 行滚动）；COMMITS 折叠时与其他 body 行一起隐藏。
  `desired_height` 始终把这一行算进内容高度，滚动条只属于下方 commit 行。
* 点击 working tree 行（或键盘选中它后按 `Enter`）选中该行并回到工作区视图，
  同时退出任何已打开的 commit 详情或取消正在加载的详情：
  * COMMIT 区域恢复为工作区可编辑消息框（`Message` 占位）与 Commit 按钮，
    输入提交信息后点击 ✓ Commit 提交（`git::commit`：有暂存改动时只提交暂存区，
    否则提交所有已跟踪改动；未跟踪文件不被 `-am` 提交）。提交只能通过鼠标点击
    Commit 按钮或其下拉菜单/命令面板的显式动作完成：`Enter` / `Shift`+`Enter` /
    `Alt`+`Enter` 只插入换行，`Ctrl`+`Enter` / `Cmd`+`Enter` 不提交也不推送。
  * 工作区 COMMIT 消息框支持鼠标滚轮：指针在消息框上时上下滚动消息文本本身
    （不移动光标、不修改草稿；滚轮位置保持到下一次编辑或光标移动把光标行拉回
    视口）。指针在 CHANGES 上仍滚动工作区文件列表，在 COMMITS 上滚动提交图。
  * CHANGES 显示当前工作区相对 HEAD 的改动列表（暂存/未暂存/未跟踪/冲突分区、
    stage/unstage/discard 行操作与工作区一致），状态栏恢复
    `Showing working changes`。
* 选中状态：`CommitGraphPanel.selected_working` 与 commit 的 `selected` 互斥；
  点击 working tree 行（或键盘选中它按 `Enter`）回到工作区时该行处于选中状态
  并画选中底色；通过 `Esc` / 关闭按钮退出 commit 详情则保留原选中的 commit 行
  （不强制改选 working tree，`j`/`k` 分支导航仍从该 commit 继续）。进入 COMMITS
  时若没有任何选中行，默认选中 working tree（不再是第一个 commit）；`Home`
  也选中 working tree，`End` 选中最后一个 commit。键盘 `Up`/`Down`、`PageUp`/
  `PageDown`、`Home`/`End` 在虚拟行序列（working tree 为第 0 行、commit 行紧随
  其后）中移动，移动选中后立即像鼠标点击一样更新 CHANGES 与 COMMIT（无需再按
  `Enter`）：选中 commit 立即加载其详情，从最新 commit 按 `Up` 选到 working
  tree 行则立即关闭详情回工作区；选中未变化（边界按键）时不重复加载。
* Ctrl+点击（同时兼容 Cmd/SUPER）跨越 working tree 行与 commit 行时发起
  commit ↔ working tree 比较，无论先选哪一端，结果方向都忽略顺序：**commit 在
  左、working tree 在右**。
  * 选中 commit 后 Ctrl+点击 working tree：以该 commit 为左端、working tree
    为右端，进入与右键 `Compare with Working Tree` 相同的 `WorkingTree` 详情
    （COMMIT 只读显示该 commit 的 message，CHANGES 列出 `git diff <commit>` 的
    差异文件，点击文件打开左 commit 版本、右 working 文件的单文件 diff）。
  * 选中 working tree 后 Ctrl+点击 commit：仍以点击的 commit 为左、working
    tree 为右进入同一详情与状态 `Showing changes <commit 短 hash>..working tree`；
    选中行保持 working tree 不变。
  * 比较成功后比较高亮固定为 commit=基准（anchor 色条）、working tree=对象
    （peer 色条）；成功后选中行不因比较而改变。普通点击 working tree 清掉比较
    对象高亮、保留基准（与普通选择规则一致）。没有选中行时 Ctrl+点击等同普通
    点击；Ctrl+点击当前已选中的 working tree 行不发比较，按普通点击处理。
  * 加载状态同样是 `Loading git diff <commit 短 hash>..working tree…`；比较
    发起时记录 `compare_epoch`、选中端（working tree 或 commit hash）与基准端，
    加载期间移动选择、改变基准或清空图会使回调过期，不进入详情也不写高亮；
    失败时状态栏 `Compare failed: ...` 且不改高亮。

## 单个 commit 详情

* 点击 COMMITS 中的一行，或把键盘焦点移到 COMMITS 后按 `Enter`：选中该行并
  在 Source Control 面板显示它的详情。状态栏显示 `Showing commit <短 hash>`。
* 后台执行 `git::commit_message_with_meta` 一次读取完整 message、提交人
  （`%an`）与提交时间（`%ct`，Unix 秒），以及
  `git show --format= -m --first-parent --name-status -z -M <hash>` /
  `--numstat -z` 读取改动文件列表（根 commit 与 merge commit 均按第一父提交
  显示带入的改动）。提交人与详细时间存入 `CommitDetailMeta`。
* CHANGES 文件行按 `A`/`M`/`D`/`R` 徽章显示新增、修改、删除、重命名，并带
  增删行数；重命名条目保留旧路径 `old_path`。标题显示文件数与总增删统计。
* CHANGES 列表支持两种文件显示方式，工作区与历史详情共用同一选择：
  * **平铺（默认）**：沿用列表原顺序，每个文件一行并带目录路径/后缀（Croft
    Loch 下为文件名 + 灰色目录后缀，其余主题为完整路径）。
  * **tree**：按路径拆成目录层级（目录在前、按名称升序，同目录内文件保持
    原顺序），目录行显示折叠箭头与文件夹图标，文件行缩进并只显示文件名。
    目录可折叠/展开：鼠标点击目录行、列表焦点按 `Enter`（在目录行）或
    `Left` / `Right`（在选中的目录行），折叠只影响该 section 内的同名目录；
    折叠目录时若当前选中项在其子树内，选中改为该目录行；切回平铺时把选中
    的目录折算为该目录下第一个文件，切到 tree 时展开当前选中文件的祖先目录。
  * CHANGES 标题行右侧在 `↑` / `↓` 左侧追加显示方式切换图标，图标表示
    点击后将切换到的目标视图：平铺态显示 tree 图标 `T`（Tree，点击切到
    tree），tree 态显示平铺图标 `F`（Flat，点击切回平铺；hover 提示
    `Switch CHANGES to tree view` / `Switch CHANGES to flat list`）；列表焦点
    按 `T` 同效。侧栏
    标题宽度 12..15 列时保留 `↑` / `↓` 不画切换图标，更窄时三个按钮都不画。
* CHANGES 标题右侧绘制 `↑` / `↓` 切换文件按钮（hover 提示
  `Previous file in CHANGES (F2)` / `Next file in CHANGES (F3)`）；工作区与
  历史详情态都支持从任意焦点按 `F2` / `F3` 打开上一个/下一个 CHANGES 文件，
  不移动键盘焦点，到达首尾保持不动不回绕。顺序随当前显示方式：平铺按
  section 顺序 + 原始行序（详情按 `detail.entries` 原序），tree 按目录树
  完整展开的深度优先顺序（折叠目录不改变 F2/F3 的顺序）。没有 CHANGES
  文件、其他侧栏视图或隐藏侧栏时 F2/F3 不接管；带 Shift/Alt 等修饰键的
  F2/F3 同样不切换。
* diff 标题栏中带 commit 短号的标题（`<文件名> @ <短 hash>`）与编辑器标签栏
  的同一标题：鼠标悬停短号时显示该提交的信息，第一行是提交人与北京时间
  `Author: <author>  Date: YYYY-MM-DD HH:MM:SS (+08:00)`，其后是完整 commit
  消息（发送者和时间不再放在消息末尾）；`working tree`、`/dev/null` 等非
  commit 部分不弹出。
* diff 标题栏中间的 `↔` 可点击（hover 提示 `Swap left and right`）：交换左右
  标题、文本、diff 行号与标签栏标题；再次点击恢复原方向。刷新/外部改写保持
  当前交换方向并读取新内容。交换后两文件对比的双向写回仍按当前左右文件工作；
  非两文件对比的交换态下，hunk revert/overwrite、分组视图等方向敏感操作提示
  先交换回来（`Swap the diff sides back before applying hunk actions` /
  `... grouping by seat`），不会按旧方向改写磁盘或错误应用。
* 点击文件行或聚焦文件列表按 `Enter`：后台执行
  `git show --format= -m --first-parent -M <hash> -- <old_path?> <path>`，
  打开只读 side-by-side diff 标签页，标题左右分别显示
  `<旧文件名?> @ <父提交真实短 hash>` 与 `<文件名> @ <短 hash>`（根提交没有
  父版本，左侧显示 `/dev/null`；重命名同时传旧、新路径，标题只显示文件名，
  避免深层路径把 commit 号挤出可见宽度）。重复打开同一文件复用已有标签页；
  标签为静态 `DiffSource::Static`。
* 已删除文件、新增文件同样用该路径打开对应版本的 diff。

## 与 working tree 比较（Compare with Working Tree / Ctrl+点击）

* 右键 commit 行 → **Compare with Working Tree**，或按上文用 Ctrl+点击跨越
  commit 行与固定 working tree 行（顺序忽略，working tree 固定为右端）。
* 后台通过 `git::commit_message_with_meta`（同时读取提交人与提交时间）与该
  commit 的 `git::changes_against_working_tree`
  （`git diff --name-status -z -M <commit>` / `--numstat -z`）读取 message、
  元信息与差异文件列表；包含已暂存与未暂存的已跟踪文件修改，未跟踪文件不
  参与比较。
* 成功后进入与两 commit 比较相同布局的历史详情态：COMMIT 只读显示该 commit
  的 message，CHANGES 列出差异文件（A/M/D/R 徽章与增删统计），状态栏显示
  `Showing changes <短 hash>..working tree`。不打开整份 `git diff` 标签页。
  右键菜单动作不改变当前选中行，也不改变比较基准或比较对象的高亮；Ctrl+点击
  比较则按上文设置 commit=基准、working tree=对象的比较高亮（仅在成功后）。
* 无差异时仍进入详情，CHANGES 为空；git 失败在状态栏显示
  `Compare failed: ...`，错误全文同时写入 Git 输出日志，不改动既有详情或
  标签页。
* 点击 CHANGES 中的文件打开该文件与 working tree 的单文件 side-by-side diff：
  * 左栏是该 commit 中的版本（新增路径在该 commit 中不存在时按 0 字节处理），
    右栏是 working 目录中的真实文件（working 中被删除时按 0 字节处理）；
    重命名时左侧用旧路径、右侧用新路径。
  * 标题左右分别为 `<旧文件名?> @ <短 hash>` 与 `<文件名> @ working tree`；
    标签为 `<路径> @ <短 hash>..working tree`，重复打开同一文件复用标签。
  * 视图记录 `DiffSource::WorkingCompare { left_text, root }` 与显式
    `working_compare` 来源（左 `DiffSideSource::Git`、右
    `DiffSideSource::File`），标题栏的 `◧` / `◨` 图标仍可用。
  * 右侧是真实的 working 文件，可编辑：在 diff 右栏点击行后按 `Enter` 打开该
    working 文件到普通可编辑文本标签，保存后 `WorkingCompare` 视图随磁盘刷新；
    在 diff 中按 `R` / `Alt`+`Right` 或点击缝隙 `→`（Revert hunk）把左侧 hunk
    写回 right 文件，写回可由 `u` / `Ctrl`+`U` 撤销重做。
  * 左侧有、右侧没有（working 文件缺失，甚至父目录也不存在）时，Revert hunk
    会先在 `root` 下递归创建缺失的父目录与 0 字节文件，再应用反向 patch 写入
    左侧内容；路径安全校验拒绝符号链接与非普通文件，写后复检。
  * 任一侧无法按当前编码解码为文本（二进制/非 UTF-8）时，退回
    `git::diff_against_working_tree_entry` 生成的原始单文件 patch 只读展示，
    标题与显式 `working_compare` 来源仍保留。
* 加载状态为 `Loading git diff <短 hash>..working tree…`，属于详情请求：退出
  详情、离开 Source Control 或切换仓库会使旧回调过期，不再进入详情或打开
  标签页，并把状态恢复为 `Showing working changes`。

## 比较两个 commit

* **按提交时间排序**：后台读取两端提交的提交时间（`%ct`），较早的放左侧、
  较新的放右侧，与用户点击/选择的顺序无关；提交时间相同时保留调用方给出的
  顺序。比较详情的 COMMIT 两条 message、状态栏 `Showing changes <左>..<右>`
  与单文件 diff 标题/标签栏都按此老→新方向显示；比较基准（anchor）与对象
  （peer）高亮仍保留用户点击时选定的角色。

### 右键选择两个 commit（方式 a）

* **Select for Compare**：把该 commit 设为比较基准（anchor）并高亮，清掉旧
  peer。不改变当前选中行，不打开详情或标签页；状态栏提示
  `Selected <短 hash> for compare`。
* **Unselect for Compare**：右键当前比较基准时显示（替代 Select for Compare）。
  清除比较基准与比较对象高亮，不改变选中、不打开或切换标签页；状态栏提示
  `Unselected <短 hash> for compare`。之后右键该 commit 恢复显示
  `Select for Compare`。
* **Compare with Selected (<基准短 hash>)**：仅当已有基准，且右键的 commit 不是
  基准时显示。后台读取两端 message 与
  `git diff --name-status/--numstat -z -M <基准> <右键>` 的改动文件，成功后进入
  **比较详情态**：
  * COMMIT 只读显示两条 message，每条前带各自短 hash 标签、两条之间空一行；
    标题右侧显示 `<左短 hash>..<右短 hash>`。两 commit 比较没有单一提交人/
    时间，COMMIT 标题区域不显示 `CommitDetailMeta`。
  * CHANGES 列出两 commit 之间的差异文件；点击文件打开左右标题分别为
    `<旧文件名?> @ <左短 hash>` 与 `<文件名> @ <右短 hash>` 的单文件只读 diff
    （`git diff -M <left> <right> -- <old_path?> <path>`）。
  * 状态栏显示 `Showing changes <左短>..<右短>`；不自动打开整对 diff 标签。
  * 成功进入详情后把右键 commit 设为 peer 高亮，基准保持不变，两个 commit
    同时高亮，基准可继续用于下一次比较。
* 只有比较详情成功加载后才更新高亮；失败时状态栏显示 `Compare failed: ...`，
  不修改基准与 peer 状态；被后续 git view 请求取代的请求不改动状态。
* 加载期间用户移动选中行、重新选择比较基准、Unselect for Compare 或清空图后，
  该请求已经过期：回调被丢弃，不进入比较详情、不写回 anchor/peer；后台
  `set_rows` 刷新本身不会使请求过期。

### Ctrl+点击（方式 b）

* 普通点击（或键盘 `Enter`）一个 commit：选中它并进入它的单 commit 详情。
* **Ctrl+点击**（同时兼容 Cmd/SUPER）另一个 commit：以当前选中为左、点击行为
  右发起比较，进入比较详情；选中行保持主高亮，不改变选中、不打开点击行的
  补丁或整对 diff 标签。成功后点击行加次级高亮（peer），当前选中行成为 anchor。
* 没有选中行时 Ctrl+点击等同普通点击（进入该 commit 详情）。
* Ctrl+点击当前已经选中的同一行不发比较，按普通点击处理。

## 历史详情态的界面与操作

详情态与工作区保持相同的布局动作，除了数据来源不同、没有写操作：

* **只读 COMMIT 消息框**
  * 完整显示 message（比较时带短 hash 标签与空行分隔），不显示文本光标，
    不接受输入、粘贴、Backspace 或 Enter；普通字符不写入工作区提交草稿。
  * 默认高度按消息行数展开，不再封顶在 `MESSAGE_MAX_ROWS`（6 行），并在
    空间允许时为分隔线、CHANGES 标题与至少一行文件留出空间；上下、PageUp/PageDown、
    Home/End 以及只读消息框上的鼠标滚轮可滚动超长 message，滚动位置在首尾
    clamp，不越界（滚轮在 CHANGES 区域仍滚动详情文件列表，互不干扰）。鼠标悬浮在
    只读消息框上会显示完整消息的 tips（所有行，不因框高或滚动截断；超长时可
    在弹层内滚动查看）。
  * 标题右侧始终显示当前短标识与 `✕` 关闭按钮（点击 `✕` 退出详情）。
  * 单 commit 与 Compare with Working Tree 详情展开时，COMMIT 标题区域显示
    提交人与详细北京时间 `YYYY-MM-DD HH:MM:SS (+08:00)`（UTC+8，与
    `croft update` 格式一致）：宽侧栏同排显示 `COMMIT <作者> <时间> <短 hash> ✕`；
    默认窄侧栏标题行显示作者（过长截断并加 `…`）、完整时间换到紧邻标题的
    下一行；折叠时隐藏作者与详细时间，保持标题贴底且 CHANGES 紧接标题。
  * 点击 COMMIT 标题或非 Message 焦点按 `B`（与工作区一致：Message 焦点不
    切换）折叠/展开只读消息框，复用工作区的 `commit_collapsed` 状态；折叠后
    Message Tab stop 离开循环，由 `settle_keys` 修正当前 stop。
  * 拖拽消息框下方的分隔条调整只读消息框内容行数（1..=当前布局可用最大行数，
    可超过旧的 6 行上限，充分利用下方空间）。详情使用独立的 `detail_message_rows`，
    不改工作区提交框高度；未拖拽时按 message 行数自适应展开（受相同可用空间
    上限约束）。面板空间充足时为分隔线、CHANGES 标题和至少一行文件保留空间，
    较矮时依次收缩。工作区提交框拖动分隔条的上限同样改为布局可用空间（自动
    增长仍最多 6 行）。
* **只读 CHANGES 文件列表**
  * 外观与工作区列表一致（图标、徽章、选中/悬停底色、滚动条），不提供
    stage/unstage/discard 动作或行操作图标；与工作区共用 CHANGES 的平铺 /
    tree 显示方式、标题行 `T`/`F` 切换图标与列表焦点 `T` 键。tree 下目录行
    可点击或按 `Enter` 折叠/展开；选中目录时 `Left`/`Right` 折叠/展开该目录，
    文件行上仍折叠/展开整个 CHANGES 区域；切换详情保留目录折叠状态与显示方式。
  * 点击标题或 `Left`/`Right` 折叠/展开（焦点在文件列表且未选中目录）。
    折叠后只保留标题、文件数与总增删统计，标题贴底停在 COMMITS 上方（与工作区
    折叠 section 一致）；文件行隐藏、`entry_at_y` 不命中、滚动与滚动条拖动忽略、
    `Enter` 不打开文件。展开后恢复顶部标题，选中行滚入视口。
  * 上下移动选择、滚动条拖动、`Enter`/点击打开对应文件的只读 diffview。
  * Tab 顺序：只读消息区（未折叠）→ CHANGES 文件列表（非空）→ COMMITS。
* **COMMITS 图**：`Up`/`Down`、`PageUp`/`PageDown`、`Home`/`End` 移动选中后
  立即像鼠标点击一样更新 CHANGES 与 COMMIT（选中 commit 立即打开详情，选中
  `working tree` 行立即关闭详情回工作区，无需再按 `Enter`）；`Enter` 仍可打开
  当前选中 commit 详情，`Left`/`Right` 折叠/展开图（原行为）；顶部固定的
  `working tree` 行始终可见，Ctrl+点击它或选中 commit 时按 commit 左/
  working tree 右发起比较。顶部拖拽分隔条仍调整 COMMITS 高度；详情拖拽消息框
  分隔条只移动 CHANGES，不移动 COMMITS。
* **j/k 分支导航**：选中 commit 后按 `j`（较旧的父提交）或 `k`（较新的子提交）
  沿图谱分支跳转：单候选直接跳转，merge/分叉节点打开分支选择弹窗（`Enter`
  或点击“确认跳转”确认）。跳转（含弹窗确认跳转）后立即像鼠标点击 commit 行
  一样加载目标提交详情，加载完成即更新 CHANGES 与 COMMIT，无需再按 `Enter`；
  目标提交在 COMMITS 可见区垂直居中，键盘焦点保持在 COMMITS。按 `j` 时若父提交
  落在当前加载窗口（默认 400 条，分支过滤会恢复默认窗口）之外，会自动翻倍扩图
  并在刷新后继续跳转（上限 6400 条）；没有候选、`Esc` 取消、点击“取消”或点击
  弹窗外部关闭时不跳转，也不打开或改变新详情（原选中与已有详情保持不变）。
  COMMITS 右键菜单的 “Show Only This Commit's Branch” 只按当前页面上画出
  的分支线解析并过滤分支（所见即所得，不在当前图上的分支不参与）：列出分支
  tip 在当前图中且其第一父链经过该提交的分支，merge 提交还包含合入侧父提交
  所在线对应的源分支；被当前分支过滤隐藏了行上徽标、但 tip 仍作为合入侧线
  顶端画在当前图中的分支，以及 tip 已前进/重写时能从引入侧线的 merge 标题
  识别出的源分支也按这条线参与（与主线共享节点而没有独立线的隐藏分支不
  参与，合入侧线补全不越过该 merge 的共同祖先，共享祖先不会恢复被过滤的
  分支）；Show Remote Branches 未选中时远端分支不参与，也不自动打开远端
  显示。点击后只显示这些图上分支，当前选中的提交继续保持选中并居中显示。在 Filter Branches 弹层或 COMMITS Settings 中修改分支过滤/显示选项
  时，原选中提交若仍在过滤后的图中也会继续选中并居中；若已不属于所选分支
  历史，则选中回到 COMMITS 图开头第一条提交。开启 `Only follow the first
  parent of commits` 时按所选分支第一父链判断提交是否仍会进入新图，仅经
  merge 第二父可达的提交视为已被过滤，不会无谓扩图。
  在编辑器 COMMITS 标签页选中提交后，点击左侧 CHANGES 文件打开该提交的
  diff 时，COMMITS 标签页让位、图切回侧栏较小可见区，刚选中的提交继续保持
  选中并重新居中，不会因视口变小而滚出可见区。
  COMMITS 图的分支连线也支持右键菜单：右键落在分支竖向连线（节点行或字符
  回退模式的连线行，以及分叉/合流字符）时，在提交菜单末尾追加
  “Show Only This Branch (branch)”，按这条连线对应的单个分支过滤（同一
  节点有本地和远端同名分支时本地分支优先；远端分支仅在 Show Remote Branches
  已选中时可用，未选中时提示 No branch）。通过 Filter Branches 弹层、COMMITS
  Settings 显示选项或各类 “Show Only” 动作过滤分支时，过滤重排后仍可见的
  分支线都保持各自过滤前的颜色；恢复全部分支（Show All）、进入范围视图或切换
  仓库时清除颜色固定。右键提交摘要文字区仍只显示原有提交菜单（其
  “Show Only This Commit's Branch” 同样按当前图上的分支线解析）。
* **退出详情**
  * `Esc` 在 Source Control 中先退出详情回到工作区（CHANGES 恢复工作区
    entries、COMMIT 恢复可编辑提交框和 Commit 按钮）；再按 `Esc` 才切回
    Explorer。
  * 点击 COMMIT 标题右侧 `✕`、离开 Source Control 视图、切换仓库同样退出
    详情，并把状态栏从 `Showing commit ...` / `Loading ...` 恢复为
    `Showing working changes`（原本不在详情上下文中时不动状态栏）。
  * 进行中的详情加载、Compare with Selected / Compare with Working Tree 的
    比较加载（`Loading git diff <左>..<右>…` / `Loading git diff <短 hash>..working tree…`）
    与详情内单文件 diff 加载都带 `detail_request` 令牌；退出详情、离开视图、
    切换仓库（含多仓库下点击 REPOSITORIES 切换活动仓库）都会使它过期，旧回调
    不会把详情、旧文件 diff 或旧整份 diff 标签弹回，状态恢复为
    `Showing working changes`。
* **只读保护**：详情态禁用 `Cmd`/`Ctrl+A`（全选工作区改动）、`Cmd`/`Ctrl+S`
  （暂存选中），不接受输入（含 Enter）与粘贴；提交本来就没有键盘快捷键
  （Enter 在工作区消息框只换行，Ctrl/Cmd+Enter 不提交），工作区写操作不可触发。
  后台 `set_status` 仍更新工作区 `entries` 与状态，但不覆盖详情，退出详情后
  恢复显示最新工作区。
* **退出详情后的恢复**：`commit_collapsed` 与工作区共享；`detail_changes_collapsed`、
  `detail_message_rows`、`detail_selected`、`detail_scroll`、`detail_message_scroll`
  在退出详情时重置。详情之间切换保留 CHANGES 折叠与拖拽高度，重置选择/滚动。

## 高亮状态

* `selected` / `selected_working` 保持原有主选中样式（两者互斥）；基准
  （anchor）与比较对象（peer）使用次级高亮：不同底色 + 左侧 `▎` 色条
  （card/surfaces 与 boxed 主题均区分，色条颜色不同）。working tree 行也可作为
  比较端：`set_compare_working_tree(commit)` 固定 commit=anchor、working tree=
  peer。
* commit 端高亮按 commit hash 保存，`set_rows` 刷新时按 hash 重新定位，某个
  commit 不在新图中就清掉对应 commit 端高亮；working tree 行与指向它的选中/
  比较端（`selected_working` / `compare_*_working`）刷新后保持；`clear()` 与
  切换仓库清空选中、基准和 peer；`clear_compare()`（Unselect for Compare）
  清除基准与 peer 但保留选中行并递增比较版本；普通点击或键盘移动只清 peer、
  保留 anchor；Select for Compare 可以覆盖 anchor 并清掉旧 peer。

## 涉及文件

* `src/git/changes.rs`：`ChangeEntry.old_path`、`ChangeKind::CommittedAdded/`
  `CommittedModified/CommittedDeleted/CommittedRenamed`、`parse_name_status_z`、
  `commit_changes`、`changes_between_commits`、`changes_against_working_tree`。
* `src/git/diffs.rs`：`show_commit_entry_diff`、`diff_entry_between`、
  `diff_against_working_tree_entry`（均传 `--literal-pathspecs`，路径中的
  `:`/`*` 等按字面 pathspec）；`diff_text` 支持前置 `--literal-pathspecs` 全局
  选项，同时保留 `--no-color --no-ext-diff`。
* `src/git.rs`：导出新函数；`show_commit` 仅在 `#[cfg(test)]` 下导出（旧补丁标签
  测试用）。
* `src/widgets/source_control.rs`：`detail`、`detail_selected`、`detail_scroll`、
  `detail_changes_collapsed`、`detail_message_scroll`、`detail_message_rows`、
  `max_message_rows`（当前布局可拖到的最大内容行数）、`detail_close_area`、
  `detail_request` 字段。
* `src/widgets/source_control/detail.rs`：详情类型 `CommitDetail` /
  `CommitDetailMode`（`Single` / `Compare` / `WorkingTree`）/
  `CommitDetailMessage` / `CommitDetailMeta`（提交人 + Unix 时间戳，两 commit
  比较为 `None`）、message 行拆分、`detail_message_hover_text`（完整消息悬浮
  全文）、选择/滚动/请求令牌与重置逻辑。
* `src/widgets/source_control/render.rs`：`render_commit_detail`（只读消息框、
  分隔条、COMMIT/CHANGES 折叠标题贴底、文件行与滚动条）。
* `src/widgets/source_control/change_list.rs`、`key_stops.rs`、`clicks.rs`、
  `message.rs`：详情分支的列表命中、Tab stops、折叠、点击与无文本光标。
* `src/app/scm.rs`：`open_commit_detail`、`open_commit_diff_between`、
  `open_commit_diff_against_working_tree`（含 `WorkingCompareContext` 与
  `open_commit_diff_against_working_tree_inner`）、`compare_commit_with_working_tree`、
  `commit_detail_working_compare`、`load_working_tree_file_diff`、
  `open_commit_detail_entry`、`revert_working_compare_hunk_at_row`、
  `close_commit_detail`、`leave_commit_detail`、`focus_commit_graph`、详情键盘
  处理、`commit_graph_navigate`/`sync_commit_detail_to_selection`（j/k 与
  方向键导航立即同步详情）、只读快捷键保护、Esc 退出与维护比较高亮。
* `src/app/mouse_input.rs`：COMMIT 行点击进入详情、固定 working tree 行点击回
  工作区/Ctrl+点击比较（双向顺序）、关闭按钮点击、Ctrl/Super 比较手势、分隔条
  拖拽入口沿用 `SplitterDrag::ScmMessage`；`source_control_message_hint_at`
  在历史详情只读消息框上提供完整消息悬浮 tips，`clear_ui_tooltip` 在详情
  切换/退出时收起旧提示。
* `src/app/explorer.rs`：COMMITS 在持有按键时加载完成后默认选中 working tree 行。
* `src/app/workbench.rs`：离开 Source Control 清详情；`ScmMessage` 拖拽在详情
  态写 `detail_message_rows`，工作区写 `message_rows`。
* `src/app/key_input.rs`、`src/app/frame.rs`：详情态不当作文本输入；屏幕阅读器
  详情播报（commit details / changed files）与固定 working tree 行播报。
* `src/widgets/commit_graph.rs`：固定 `working tree` 行的绘制/命中/高度/滚动
  区域、`selected_working`、`compare_peer_working`、
  `select_working_tree`、`set_compare_working_tree`、虚拟行键盘移动、hash 刷新
  恢复、双高亮绘制与清理规则、`clear_compare()`，以及 `compare_epoch` 版本号
  （选择、基准、高亮或清空变化时递增，供异步比较回调判断请求是否过期）。
* `src/widgets/diff.rs`、`src/app/diff_merge.rs`：`DiffSource::WorkingCompare`
  （commit 版本 ↔ working 文件）、`GitDiffKind::AgainstCommit`（保留的兼容
  重建路径）与 `GitDiffKind::BetweenCommits`（兼容重建路径）。
* `docs/commit_detail_pty_test.py`、`docs/commit_compare_pty_test.py`、
  `docs/commit_compare_working_tree_pty_test.py`、
  `docs/commit_graph_working_tree_pty_test.py`、
  `docs/diff_compare_working_pty_test.py`、`docs/source_control_resize_pty_test.py`、
  `docs/scm_changes_nav_diff_swap_pty_test.py`、
  `docs/commit_detail_message_pty_test.py`：真实 PTY 回归脚本。
* `src/widgets/diff.rs`、`src/widgets/editor/diff_view.rs`、
  `src/widgets/editor/tabs.rs`、`src/app/diff_merge.rs`、`src/app/mouse_input.rs`、
  `src/app/key_input.rs`、`src/app/scm.rs`：CHANGES 标题箭头/F2/F3 步进、
  diff `↔` 交换（`DiffData::swap_sides`、`swap_diff_sides`、`rebuild_diff_view`
  按交换方向重建、交换后写回保护）、全量提交元数据 `DiffCommitInfo` 与标题栏/
  标签栏短号悬停 tips、两 commit 比较按提交时间排序。

## 边界与风险

* 未跟踪文件不包含在 `git diff` / 提交详情中；暂存与未暂存的跟踪修改包含在
  Compare with Working Tree 的 CHANGES 与单文件 diff 中。点击固定 working tree
  行回到的是工作区视图，其 CHANGES 保留工作区列表的暂存/未暂存/未跟踪分区及
  stage/unstage/discard 行操作（与 `git status` 一致）；工作区 COMMIT 提交沿用
  `git::commit` 规则。
* working tree 行不随 commit 列表滚动，也不提供右键 commit 菜单；它与 commit
  的比较只通过 Ctrl/Cmd+点击或右键 commit 的 Compare with Working Tree 触发。
* 极矮的 COMMITS 区域若只能容纳表头 + 一行，仍显示 working tree 行而隐藏 commit
  行；折叠时整行隐藏。
* Compare with Working Tree 的单文件 diff 以 working 文件作为右栏：保存该文件
  后视图自动刷新；右侧缺失/父目录缺失由 Revert hunk 递归创建；非 UTF-8 或
  二进制文件退回 git 原始单文件 patch 只读展示（此时不提供 hunk 写回）。
* merge commit 的详情按第一父提交的差异显示，与旧 `git show -m --first-parent`
  一致。
* 大 diff 的渲染沿用现有 diff 的 deadline/coarse 处理；详情数据在
  `spawn_git_view` 后台线程读取，新的 git view 请求替代尚未落地的旧请求；通过
  `detail_request` / `compare_epoch` / selected / anchor 校验使过期回调丢弃。
* 文件路径来自 git 输出，可能包含 `:`、`*`、空格等；单文件 diff 显式使用
  `--literal-pathspecs`，不会把路径当成 pathspec magic。
* 不同终端对 Ctrl+点击的捕获不同；终端上报 SUPER 时也能识别 Cmd+点击，否则
  使用右键菜单。
* 详情仅存在于 Source Control 面板；离开视图会退出详情，再次进入回到工作区。
* 右键菜单是 `MenuLook::Panel`，动态的 `Compare with Selected ({})` 必须在构造
  菜单项时先取翻译模板再把 `{}` 替换成基准短 hash。

## 回归方式

1. `cargo build --bin croft`
2. 真实 PTY 功能验证（最新二进制、真实鼠标/键盘事件）：
   * `python3 docs/commit_detail_pty_test.py`
   * `python3 docs/commit_compare_pty_test.py`
   * `python3 docs/commit_compare_working_tree_pty_test.py`
   * `python3 docs/commit_graph_working_tree_pty_test.py`
   * `python3 docs/diff_compare_working_pty_test.py`
   * `python3 docs/source_control_resize_pty_test.py`
   * `python3 docs/commit_graph_jk_nav_pty_test.py`
   * `python3 docs/commit_graph_find_pty_test.py`
   * `python3 docs/scm_changes_nav_diff_swap_pty_test.py`
   * `python3 docs/commit_detail_message_pty_test.py`
   * `python3 docs/source_control_commit_wheel_pty_test.py`
   * `python3 docs/source_control_commit_mouse_only_pty_test.py`
3. 真实 PTY 通过后再运行定向单元/集成测试：
   * `cargo test widgets::commit_graph::tests`
   * `cargo test git::tests::commit_detail`
   * `cargo test git::tests::changes_against_working_tree_match_git`
   * `cargo test git::tests::diff_against_commit_and_between_commits_match_git`
   * `cargo test widgets::source_control::tests::commit_detail`
   * `cargo test app::tests::scm::working_tree`
   * `cargo test app::tests::scm::commit_compare`
   * `cargo test app::tests::scm::compare_with_working_tree`
   * `cargo test app::tests::scm::commit_detail`
   * `cargo test app::tests::scm::source_control_f2_f3`
   * `cargo test app::tests::scm::source_control_f3_on_conflicted`
   * `cargo test app::tests::scm::commit_graph_jk_navigation_opens_commit_detail_immediately`
   * `cargo test app::tests::scm::commit_graph_branch_confirm_opens_target_detail_and_cancel_keeps_detail`
   * `cargo test app::tests::scm::commit_graph_arrow_navigation_opens_commit_detail_immediately`
   * `cargo test app::tests::scm::commit_detail_message_box_hover_shows_full_message_and_clears_on_close`
   * `cargo test app::tests::scm::keyboard_up_to_working_tree_closes_commit_detail`
   * `cargo test app::tests::scm::source_control_resizes_message_box_and_commits_by_dragging_split_grips`
   * `cargo test widgets::source_control::tests::detail_message_hover_text_returns_full_messages_without_clipping`
   * `cargo test widgets::source_control::tests::commit_detail_compare_messages_scroll_and_clamp`
   * `cargo test widgets::diff::tests::commit_hover_tip_formats_message_author_and_beijing_time`
   * `cargo test app::tests::scm::commit_compare_orders_by_commit_time`
   * `cargo test app::tests::diff_merge`
   * `cargo test widgets::diff::tests::swap_sides`
   * `cargo test widgets::editor::tests::diff_header_swap`
   * `cargo test widgets::editor::tests::tab_strip_commit_hover`
   * `cargo test widgets::source_control::tests::changes_header_arrows`
   * `cargo test widgets::source_control::tests::workspace_message_mouse_wheel_scrolls_clamps_and_resumes_caret_follow`
   * `cargo test widgets::source_control::tests::detail_message_wheel_entry_ignores_workspace_scroll_helper`
   * `cargo test app::tests::scm::source_control_mouse_wheel_routes_message_and_changes`
   * `cargo test app::tests::scm::source_control_mouse_wheel_in_commit_detail_scrolls_message_and_changes`
   * `cargo test app::tests::scm::commit_box_editing_multiline_home_end_caret_and_mouse_only_commit`
   * `cargo test app::tests::scm::enter_shortcuts_do_not_commit_and_commit_feedback_is_one_line`
   * `cargo test git::recorded_calls`
   * `cargo test --manifest-path vendor/crossterm/Cargo.toml --lib`（xterm modifyOtherKeys 等终端输入解析）
4. `cargo fmt --check`（本次新增/修改的代码已按 rustfmt 对齐；仓库既有文件
   与当前 rustfmt 版本的格式差异属于基线，不在本次改动范围）
5. `cargo clippy --all-targets`（当前环境有既有基线告警，不在本次改动范围；
   检查输出中本次新增/修改文件是否有新告警）
6. `python3 -m unittest discover -s scripts/tests`

已知基线：`app::tests::scm::copy_permalink_links_selection_head_remote_and_refuses_unpushed_or_empty`
在带 `SSH_CONNECTION` 的环境中会失败，与本次改动无关；
`app::tests::popups::every_painter_in_the_overlay_pass_is_a_listed_popup_or_opens_beside_its_owner`
因工作区既有的 `render_commit_filter_popup` / `render_commit_branch_popup` 未加入白名单而失败（属于工作区既有未完成的 commit 图改动，不在本次范围）。
