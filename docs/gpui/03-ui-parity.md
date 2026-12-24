# gpui 重构 vs 原始 Tauri2 前端：UI 行为差异与重构进展

> 基准：分支 `oi-io_update-fixd`（Tauri 2 + React 19 + Zustand + xterm.js，前端源码在 `src/`）
> 重构：分支 `gpui`（纯 Rust + GPUI，`crates/edgeterm-gpui`、`crates/edgeterm-core`）
> 说明：表中“基准”列给 `src/...:行号`，“gpui”列给 `crates/edgeterm-gpui/src/...:行号`。状态标记：**已修复**（本轮改动）／**保留**（有意保留的实现差异）／**待办**（仍未移植）。
> 校验方式：`cargo build`、`cargo clippy --workspace --all-targets`（无告警）、`cargo test --workspace`（core 148 项 + gpui 120 项全绿）。本机的 X 会话无法创建 GL 上下文，二进制启动即 abort，基准提交同样如此，因此界面部分以代码比对 + 单测验证，未做运行截图。

---

## 1. 结论摘要

- 菜单、快捷键表与校验、设置项与取值范围、i18n 键、面板停靠模型、布局分割算法、X/ZMODEM、tmux 协议、语义着色、串口/编码表这些“骨架”与基准一致，未发现结构性偏差。
- 真正的行为差异集中在四类：**终端缓冲区语义**（选区、Select All、复制换行、gutter、命令历史、soft-wrap）、**文件管理**（Filer 数据源跟随、离线态、拖放、目录传输、批量删除容错）、**对话框细节**（退出/关闭确认清单、粘贴警告、删除文件语义、认证标题、设置导入语义）、**Sender 交互**（Shift+Enter、Esc 取消、取消不丢稿、颜色名、保存层级记忆）。
- 本轮修复 40 余项（见 §3），并补充了 11 个单元测试覆盖新语义；剩余 12 项记录在 §4，属于“需要新子系统”或“外观级”的差距。

---

## 2. 差异总表

| # | 区域 | 基准 | gpui | 状态 |
|---|---|---|---|---|
| 1 | 终端选区 | 绝对缓冲坐标，跨回滚区，双击选词、三击选行 | 仅可见屏矩形 | **已修复** |
| 2 | Select All / 复制 | 整个缓冲；软换行不插换行 | 仅一屏；每物理行插 `\n` | **已修复** |
| 3 | 行号 / 时间 gutter | 独立一列、绝对行号、行产生时间 | 每行内嵌、可见行序号、渲染时时钟、多一行表头导致点击错位一行 | **已修复** |
| 4 | 命令历史 / 补全来源 | 从缓冲读实际提交行 | 按键镜像，`^U`/Tab 补全后错乱 | **已修复** |
| 5 | 编码解码 | 流式 `TextDecoder` | 每块全量解码，跨块多字节变 U+FFFD | **已修复** |
| 6 | 鼠标 | 程序鼠标上报、中键粘贴、右键先选词、拖选边界自动滚动 | 无上报、无中键、无自动滚动 | **已修复**（右键“先选词”除外，见 §4） |
| 7 | 滚动 | 滚动条 + Shift+PgUp/PgDn 回滚 | 无滚动条，Shift+PgUp 发给远端 | **部分修复**：键盘回滚已修，滚动条待办 |
| 8 | 光标形状 | `setCursor(style)` | 设置项不生效 | **已修复** |
| 9 | 复制快捷键 | 无选区且纯 Ctrl+字母时放给 shell | 被吞 | **已修复** |
| 10 | 补全接受擦除字符 | 跟随 Backspace 配置 | 固定 `\x7f` | **已修复** |
| 11 | 语义 band | 仅在普通缓冲绘制 | 备用屏也绘制 | **已修复** |
| 12 | Clear Buffer | 只清缓冲，保留模式 | 重建 parser，丢括号粘贴/备用屏 | **已修复** |
| 13 | 回滚行数设置 | 立即作用于已开会话 | 仅新会话 | **已修复**（`vt100` 限制见 §4） |
| 14 | 查找 | 逻辑行拼接（软换行连续）、>1000 条可继续导航 | 物理行拼接；导航限 1000 条 | **部分修复**：软换行已修，导航上限待办 |
| 15 | tmux | 禁止字节级传输；窗格关闭确认；断线可重连 | 未禁止；直接 kill；无重连 | **已修复**（窗格内选区/查找/拖拽仍待办） |
| 16 | Filer 数据源 | 跟随活动标签；SSH 断开时离线且绝不回落本地 | `show_local` 粘性，残留旧远端列表，写操作落到本地 | **已修复** |
| 17 | Filer 拖入 | 系统拖放上传/复制 | 无 | **已修复**（拖出仍待办） |
| 18 | 目录上传/下载 | 按条目类型分流 | 只按文件传输，目录直接失败 | **已修复** |
| 19 | 批量删除 | 逐项容错并汇总 | 首个错误即中止 | **已修复** |
| 20 | 新建文件/文件夹 | 行内输入 + 非法名/重名校验；远端也可用 | 对话框、无校验、远端禁用 | **已修复**（校验与远端已修，行内输入保留对话框） |
| 21 | Filer 右键菜单 | 三套菜单（条目/多选/空白），含排序、复制路径/名称 | 单一菜单，缺项 | **已修复** |
| 22 | Filer 条目信息 | 类型·大小·Mode·owner:group；符号链接不显示大小 | 大小+时间 | **已修复** |
| 23 | “Terminal folder” 按钮 | 路径栏第二个按钮 | 缺失 | **已修复** |
| 24 | FtpPane 状态 | connecting/unavailable 状态块 | 一直画双栏 | **已修复** |
| 25 | 新建会话名称 | 为空，回落 host | 预填 “SSH”/“Local Shell”，切协议不变 | **已修复** |
| 26 | 设置导入 | 先确认、逐字段合并 | 无确认、整结构替换（缺字段回默认） | **已修复** |
| 27 | 退出确认 | 会话数量 + 最多 4 条清单 | 一句泛化文案 | **已修复** |
| 28 | 关闭确认 | 四种 hint 组合，本地化 | 英文硬编码 | **已修复** |
| 29 | 粘贴警告 | 标题按行数、行数/字符数、6×120 预览 + “还有 N 行” | 固定标题、整体截断 400 字符 | **已修复** |
| 30 | 删除文件确认 | 按文件/文件夹/链接分标题与后果，位置·路径 | 统一 “Delete Files” | **已修复** |
| 31 | 认证提示 | 标题取 `prompt.name`，字段空名回落 “Response” | 固定 “Authentication” | **已修复** |
| 32 | Host Key 提示 | `ssh-keygen -lf /etc/ssh/...` 提示 | 缺 | **已修复** |
| 33 | Telnet/FTP 密码占位 | 编辑时无 “Ask on connect” | 固定 “Ask on connect” | **已修复** |
| 34 | 破坏性按钮样式 | danger 样式 | accent | **已修复** |
| 35 | 对话框标题 i18n | 全部走 `t()` | 标题裸英文 | **已修复** |
| 36 | Sender 键位 | Enter 发送、Shift+Enter 换行、Esc 取消编辑 | Ctrl+Enter 换行、Esc 无效 | **已修复** |
| 37 | Sender 取消编辑 | 恢复进入编辑前的草稿 | 清空 | **已修复** |
| 38 | Sender 颜色名 | `teal` | `cyan`（旧数据失效，未知色回退 accent） | **已修复** |
| 39 | Sender 保存层级 | 记住上次层级 | 每次回 Global | **已修复**（记忆层级；菜单仍直接保存） |
| 40 | Sender “Send Repeatedly” | 直接用已保存参数 | 每次弹对话框 | **已修复** |
| 41 | 标签条 tooltip | 协议·地址·活动 | 无 | **已修复** |
| 42 | 崩溃页说明 | “界面已停止渲染，会话仍在运行…” | 缺 | **已修复** |
| 43 | 底栏最小高度 | 只有“底栏仅含 Sender”才 120 | Sender 可见即 120 | **已修复** |
| 44 | 应用内更新 | 下载/安装/重启 | 仅打开 Releases | **待办** |
| 45 | 远端文件“打开 + 回写监视” | `remoteEditPath` + `watchRemoteEdit` | 双击=下载到本地目录且不打开 | **待办** |
| 46 | 拖出到系统 | 本地/远端三路（promised/staging） | 无 | **待办** |
| 47 | tmux 窗格 | 每窗格完整终端（选区/复制/查找/滚动/拖拽 resize） | 只读文本 + 点击选中 | **待办** |
| 48 | 面板拖拽插入线 | 3px 插入线 | 只画区域 | **待办** |
| 49 | 文件图标 | material-icon-theme 精确映射 | 6 类字形 | **待办**（外观） |
| 50 | 自绘窗口按钮 | Win/Linux 右上三角 | 原生装饰 | **待办**（平台差异，可接受） |
| 51 | 设置对话框文案 | 无对应面（基准是 Display Settings） | 面板整块未本地化 | **待办** |
| 52 | 查找导航上限 | 不受 1000 条限制 | 高亮与导航共用上限 | **待办** |

---

## 3. 本轮已完成的改动

### 3.1 终端缓冲区（`terminal.rs`、`state.rs`、`ui_terminal.rs`）

- 选区改为**绝对缓冲坐标**（`terminal::Selection = ((usize, u16), (usize, u16))`）：`select_all` 覆盖 scrollback，拖选越过上下边界时按行滚动并继续扩展；单击只落光标、不再造出单格选区。
- 复制走 `selection_text()`：软换行行尾不插换行（`Screen::row_wrapped`），只在真实行末加 `\n`，与 xterm 的 `getSelection()` 一致。
- 命令历史与补全：Enter 时从缓冲读回光标所在**逻辑行**（`cursor_logical_line()`），按输入起点列（`input_anchor`）切出命令；遇到 Tab 补全、方向键、`^U/^W/^A` 等镜像无法跟踪的编辑时置 `input_stale`，本轮不再写错的历史/补全候选。
- gutter：去掉多余表头行（修掉鼠标映射整体偏一行），行号改为**绝对行号**，时间戳改为**行写入时间**（`process()` 后按游标推进打点），备用屏不绘制。
- 光标形状：`cursor_style` 生效（Block/Bar/Underline 分别渲染）。
- 编码：`TerminalView` 持有 `encoding_rs::Decoder` 流式解码，跨块的 GBK/GB18030/Big5 字符不再被替换（新增单测）。
- `clear()` 改为发送 `ECS[H/2J/3J`，保留括号粘贴、应用光标键、备用屏等模式。
- 查找：`build_snapshot` 尊重软换行，`^`/`$` 只在逻辑行首尾成立，跨软换行可匹配。
- 鼠标：实现 SGR 1006 / UTF-8 / 默认三种**鼠标上报**（左中右键、滚轮 64/65、按住拖动），Shift 强制走选区；中键粘贴；拖选边界自动滚动；右键 copyPaste 复制后清空选区（Windows Terminal 语义）。
- Shift+PgUp/PgDn 走回滚而非发给远端；`copy` 绑定为纯 Ctrl+字母且无选区时下沉给 shell（保住 `^C`）。
- 补全接受时按会话 Backspace 配置选择 `\x08`/`\x7f` 擦除。
- 语义 band 与查找 scope 底色只在普通缓冲绘制。
- 修改回滚行数设置立即作用于已开会话（有历史时 `vt100` 不支持热改，见 §4）。

### 3.2 tmux（`tmux.rs`、`state.rs`、`ui_terminal.rs`、`ui_dialogs.rs`）

- tmux 集成激活时不再运行 XMODEM/ZMODEM sentry，三个传输菜单动作给出“请用 SFTP”的提示。
- 关闭窗格前弹确认（文案与基准一致），确认后才 `kill-pane`。
- 工具栏在断线时显示原因 + Reconnect 按钮。

### 3.3 文件管理（`files.rs`、`ui_files.rs`、`core/app.rs`）

- Filer 数据源跟随活动标签：无远端会话时强制回到本地视图并清空两侧选区，避免“显示远端列表却按本地路径删除”。
- SSH 声明支持远端文件但未连接时显示离线提示，不回落到本地目录（基准 issue #71 的语义）。
- 新增系统**拖入**：远端目录 → 上传（按条目类型分流），本地目录 → 复制并给出 “Already in this folder / N of M were already in this folder” 汇总。
- 新增 core `sftp_upload_directory` / `sftp_download_directory`，上传/下载按 `is_dir` 分流，目录不再失败。
- 云端冲突预检按平台折叠大小写。
- 批量删除逐项容错并汇总失败项。
- 新建文件/文件夹：校验空名、`.`/`..`、斜杠、重名；远端也允许 New File。
- 右键菜单拆成条目/空白两类，补齐 Sort by 子菜单、Copy Path(s)、Copy Name(s)、Copy Folder Path、批量文案，并按 busy 禁用。
- 工具栏补 “Terminal folder” 按钮；条目 tooltip 改为 类型 · 大小 · Mode · owner:group；符号链接不显示大小；时间格式 `YYYY/MM/DD HH:MM`。
- 文件会话工作区在未连接时显示 connecting/不可用状态块 + Reconnect，而不是空白双栏。

### 3.4 对话框与设置（`dialogs.rs`、`ui_dialogs.rs`、`actions.rs`、`settings.rs`）

- 新建会话名称恢复为“空 + 占位回落 host”（`default_profile` 不再写死协议名）。
- 设置导入改为**先确认、再按字段合并**（`Settings::merge_import`，深合并对象），未提及的字段保持原值；新增两个单测。
- 退出确认：会话数量 + 最多 4 条 `标题 · 协议` + “… and N more”。
- 关闭确认：四种 hint 走 `tr()`；标题与计数走 `tr_args`。
- 粘贴警告：标题按行数分支，正文给出行数/字符数与“每行独立执行”，预览改为 6 行 × 120 列 + “还有 N 行”。
- 删除文件确认：按文件/文件夹/链接/批量给标题与后果，单条显示 `位置 · 路径`，批量最多列 5 项；`FileItem` 增加 `is_symlink`。
- 认证提示：标题取 `prompt.name`（空则 “Verification Required”），字段空名回落 “Response”，补“仅本次登录”说明。
- Host Key：补 `ssh-keygen -lf /etc/ssh/ssh_host_*_key.pub` 提示（按算法选文件）。
- Telnet 密码占位在编辑时改为“保留已存密码”。
- 对话框标题统一走 `tr()`；破坏性确认使用 danger 按钮（`render_confirm_danger`）。
- 底栏最小高度只在“底栏仅含 Sender”时为 120。

### 3.5 Sender（`sender.rs`、`ui_sender.rs`、`state.rs`、`settings.rs`）

- Enter 发送、**Shift+Enter 换行**、**Esc 取消编辑**（名称框编辑态）。
- 取消编辑恢复进入编辑前的草稿（`SenderDraft`），而不是清空。
- 颜色名恢复 `teal`（仍接受旧数据里的 `cyan`），未知颜色回退字段底色而非 accent。
- 保存层级写入 `settings.sender_save_level` 并在启动时恢复（缺该层级时回落 Global）。
- 右键 “Send Repeatedly” 直接用已保存的间隔/次数启动。

### 3.6 其它

- 标签条 tooltip：`协议 · 地址 · 活动`。
- 崩溃页补“界面已停止渲染，会话仍在运行”的说明。
- `zh-CN.json` 补齐 27 个新键（共 896 条）。

---

## 4. 仍未对齐（待办，按建议顺序）

1. **应用内更新**：基准有 download/install/relaunch；gpui 只有检查 + 打开 Releases。要补齐需要下载、校验、替换二进制、重启的完整流程，属于新子系统。
2. **远端文件打开与回写监视**：`remoteEditPath`/`watchRemoteEdit` 在 core 中没有实现，Filer 双击远端文件目前是下载到本地目录。
3. **拖出到系统**（`startFileDrag`/promised/staging）：GPUI 具备 `external_drag_payload` 能力，但三路策略与暂存下载需要单独设计。
4. **tmux 窗格内的选区/复制/查找/滚动/拖拽 resize**：需要把窗格 view 纳入统一的“活动终端”抽象。
5. **面板拖拽的插入线预览**、**标签条粒子动画/序号**、**material-icon-theme 文件图标**、**自绘窗口按钮**：外观级差异。
6. **查找导航超过 1000 条**：`find_matches` 的 limit 同时约束高亮与导航；需要拆成“高亮截断、导航按需扫描”。
7. **回滚行数热改**：`vt100` 在构造时固定上限，目前有历史时下一次重连生效。
8. **设置（非 Display）对话框**的标签与说明未本地化。
9. **Filer 上传/下载选择器**：仍用文本输入本地路径，未接系统文件选择器（录制目录已经用 `prompt_for_paths`，可复用）。
10. **Open With 的远端支持**、**右键先选词再弹菜单**：小交互，留待后续。

---

## 5. 第二轮对齐（会话面板/标签/菜单 + 设置/传输/串口/FTP）

第二轮由两份只读比对报告驱动（`~/.capy/work/gpui-parity/round2-shell.md`、`round2-settings-core.md`），逐条对照基准源码后落地如下修复；本机仍无法启动 GUI，验证同样靠代码比对 + `cargo build` / `cargo clippy --workspace --all-targets`（零告警）/ `cargo test --workspace`（core 148 + gpui 120 全绿）。

### 5.1 已修复

| 区域 | 差异 | 处理 |
|---|---|---|
| 终端查找 | 导航被高亮上限 1000 条截断 | `find_matches_limited` 只截断高亮，`find_next_match` 按需重扫；列表打满时 `run_find` 重算窗口 |
| 设置导入/导出 | 只识别 gpui 字段名，基准导出的 `bufferFontSize`/`rightClickAction`/`terminalBackground*` 等丢失 | `settings.rs` 增加 `export_value`/`import_value`/`baseline_to_current` 双向映射 |
| 设置生效 | 导入/恢复默认后背景图与启动镜像不同步、已开会话回滚上限不变 | 抽出 `apply_settings_live_change`：刷新背景路径、删除旧副本、写 `save_startup_theme`/`save_startup_compatibility_mode`、逐会话 `set_scrollback_limit` |
| 设置导出命名 | 默认文件名与基准不同 | `EdgeTerm-Settings-YYYY-MM-DD.edgeterm` / `EdgeTerm-Sessions-YYYY-MM-DD.edgeterm`（UTC 日期，空设置报错） |
| 标签编号 | 关闭标签后序号漂移，“所有会话”列表无编号 | `SessionUi.number` 稳定编号 + `select_tab_number`，列表显示编号 |
| 标签右键 | 右键会先激活被点标签；危险项无红色 | 右键不改活动标签，`DuplicateTab(String)`/`SplitTab(String, SplitDir)` 作用于被点标签；`Delete`/`删除` 开头的项显示红色 |
| 文本输入 | 带 Ctrl/Alt 的组合在路径框、过滤框、Sender 字段会触发应用快捷键；无粘贴 | 三处文本焦点吞掉全部组合键，并补 Ctrl/⌘+V 粘贴（单行字段换行折成空格） |
| 快捷键对话框 | 文案未本地化、Clear 在无绑定时可点、缺 Fixed 提示、录制按钮不能取消 | 全部本地化；无绑定置灰；补 `Alt+1–9` / `⌘1–9` 固定提示；点正在录制的行取消录制 |
| Windows 键名 | Meta 显示为 ⌘ | Windows 下显示 `Win`；Reveal CWD 在文件会话不再被禁用 |
| 串口对话框 | 端口列表不刷新 | 打开时重新枚举串口 |
| FTP 列表 | `Response contains an invalid syntax` 直接抛出英文底层错误 | `friendly_remote_error` 映射为基准的“服务器返回旧式或非 UTF-8 目录列表……” |
| 上传/下载 | 文本输入本地路径 | 接系统选择器 `pick_upload_paths`/`pick_download_dir`，`ConfirmReplaceBatch` 带 `dest_dir` |
| 本地文件拖出 | 只能内部拖放 | 本地行接 `on_drag` + `external_drag_payload` 拖出到桌面 |
| Display 背景图 | 文本路径框；替换不降透明度；Cancel 留下新副本；Remove 顺带重置透明度 | 系统文件选择器（校验 png/jpg/jpeg/webp/gif/bmp）；替换时透明度 ≥100 降到 85；Cancel 删除本次复制的副本；Remove 只清图片；应用移除时清理未引用副本 |
| 对话框提示 | Group Name / Delete Session 缺 Enter/Esc 提示行 | 两处补 `Enter … · Esc …` 提示 |
| 对话框输入 | 无粘贴 | 所有表单字段支持 Ctrl/⌘+V（数字字段只留数字） |
| Display 数值输入 | 只有 −/+ 步进，不能键入精确值 | `DisplayNumber` 定义范围/读写，点数字框即进入内联编辑（仅数字，Enter 提交、Esc 取消） |
| Display 字体族 | 只能下拉选（>60 项截断），不能自定义 | 改为自由文本输入框，即时输入并按子串过滤建议，空值=系统默认 |
| About 对话框 | 版本号与三段说明为英文硬编码 | 全部走 `tr()`/`tr_args()` 并补 4 条中文 |
| 停靠拖拽 | 只有落点矩形，无插入线；槽位中点按等分估算 | 渲染期缓存每个槽位真实 bounds（`dock_slot_bounds`），`PanelDropTarget.line` 画 3px 插入线并显示落点位置 |

### 5.2 第二轮收尾（§5.2 清单已全部落地）

| 区域 | 实现 |
|---|---|
| Display 滑块拖动 | 进度条改成可拖拽轨道（`display_slider_bounds` 记录轨道 bounds，按下跳到落点、拖动实时更新，松开结束；数值仍可键入或 −/+ 步进） |
| material 图标 | 从 `material-icon-theme` 生成 533 个 PNG（暗/亮两套变体按主题取用）与 fileNames/fileExtensions/folderNames 映射，`file_icons.rs` 实现 `IconAssets`（嵌入式 AssetSource）并接进 `img()`；解析规则与基准一致（先整名、再最长扩展名、再默认图标） |
| tmux 窗格终端 | 每个窗格自己维护选区：按下拖选、双击选词/三击选行、`copy_on_select`、复制走 `copy_selection` 的 tmux 分支；查找（含高亮、导航、选区范围）走 `run_tmux_find` 作用于活动窗格；窗格分隔条按布局真实几何渲染并支持拖动 `resize-pane -x/-y` |
| 应用内更新 | `updater.rs` 新增 `pick_asset`（按平台挑资产）、`download`（curl 流式下载并轮询进度）、`install`（ELF/PE 直接替换自身，其它类型保留文件提示安装）、`relaunch`；对话框新增下载进度条与 “Download and Install”，状态机含 `Downloading`/`Installing` |
| 远端文件编辑回写 | 新增 `remote_edit.rs`：远端文件下载到 `temp/EdgeTerm/remote-edit/<session>-<pathhash>/<name>` 并用默认程序打开，后台每 600ms 轮询 mtime，变化即 `sftp_upload` 回写并通过 toast 报告（上传中/已保存/失败）；会话关闭时停掉该会话的监视 |
| 远端文件拖出 | 远端行按下时后台下载到 `drag_staging_path`，落地后 `external_drag_payload` 提供本地暂存路径；未完成时不产生 payload |
| 自绘窗口按钮 | 菜单栏空白段作为标题栏拖拽区（双击最大化），非 macOS 平台在右端绘制最小化/最大化/关闭按钮（`window.minimize_window/zoom_window/remove_window`） |

**仍存在的小缺口**（记为后续项）：

1. tmux 窗格滚轮回滚（xterm 有，gpui 窗格视图未接滚轮）与窗格内 “全选”。
2. macOS 上窗口按钮交给系统红绿灯，未画自绘按钮。
3. 更新安装只处理裸二进制；`.deb`/`.msi`/`.AppImage` 只提示文件位置。
4. 远端文件拖出依赖下载在拖动开始前完成，大文件可能来不及。

> 校验：第二轮改动后 `cargo clippy --workspace --all-targets` 零告警，`cargo test --workspace` 全绿（core 148 passed / 2 ignored，gpui 120 passed），`zh-CN.json` 补齐 12 个新键（共 937 条）。
