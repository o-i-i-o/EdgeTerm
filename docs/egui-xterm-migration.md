# EdgeTerm 迁移到原生 Rust（egui + egui_xterm）分析与重构方案

> 目标：去掉 WebView / React / xterm.js / Tauri 运行时，保留并复用现有 Rust 会话核心，用 `eframe + egui + egui_xterm` 实现纯原生桌面前端。
>
> 结论：**可行，且后端已经为此做好了大部分准备**。核心工作量不在终端协议，而在 UI 重写、少量 `egui_xterm` 能力补齐（gutter / 语义高亮 / 自动建议 / 行时间戳）以及平台集成（拖出、更新器、窗口行为）。

---

## 1. 现状评估

### 1.1 代码规模与分层

| 层 | 位置 | 规模（约） | 说明 |
|---|---|---:|---|
| 会话核心 | `src-tauri/src/session/` | 10.3k LOC | local PTY、SSH/SFTP（含 jump/MFA/旧设备兼容）、Telnet、FTP、串口、录制、编码、cwd、ZMODEM/XMODEM 文件命令 |
| 领域/存储/文件 | `model.rs`、`store.rs`、`ssh_config.rs`、`fs_local.rs`、`transfer_*.rs`、`remote_edit.rs`、`local_scope.rs`、`fonts.rs` | 5.3k LOC | 已基本不依赖窗口 |
| Tauri 命令层 | `commands/*.rs` | 1.8k LOC | 大多是 `#[tauri::command]` + `State` 的薄封装 |
| Tauri 外壳/平台 | `lib.rs`、`host.rs`、`window_state.rs`、`drag_out.rs`、`file_promise.rs`、`graphics_compat.rs`、`nvidia_quirk.rs` | 2.4k LOC | 唯一真正绑定 Tauri 的部分 |
| 前端 | `src/**/*.ts(x)` | ~35k LOC | React 19 + zustand + xterm.js 6 + xterm addons + zmodem.js + 自研 tmux/查找/语义高亮/gutter/suggestion |

### 1.2 最关键的优势

1. **会话核心已经通过 trait 与前端解耦**
   - `session::EventSink`：`output(id, &[u8])`、`state(id, state, message)`、`auth_prompt(&AuthPrompt) -> bool`
   - `session::ProgressSink`：传输进度
   - `host.rs` 是唯一把这些回调转成 Tauri 事件的地方（`session:output` / `session:state` / `session:auth-prompt`）。
2. **命令层没有业务逻辑**
   - 会话打开/关闭、SFTP/FTP/本地文件、传输、远程编辑、串口枚举等都在无 UI 类型参与的模块里；`commands` 只是参数解包和错误序列化。
3. **状态与密钥已由 Rust 持久化**
   - `store.rs` 已管理 profiles、分组、命令历史、保存的命令、导入导出、加密凭据、部分设置。
   - 只有界面偏好（主题、字体、布局、快捷键等）还在 WebView 的 `localStorage`（`edgeterm.*` 约 27 个 key）。
4. **`SessionInfo.encoding` 已经暴露**
   - 输出/输入转码所需的编码标签可以直接随会话信息拿到，不需要额外探测。
5. **egui_xterm 0.3.0 已覆盖终端引擎的大部分基础能力**
   - VT500 解析、排版/缩放、选区/剪贴板、IME、括号粘贴、鼠标协议、Kitty 键盘协议、Sixel/Kitty 图形、搜索（正则/大小写/全词）、OSC 52、OSC 133 shell integration、超链接、`OSC 9;4` 进度、桌面通知等。

### 1.3 需要移除的 Tauri 耦合清单

| 位置 | 耦合内容 | 迁移后 |
|---|---|---|
| `host.rs` | `EventSink`/`ProgressSink` → Tauri `emit` / `Channel` | 新增原生 `HostBridge`（见 §3.2） |
| `commands/*.rs` | `#[tauri::command]`、`tauri::State`、IPC 参数/错误序列化 | 抽成 `AppService` 普通 async/fn 方法；旧 Tauri 壳保留薄包装 |
| `lib.rs` | 窗口创建、DWM cloak、Windows/Linux 自定义标题栏、原生菜单、拖放、退出事件、单实例、启动主题 | eframe `ViewportBuilder` + `egui` 菜单/标题栏 + 平台模块 |
| `window_state.rs` | 窗口几何保存/恢复（含 DWM 工作区适配） | 复用纯计算逻辑，读写端改为 eframe/winit |
| `drag_out.rs` / `file_promise.rs` | 基于 Tauri/WebView 窗口句柄的文件拖出、macOS 文件承诺 | 实现 `DragOut` trait，平台代码复用 `drag`/`objc2`/`windows-sys` |
| `updater` / `single-instance` / `opener` / `dialog` / `process` 插件 | 前端 JS 调用 | 分别换 `rfd`、`opener`、`single-instance`、自研/`self_update` |
| `graphics_compat.rs` / `nvidia_quirk.rs` | 针对 WebView/GPU 进程的规避 | 删除（由 eframe 渲染器策略替代） |
| 前端平台逻辑 | `clipboard-win`、WebView2 剪贴板拒绝兜底 | 原生剪贴板（`arboard` / egui），逻辑简化 |

---

## 2. 目标架构

### 2.1 总体结构

```
┌─────────────────────────────────────────────────────────────┐
│ edgeterm-gui (eframe/egui, 主线程)                          │
│  ├─ AppShell：窗口/菜单/快捷键/主题/字体/i18n/设置          │
│  ├─ Workspace：TabStrip / PaneTree / DockPanels             │
│  ├─ TerminalView：TerminalRuntime + SessionInput + 装饰层   │
│  ├─ Panels：Filer / Sender / Session / FTP / Tmux           │
│  ├─ Dialogs：Session / Auth / HostKey / Paste / Update ...  │
│  └─ Platform：updater / drag-out / single-instance / notify │
└───────────────▲───────────────────────────┬─────────────────┘
      UiEvent  │ (channel)                 │ 直接调用 AppService
               │                           ▼
┌───────────────┴─────────────────────────────────────────────┐
│ edgeterm-core (无 UI 依赖)                                  │
│  AppService ── Store / SessionManager / Fs / Transfer       │
│  session/*：local、ssh、telnet、ftp、serial、recording ...   │
│  HostBridge 接口：EventSink / ProgressSink                   │
│  SettingsStore（新，替代 localStorage）                     │
└───────────────▲─────────────────────────────────────────────┘
               │ 可选保留一个过渡期
┌───────────────┴─────────────────────────────────────────────┐
│ edgeterm-tauri（旧壳，Phase 0–3 保留，可随时删除）          │
│  commands 薄包装 + TauriHost(EventSink)                     │
└─────────────────────────────────────────────────────────────┘

可选：edgeterm-protocols（纯 Rust、无 UI 依赖）
  zmodem / xmodem 状态机、tmux control-mode 协议与布局解析
```

### 2.2 Cargo workspace 拆分

建议布局（`src-tauri/patches/russh` 保留不动）：

```
Cargo.toml                         # [workspace]
crates/
  edgeterm-core/                   # 现 src-tauri 中 model/store/session/fs/transfer...
    src/lib.rs
    src/session/...
    src/store.rs
    src/service.rs                 # 新增 AppService 门面
    src/settings.rs                # 新增 SettingsStore
  edgeterm-protocols/              # 可选，纯协议/纯算法
    src/zmodem.rs
    src/xmodem.rs
    src/tmux/{protocol,client,layout}.rs
  edgeterm-gui/                    # 新原生桌面前端
    src/main.rs
    src/app.rs
    src/terminal/{input,config,decor,gutter,suggest,find}.rs
    src/panels/{filer,sender,sessions,ftp,tmux}.rs
    src/dialogs/...
    src/platform/{drag_out,file_promise,updater,single_instance,window_state}.rs
    src/i18n/...
  edgeterm-tauri/                  # 过渡期旧壳（旧 src-tauri）
src-tauri/patches/russh/           # russsh 补丁保留
```

依赖方向必须是单向的：

- `edgeterm-core` 不依赖 `tauri`、`egui`、`eframe`、`winit`；只依赖 tokio、portable-pty、russh、serialport、encoding_rs、fontdb、ring、notify 等。
- `edgeterm-gui` 依赖 `edgeterm-core`、`egui`、`eframe`、`egui_xterm`、`rfd`、`arboard`、`opener` 等。
- `edgeterm-tauri` 只依赖 `edgeterm-core`，不再包含业务实现。

`edgeterm-core` 的 `Cargo.toml` 里把 `Serialize/Deserialize` 留给跨边界 DTO（profile、文件项、进度等）即可；`tauri` 和 `tauri-build` 从核心依赖中彻底移除。

### 2.3 版本约束（重要）

`egui_xterm 0.3.0` 基于 **`egui 0.37`**。因此：

- 首选 `eframe = "0.37"` / `egui = "0.37"`，不要直接上最新的 `0.38`，否则会引入两份 egui 或编译不通过。
- 统一在 workspace 根锁定 `egui`/`eframe`/`egui_xterm` 版本，CI 加 `cargo tree -d` 检查重复 egui。
- `egui_xterm` 启用默认特性即可；`pty` 特性不需要（PTY 由 `session/local.rs` 管理），可关闭。剪贴板使用 `native-clipboard` 特性（`arboard`）或自行接 egui 剪贴板，需二选一并固定行为。

### 2.4 运行时模型

- 主线程：eframe 事件循环，拥有全部 `TerminalRuntime`、UI 状态、`egui::Context`。
- 后台：一个多线程 `tokio::runtime::Runtime` 放在 `App` 里；`AppService` 的 async 方法用 `runtime.spawn` 执行，结果通过 channel 回 UI（或在 UI 里用 `poll_promise`/自建 `Promise<T>`）。
- 会话输出线程（PTY reader / SSH task / 串口线程）不直接碰 UI，只调用 `EventSink`。
- **所有**跨线程 → UI 的通知（输出、状态、认证提示、传输进度、后台任务完成）都通过有界队列/channel，并调用 `ctx.request_repaint()`。

> 注意：租户代码中 `session::spawn_detached` 已能在“当前无 tokio runtime 时回退到内置 runtime”。原生壳应显式提供 `tokio::runtime::Handle`，避免多个回退 runtime。

---

## 3. 终端层设计（核心）

### 3.1 字节流管线

```
会话核心（原始编码字节）
   │  EventSink::output
   ▼
RawQueue（有界、背压、可唤醒重绘）
   │
   ├─► ProtocolMux（ZMODEM/XMODEM 检测；tmux 控制会话走独立通道）
   │        │ 传输激活：交给协议任务，终端暂停接收
   ▼ 文本模式
encoding_rs IncrementalDecoder（按 SessionInfo.encoding）
   │  UTF-8 字节
   ▼
SessionInput::poll_read  ──►  egui_xterm TerminalRuntime
                                   │  write_bytes（键盘/粘贴/鼠标/响应）
                                   ▼
                            SessionManager::write_text（按会话编码转回）
```

要点：

1. **输出必须增量解码为 UTF-8**
   - xterm.js 和 `egui_xterm` 都只接受 UTF-8。
   - 用 `encoding_rs::Decoder::new_without_bom_handling(label)`（或 `encoding_rs::Encoding::for_label`）按会话编码增量解码，保留跨 `poll_read` 的多字节残片。
   - UTF-8 会话也走同一个解码器，保证逻辑统一；不要按 chunk 单独 `decode`。
2. **输入由核心重新编码**
   - `TerminalInput::write_bytes` 收到的是 UTF-8 文本（按键、粘贴、鼠标/终端响应均为 ASCII 或 UTF-8）。
   - 先 `std::str::from_utf8`，再调用 `SessionManager::write_text(id, text)`，由核心用会话编码编码后写入 PTY/SSH/FTP/串口。
   - `write_text` 内部是 `try_send`，队列满返回 retry 错误：UI 侧保留一个小的待发输入队列，下一帧重试，**不要在 UI 线程阻塞或丢键**。
3. **二进制写路径**
   - ZMODEM/XMODEM 的应答、tmux `-CC` 的命令输入等必须走 `SessionManager::write_confirmed`/原始字节通道，不能过 `write_text` 转码。
4. **终端自动响应**
   - `Terminal` 对 DSR/DA/OSC 查询的响应在 `drain_outgoing()`；可见时 `TerminalRuntime::show` 会处理，隐藏时的手动泵需要显式 drain 并通过 `input.write_bytes` 发回。

### 3.2 事件桥接（`HostBridge`）

在 `edgeterm-gui` 增加一个替代 `TauriHost` 的实现：

```rust
pub struct HostBridge {
    ctx: egui::Context,
    ui_tx: crossbeam_channel::Sender<UiEvent>,
    // 每个会话一个输出队列，或 UiEvent::Output(id, Bytes)
}

pub struct OutputQueue {
    buf: Mutex<VecDeque<u8>>,
    ready: Condvar,
    closed: AtomicBool,
    ctx: egui::Context,
}
```

- `EventSink::output`：把字节追加到该会话的 `OutputQueue`。
  - 队列设上限（例如 4–8 MiB）；满时在调用线程阻塞等待（输出线程被背压，SSH/PTY 自然限流），避免 UI 卡死时内存无限增长。
  - 关闭会话/退出应用时置 `closed` 并 `notify_all`，防止关闭流程卡住。
  - 推送后调用 `ctx.request_repaint()`。
- `EventSink::state`：发送 `UiEvent::SessionState { id, state, message }`，由 UI 更新标签/激活状态/显示关闭提示。
- `EventSink::auth_prompt`：发送 `UiEvent::AuthPrompt(prompt)`；若 channel 已断开返回 `false`。
- `ProgressSink`：发送到传输进度 channel，UI 按 transfer id 聚合。
- 不是每个 chunk 都发一个 UI 事件；输出走共享环形/字节队列，按帧批量取，减少消息开销。

### 3.3 `SessionInput` 草图

```rust
pub struct SessionInput {
    id: String,
    service: Arc<AppService>,
    raw: Arc<OutputQueue>,
    decoder: encoding_rs::Decoder,
    pending_utf8: VecDeque<u8>,
    closed: bool,
    pending_input: VecDeque<u8>,
}

impl TerminalInput for SessionInput {
    fn poll_read(&mut self, buf: &mut [u8]) -> Result<usize, TerminalIoError> {
        // 1. 先吐出上次解码的剩余 UTF-8
        // 2. 从 raw 取一批原始字节（不阻塞）
        // 3. decoder.decode_to_utf8(raw, &mut out, false)
        // 4. 拷贝到 buf；多余留在 pending_utf8
        // 5. raw 为空且会话已结束时 Err(TerminalIoError::Closed)，否则 Ok(0)
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), TerminalIoError> {
        let text = std::str::from_utf8(bytes)
            .map_err(|e| TerminalIoError::Message(e.to_string()))?;
        self.pending_input.extend(bytes);
        self.flush_pending_input(); // 调 service.write_text；busy 时留到下一帧
        Ok(())
    }

    fn resize(&mut self, size: TerminalSize) -> Result<(), TerminalIoError> {
        self.service.send_resize(&self.id, size.cols, size.rows)
            .map_err(|e| TerminalIoError::Message(e.to_string()))
    }

    fn is_closed(&self) -> bool { self.closed }
}
```

`poll_read` 返回 `Ok(0)` 表示暂时无数据；`TerminalRuntime` 的 `idle_poll_interval_ms` 可设为 `0`，因为 `OutputQueue` 在写入时会 `request_repaint`。

### 3.4 隐藏标签页的持续解析

`TerminalRuntime::show` 同时负责“取输入 + 推进终端 + 渲染”。隐藏的 tab 如果完全不再调用 `show`，输出队列会积压并最终背压住会话。方案：

- 每个打开的终端都保留一个 `TerminalRuntime`。
- 可见 tab / pane 调用 `runtime.show(ui)`。
- 隐藏 tab 每帧执行一次轻量“headless pump”：
  - `runtime.input_mut().poll_read(&mut buf)` → `runtime.terminal_mut().advance_with_time(&buf, now)`；
  - `terminal_mut().drain_outgoing()` 写回 `input_mut().write_bytes(...)`；
  - 不渲染、不改变尺寸（切回可见时 `show` 会按新区域 fit/resize）。
- 需要验证 `TerminalRuntime` 内部缓存能被直接 `terminal_mut().advance` 正确失效；如果其内部 damage/缓存不刷新，给 `egui_xterm` 加一个 `advance_hidden(dt)` 方法（我们本来就要维护一个最小 vendor patch，见 §5.1）。

这样切换标签页不会丢输出、不会重放整个 scrollback，隐藏会话也不会被背压阻塞。

### 3.5 生命周期与重连

- `open_session` 成功返回后创建 `TerminalView`，把 `SessionInfo.encoding` 传给 `SessionInput`。
- 关闭/错误状态：由 `UiEvent::SessionState` 更新 tab 状态；如需显示 `[session closed] Press Enter to reconnect`，在终端末尾写入提示（或叠加提示条），并在该终端消费 Enter 后触发重新打开同一 profile。
- 关闭确认、Quit 确认、退出前统一 `close_session` 并等待串口 owner thread join（沿用核心现有语义）。
- 窗口关闭由 eframe 的 `ViewportCommand::Close` / close request 处理，先跑确认逻辑，再退出并 flush `window_state`。

### 3.6 `TerminalConfig` 与现有终端设置映射

| 现有设置 | egui_xterm 对应 |
|---|---|
| 字体大小 / 终端字体族 | `TerminalConfig::font_size`、`zoom_factor`；字体通过 `egui::FontDefinitions` 注册（见 §5.6） |
| 回滚行数 | `scrollback_limit` |
| 光标样式/闪烁 | `cursor_shape`、`cursor_blink`、`enable_blink` |
| 复制/中断行为 | `copy_on_ctrl_c_when_selected`、`copy_behavior` |
| 视觉/响铃 | `visual_bell_duration_ms`、`visual_bell_color`、`visual_bell_opacity`（`TerminalEvent::Bell` 可再接触发系统提示） |
| OSC 52 程序剪贴板 | `osc52_write_enabled`、`osc52_read_policy` + 处理 `TerminalEvent::ClipboardWrite` / `ClipboardReadPrompt` |
| 进度指示 | `show_progress_bar`（`TerminalEvent::Progress`） |
| 超链接 | 默认 hyperlinks 特性，`hyperlink_require_ctrl` |
| 复制粘贴/括号粘贴 | 内置；多行粘贴警告见 §5.5 |
| Shell integration | 默认 `shell-integration` 特性（OSC 133，可用于 suggestion/prompt 判定） |
| 图片/Sixel/Kitty | 默认特性支持 |
| 主题 | 将 `themes.ts` 中每个主题映射为 `egui_xterm::Theme`/`ColorScheme`（含 selection、cursor、ANSI 16 色与扩展色）；UI 部分映射为 `egui::Visuals` |

---

## 4. 功能映射与缺口

### 4.1 界面与交互

| 模块 | 现有实现 | 原生方案 | 工作量/备注 |
|---|---|---|---|
| 窗口与标题栏 | `lib.rs`：Windows/Linux 去原生装饰、自绘标题栏；macOS overlay；DWM 阴影/cloak | eframe `ViewportBuilder`（尺寸、最小尺寸、装饰、透明、主题背景）+ `ViewportCommand::{Minimize,Maximize,Close,StartDrag}`；保留原生装饰可减少平台代码 | 中；需处理 Windows 工作区/多显示器 |
| 菜单栏 | `MenuBar.tsx`（915 LOC）：原生菜单（`install_menu`）+ 页内菜单、子菜单悬停、勾选项 | `egui::TopBottomPanel::top` + `MenuBar`/`menu_button`；macOS 可选 `muda` 原生菜单 | 中 |
| 快捷键 | `shortcuts.ts`（579 LOC）+ `ShortcutsDialog` | egui `Modifiers`/`Key`、`consume_shortcut`；自定义快捷键表仍存设置；冲突检测逻辑移植 | 中 |
| 标签页/分屏 | `TabStrip.tsx`、`Workspace.tsx`、`layout.ts`、zustand 状态 | 自研 Rust `PaneTree`（或 `egui_tiles`）；每个 pane 有 tab 列表；拖拽标签/分割线 `Splitter` | 中高；建议先移植纯布局算法并写单测 |
| 面板停靠 | `PanelDocks.tsx`、`panelDock.ts`：left/right/bottom、可拖放 | 自研 `DockLayout`（`SidePanel`/`TopBottomPanel` + 持久化顺序）；面板较少，不建议直接上复杂 docking 库 | 中 |
| 会话对话框 | `SessionDialog.tsx`（1491 LOC）、`SshConfigImportDialog` | `egui::Modal` + 表单状态结构；分组下拉、文件选择（rfd async）、SSH config 预览/导入 | 高；纯表单重写，逐字段对照 |
| 认证提示 | `AuthPromptDialog.tsx` | `egui::Modal`，字段/密码/一次性验证码；调用 `answer_auth_prompt` | 低 |
| 主机密钥 | `HostKeyDialog` | Modal，调用 `accept_host_key` | 低 |
| 粘贴警告/剪贴板写入/关闭确认/退出确认 | 各 Dialog | Modal + 统一模态栈；逻辑移植 | 低中 |
| 快捷键/字体大小/更新对话框 | `ShortcutsDialog`、`FontSizeDialog`、`UpdateDialog` | egui Window/Modal；字体大小实时预览 | 低中 |
| 搜索 | `SearchOverlay` + `terminalFind.ts`（665 LOC） | 内置 `open_search`/`search_bar_mut`；其 `SearchQuery` 已支持 regex/case/whole-word。若需“只在选区查找”等行为，用 `Terminal::search_matches_in_range` 自绘覆盖层 | 低中 |
| 会话/设置/数据导入导出 | `store.ts`、`api.ts`、后端命令 | 沿用核心导入导出；UI 设置改 `SettingsStore`（§5.7） | 中 |
| i18n | `i18n.ts` + `zh-CN.ts`（717 键） | 从 TS 提取为 JSON/TOML/Rust 表；`t(key, args)`；`UiLanguage` 设置 | 低（工具化） |
| 主题/背景图/透明度 | `themes.ts`、CSS 变量、`BackgroundImage` | Rust 主题结构 + `egui::Visuals`；背景图用 `egui_extras` 图片加载；透明度/适配模式用 painter 绘制 | 中 |
| 字体管理 | `fonts.ts` + 后端 `fonts.rs`（fontdb/ttf-parser） | 用 fontdb 枚举；把所选字体/符号回退字体加载进 egui；CJK 回退链需显式配置 | 中高 |
| 图标 | material-icon-theme + codicons（SVG/字体） | 方案 A：打包常用 PNG/SVG（`egui_extras` + resvg）；方案 B：用 `egui` 矢量/内置符号重画关键图标 | 中 |
| 通知/铃铛 | 当前主要视觉 | `notify-rust` 桌面通知 + 视觉铃；处理 `TerminalEvent::Notification` | 低 |

### 4.2 面板

| 面板 | 现有 | 原生方案 | 备注 |
|---|---|---|---|
| SessionPanel | 会话 profile/分组/最近会话树 | `egui::ScrollArea` + 分组折叠 + 右键菜单；双击打开 | 复用 `AppService` profiles/groups |
| SenderPanel | `SenderPanel.tsx` + `senderSchedule.ts` | 保存命令列表、分页、行结束符、定时发送；定时器走 tokio 或 UI tick | 低中；纯逻辑可移植并测试 |
| FilerPanel | `FilerPanel.tsx`（2104 LOC）+ `fileSelection.ts`、`filerActivity.ts`、`dataTransfer.ts` | 双栏本地/SFTP/FTP 文件表；`egui_extras::TableBuilder` 或 `ScrollArea::show_rows` 虚拟化；右键菜单、排序、拖拽、传输队列、远程编辑 | **高**；建议拆模块重写，纯函数（排序/选择/路径/传输状态）移 Rust 并保留测试 |
| FtpPane | `FtpPane.tsx`（856 LOC） | FTP 会话的快捷连接/站点管理；沿用 FTP 核心 | 中 |
| TmuxWorkspace | `TmuxWorkspace.tsx` + `tmux*.ts` | 见 §5.4 | 高 |

### 4.3 终端高级功能

| 功能 | 现有实现 | egui_xterm 现状 | 方案 |
|---|---|---|---|
| 行号/时间戳 gutter | `terminal.ts` 的 DOM gutter + 每行元数据 | 无内置 | 左侧预留边距自绘；行号可由 `total_lines`/`scrollback_len` 算出；时间戳需行级元数据（§5.1） |
| 语义高亮（日志级别/IP/时间戳等） | `semanticColors.ts`、`serialxHighlight.ts`，直接改 xterm buffer 的 cell 属性 | 无逐格装饰扩展点 | vendor 补丁加 `CellDecorator`；或先做有限覆盖层（§5.1） |
| Fish 风格命令建议 | `terminal.ts` + `CommandSuggestion`，读当前输入行 + 历史 | 无内置 | 覆盖层 + 输入拦截，基于 shell integration/当前行与历史（§5.2） |
| 活动指示/AI 活动 | `terminalActivity.ts` | 可在输出入口自行判定 | 在 `HostBridge` 输出分派处打点，维护 tab 活动状态 |
| ZMODEM/XMODEM | `zmodem.ts`/`xmodem.ts` + 后端文件命令 | 无内置 | 协议层移植到 Rust，位于解码之前（§5.3） |
| tmux `-CC` | `tmux.ts`/`tmuxClient.ts`/`tmuxProtocol.ts` | 无内置 | 移植控制模式与布局树，每个 tmux pane 一个 `TerminalRuntime`（§5.4） |
| 文件拖出/文件承诺 | `drag_out.rs`、`file_promise.rs` | 无内置 | 平台模块，复用现有 drag/objc2/windows-sys 代码（§5.5） |
| 剪贴板策略 | `osc52.ts`、`ClipboardWriteDialog`、WebView2 兜底 | OSC 52 策略/事件已有 | 设置映射 + 事件弹窗；原生剪贴板替换 WebView 兜底 |
| 多行粘贴确认 | `PasteWarningDialog` | 内置粘贴流程 | 设置开启时在 `show` 前消费 `Event::Paste`，确认后用 `Terminal::format_paste` 发送 |
| IME | `imePatch.ts` + xterm | 内置 IME 支持 | 直接用；测试 CJK 组合输入与候选窗位置 |
| WebGL/渲染兼容 | `terminal.ts` WebGL 加载/恢复、`graphics_compat.rs` | egui 渲染器 | eframe 选择 glow/wgpu（§5.8） |
| 终端图形 | xterm 图片能力有限 | Sixel/Kitty graphics 内置 | 默认特性开启，额外增强 |

---

## 5. 关键缺口详细设计

### 5.1 Gutter、时间戳与语义高亮

**问题**：`egui_xterm` 目前没有“按绝对行/列注入渲染样式”的公开接口，也没有行创建时间元数据。现有 TS 通过 DOM gutter + 直接改 xterm 私有 cell 数据实现。

**推荐方案：维护一个最小 vendor 补丁（可上游化）**

在 `egui_xterm_core` / renderer 增加两个很窄的钩子：

1. 行元数据；
2. 逐 cell 样式覆盖。

```rust
// 示意 API（不要直接照抄到实现，需按实际 renderer 结构接入）
pub struct LineMeta {
    pub created_at: Option<f64>, // 由 host 传入的时钟
    pub wrapped: bool,
}

pub trait CellDecorator: Send {
    /// 返回 None 表示保持终端自身样式（SGR/主题）。
    fn decorate(&mut self, abs_line: usize, col: u16, cell: &CellSnapshot)
        -> Option<CellStyleOverride>;
}
```

- `Terminal::advance_with_time` 已经接收时间参数，可在行首次产生/换行时记录时间；`TerminalEvent` 增加 `LineAdded { abs_line }`（或直接提供 `line_meta(abs_line)`）。
- renderer 解析完一个 cell 的 SGR 样式后调用 decorator；只对“程序未显式设置样式”的 cell 应用语义色（对应现有 `PAINTED` 标记语义），选区高亮/光标绘制仍在其上。
- gutter 不需要改核心：在 `TerminalRuntime::show` 外包一个横向布局，左侧预留固定宽度，用 `ui.painter()` 按 `visible_lines`、行号偏移和 `LineMeta.created_at` 绘制；滚动时随 `display_offset` 同步。

**落地顺序**：

- Phase 1/2：先做行号 gutter（只依赖 `total_lines`/`scrollback_len`/`display_offset`）与基础时间戳近似（UI 侧观察 `total_lines` 增长并按帧时间记录，处理 trim）。
- Phase 3：vendor 补丁接入精确行时间、重排/滚回稳定性和语义 cell 装饰；把 `semanticColors.ts`/`serialxHighlight.ts` 的规则移植到 `edgeterm-gui/src/terminal/semantic.rs`，缓存按行文本 + damage epoch 失效，只处理可见行以保证性能。
- 备选兜底（不接受 vendor 补丁时）：语义背景带 + 覆盖文字均用 egui painter 在终端上重绘，但这会与选区/光标/字体度量耦合，体验和正确性都更差，**不作为首选**。

### 5.2 命令建议（Fish 风格）

- 数据源：当前输入行（优先使用 OSC 133 shell integration 的 prompt 区间；没有时从光标所在行/滚动行提取）、`commandHistory`（含 host 过滤）、后端 `suggest` 命令逻辑。
- 显示：在当前光标位置后用 `ui.painter()` 画半透明 ghost 文本（或用 `Area` 跟随光标），不写入终端 buffer，避免污染复制/回滚。
- 交互：
  - `→` / `End` 接受整条；`Tab` 接受或进入历史列表；`Esc` 关闭；`↑/↓` 在建议列表移动。
  - 在 `runtime.show(ui)` **之前**检查 `ui.input_mut()`，仅当建议激活且焦点在终端时消费对应按键并发送接受后的文本；其他按键交给 runtime 并关闭/重算建议。
  - 仅在主屏、非传输中、非 alt screen、输入行为空/匹配历史前缀时显示；避免干扰 vim/htop 等全屏程序。
- 现有 `suggestions` 设置、`sender` 历史逻辑保持一致。

### 5.3 ZMODEM / XMODEM

- 位置：必须在 **UTF-8 解码之前** 的原始字节流上处理，因为协议帧是二进制，不能经过 `encoding_rs`。
- 结构：
  - `ProtocolMux`（在 `SessionInput` 取原始字节前的一层）：检测 ZMODEM 起始头/触发 XMODEM 手动发送或接收；未激活时把字节交给解码器。
  - 激活后，原始字节转发给协议任务；终端收到一条状态提示并暂停喂文本；协议任务通过 `SessionManager::write_confirmed`（或等价二进制写接口）发送数据，本地文件通过用户选定路径直接读写。
  - 传输结束/取消后清空状态机、恢复解码器，并在终端输出提示。
- 实现方式：
  1. 先评估 crates.io 上维护良好的纯 Rust ZMODEM/XMODEM 实现，确认与现有设备/服务器兼容（特别是 ZMODEM 的自动协商、重传、8K/32K 块、取消序列）。
  2. 若行为不满足，按 `src/zmodem.ts`（487 LOC）与 `src/xmodem.ts`（842 LOC）逐状态移植到 `edgeterm-protocols`；现有测试（`zmodem`/`xmodem` 相关）迁移为 Rust 单元测试，状态机保持纯函数、无 IO 依赖。
- 文件选择：`rfd` 选择发送文件/保存目录；保留现有路径安全校验（`local_scope.rs`/`transfer_access.rs` 中可复用的部分）。

### 5.4 tmux `-CC` 控制模式

现有实现是自研协议层，不依赖 React/xterm 的 DOM，只依赖：
- 输出解析（`TmuxStream` / 控制模式 `%begin`/`%end`/`%window-*`/`%layout-change` 等）；
- `capture-pane -e -p` 重建 pane 屏幕与模式；
- `window_layout`/`visible_layout` 解析成树；
- 每个 tmux pane 一个终端控制器，向 tmux 发送 `send-keys`/`resize-pane` 等命令。

迁移方案：

1. 将 `tmuxProtocol.ts`、`tmuxClient.ts`、`TmuxSession` 纯逻辑移植到 `edgeterm-protocols::tmux`，保留现有测试向量（`tmux.integration.test.ts` 等中的布局/转义用例）。
2. `TmuxSession` 由 `edgeterm-core` 的 `AppService` 持有一个被锁定的基础会话（隐藏的 `TerminalRuntime` 或 raw 流），通过 `SessionManager` 的二进制/原始写接口发送命令。
3. 每个 tmux pane 单独创建 `TerminalRuntime`（无需 PTY，用一个只接受合成字节的 `TerminalInput` 即可，例如 `RingBufferInput`/自定义 `RestoreInput`），用现有 `restoreTmuxPane` 逻辑喂入 `capture-pane` 结果与模式恢复序列。
4. `TmuxWorkspace` 用 egui 自行绘制布局分隔线、拖拽分隔线发送 `resize-pane`、窗口 tab 工具栏、新建/关闭 pane 确认框。
5. 终端尺寸：沿用当前做法，用 pane 的权威 grid 尺寸作为 `Terminal` 尺寸，容器变化按可见区域换算成 window size 再 `resize-window`；不要直接把容器像素尺寸当成远端 PTY 尺寸。

风险：tmux 交互细节多（切换 window/zoom/布局变更时的状态同步、scrollback、鼠标模式）。建议 Phase 3 单独排期，先保证只读查看和基本输入，再补全窗口/缩放/关闭 pane。

### 5.5 拖出、文件承诺与剪贴板

- **文件拖入/拖放上传**：egui `ctx.input(|i| i.raw.dropped_files)` + `hovered_files` 已覆盖窗口文件拖入；面板内的拖拽排序用 egui DnD 或指针状态实现。
- **拖出到文件管理器**：
  - 现有 `drag_out.rs` 使用 `drag` crate、Windows COM `IDataObject`、macOS `NSDraggingSession`，`file_promise.rs` 处理 macOS file promise。
  - 新壳通过 eframe/winit 获取 `raw_window_handle`（Windows HWND / macOS NSView / Linux X11 Window），或把现有平台代码改为接收 raw handle；在 Filer 的 pointer drag 达到阈值时调用 `start_drag`。
  - Wayland 对拖出的支持受合成器限制，需要保留降级：保存到临时目录并调用“打开所在文件夹”，或明确提示不可用。
  - 这部分平台细节多且易回归，建议 **Phase 4 处理**；Phase 2/3 的 Filer 先支持下载/上传/打开/复制，不阻塞主流程。
- **OSC 52 / 程序剪贴板**：
  - 设置 `programClipboard`（allow/prompt/deny）映射到 `osc52_write_enabled` 与 `TerminalEvent::ClipboardWrite` / `ClipboardReadPrompt`。
  - “prompt” 模式把写开关关掉，收到事件后弹 `ClipboardWriteDialog`，用户确认后 `ctx.copy_text`/`arboard` 写入。
  - 原生剪贴板直接读 `arboard`/egui，不再需要 WebView2 拒绝后的兜底命令；但 `ClipboardWriteDialog` 与多行粘贴警告业务逻辑保留。

### 5.6 字体、CJK 与图标

- 后端 `fonts.rs` 已用 `fontdb`/`ttf-parser` 枚举字体。原生 UI 启动时：
  1. 用 fontdb 找到选中的终端等宽字体文件路径与 TTC index；
  2. 读取字体 bytes，注册到 `egui::FontDefinitions` 的 `FontFamily::Monospace` 首位；
  3. 把 `symbolFontFamilies`（符号/CJK 回退）按顺序追加到回退列表；
  4. 字体/字号变化时重建 `FontDefinitions` 并 `ctx.set_fonts`，同时更新所有 `TerminalConfig::font_size`。
- 注意：
  - egui 使用 `ab_glyph`，对 TTC、可变字体、彩色 emoji 的支持有限；需要在实现阶段用目标平台的常见 CJK 字体（Windows 微软雅黑/等距更纱、macOS PingFang/SF Mono、Linux Noto）做实测。
  - 网络/图标：material-icon-theme 是大量 SVG；可只打包实际用到的图标，用 `egui_extras` 的 SVG loader（`resvg`）加载；或者用 egui 自绘/内置 Unicode 符号替代，减小体积。
- 主题：`themes.ts` 里的深色/浅色/SerialX 等主题映射到 `egui_xterm::Theme`（ANSI、前景背景、选区、光标）；UI 控件颜色映射到 `egui::Visuals`。背景图/透明度单独在终端容器外层/底层绘制，注意与终端选择区域和滚动条合成。

### 5.7 设置存储与迁移

当前界面设置散落在 zustand + `localStorage`（`edgeterm.theme`、`edgeterm.panelDocks`、`edgeterm.shortcuts` 等）。原生应用不能访问 WebView localStorage：

- 新增 `edgeterm-core::settings::SettingsStore`：JSON 文件放在 Tauri 原配置目录（或 `dirs::config_dir()/EdgeTerm/settings.json`），带 schema 版本号、默认值和原子写（临时文件 + rename）。
- 设置结构沿用 `store.ts` 的默认值和枚举（主题、gutter 模式、字体、面板布局、快捷键、粘贴/退出确认、剪贴板模式、语言等）。
- 从 Tauri 旧版升级的用户：
  - profiles/groups/commands/加密凭据已在 Rust store 中，可直接复用；
  - UI 偏好无法直接读取 WebView 数据目录，提供“导入旧版设置”能力（用户提供导出的设置文件）或首次启动用默认值；
  - 若必须平滑迁移，可在旧 Tauri 版本里加一个一次性导出功能（把 localStorage 写成/导出到共享配置目录），这是发布策略问题，需要在切换前决策。
- 语言：`UiLanguage` 保存在 SettingsStore；`i18n` 从 `zh-CN.ts` 自动生成键表，英文为 key 本身，保留现有插值参数。

### 5.8 渲染器、窗口与平台兼容

- `eframe` 渲染器二选一：
  - `glow`（OpenGL）：依赖少、体积小、启动快；Windows 上老显卡/远程桌面可能有问题。
  - `wgpu`：DX12/Vulkan/Metal/GL 后端更稳，但体积和编译时间更大。
  - 建议默认 `glow`，提供启动参数/设置切换 `wgpu`（两者不能在同一进程热切换，可通过重启带参数切换）；在 Phase 1 的兼容性测试中根据目标平台定夺。
- 原 `lib.rs` 中的 Windows DWM cloak / 工作区适配 / 自绘标题栏、NVIDIA/WebView 兼容代码多数是 WebView/Tauri 特有：原生窗口直接用 winit/eframe 的能力，若保留自绘标题栏，需要重新处理 Windows 最大化工作区、阴影、拖拽区域（`ViewportCommand::StartDrag`）。
- macOS：`titleBarStyle: Overlay` 的等价效果需看 eframe/winit 支持程度；若支持不足，可退化为原生标题栏 + 页内菜单，优先保证稳定。
- 单实例：`single-instance` crate 替代 Tauri 插件；第二实例激活已有窗口并退出。
- 打开链接/路径：`opener` crate；不再需要 Tauri opener 插件。
- 对话框：`rfd`（文件/文件夹选择），避免在 UI 帧内同步阻塞，使用异步对话框或后台线程 + channel。
- 更新器：见 §7.2。

---

## 6. 分阶段迁移路线

> 原则：**每个阶段结束时旧 Tauri 版本仍可构建/发布**，原生版本逐步追平；核心抽取先行，UI 重写与协议移植解耦。

### Phase 0：核心抽离与基线（不改用户可见行为）

- 建立 workspace 与 `edgeterm-core` crate，把 `model/store/session/fs_*/ssh_config/transfer_*/remote_edit/local_scope/encoding/error/logging/fonts` 等迁入。
- 把 `commands/*` 的业务实现抽成 `AppService` 方法（不依赖 `tauri::State`）；旧 Tauri 命令改成一行转调。
- `EventSink`/`ProgressSink` 保留，`TauriHost` 移到 `edgeterm-tauri`。
- 保留全部现有 Rust 测试，新增核心 API 契约测试；CI 跑 `cargo test` + 旧前端构建。
- **验收**：Tauri 应用功能与之前一致；`cargo tree -p edgeterm-core` 中无 `tauri`/`egui`。

### Phase 1：原生终端原型（可打开真实会话）

- 新建 `edgeterm-gui`：eframe 窗口、tokio runtime、`AppService`、`HostBridge`、`OutputQueue`。
- 实现 `SessionInput`（增量解码、输入重编码、resize、背压、隐藏 tab pump）。
- 最小单终端 UI：打开本地/SSH/Telnet/串口 profile（先用简化表单/命令行参数或复用已有 profile 列表），显示输出、键盘输入、复制粘贴、搜索、font/theme 基础配置。
- 验证各协议：本地 PTY、SSH（含 jump/MFA/键盘交互）、Telnet、FTP、串口、录制、编码（GBK/Shift_JIS 等）。
- **验收**：在三个平台至少本机 + 一台远端 SSH 跑通；输出吞吐/延迟/内存有基准数据。

### Phase 2：完整工作区壳

- 菜单栏、快捷键、主题/字体/背景、i18n、SettingsStore。
- 标签页/分屏/面板 dock（移植 `layout.ts`/`panelDock.ts` 逻辑）。
- 所有对话框：SessionDialog、AuthPrompt、HostKey、粘贴/剪贴板/关闭/退出确认、Shortcuts、FontSize、SSH 配置导入、数据导入导出。
- 面板：SessionPanel、SenderPanel、Filer 基础版（浏览、上传/下载/删除/重命名/新建、排序、右键菜单、传输进度/取消）、FtpPane。
- 活动指示、会话关闭提示/重连、窗口状态保存/恢复、单实例。
- **验收**：日常终端 + 文件管理 + 会话管理工作流可用；旧版可并行发布。

### Phase 3：高级功能对齐

- gutter（行号 + 时间戳）、语义高亮（vendor patch）、命令建议。
- ZMODEM/XMODEM（协议移植 + 测试 + 与真实 rz/sz 互通）。
- tmux `-CC` 工作区完整移植。
- Filer 完整拖拽/拖出/远程编辑/批量传输/图标。
- 终端超链接打开、通知、进度条、OSC52 弹窗、Kitty/Sixel 验证、IME/CJK 回归。
- **验收**：对照现有功能清单逐项通过；性能/内存不劣于或优于 WebView 版本。

### Phase 4：平台打磨、打包与切换

- 文件拖出/文件承诺（Windows/macOS/Linux，Wayland 降级）。
- 更新器、发布工作流：新安装包格式（Windows MSI/NSIS、macOS dmg/app、Linux AppImage/deb/rpm/Flatpak），图标、签名、`latest.json` 兼容策略。
- 渲染器兼容（glow/wgpu 回退）、HiDPI/多显示器/输入法/无障碍检查。
- 旧版设置/升级迁移策略落地。
- 删除 Tauri/React 前端与依赖，发布原生版本；保留旧版本分支/标签用于回滚。
- **验收**：三平台安装包、自动更新路径、卸载/升级、Flatpak 构建通过；CI 全绿。

### 粗略工作量（人周，供排期参考）

| 阶段 | 估算 | 主要不确定性 |
|---|---:|---|
| Phase 0 核心抽离 | 1–2 | 命令参数/状态迁移、测试覆盖 |
| Phase 1 终端原型与桥接 | 2–3 | 编码/背压/隐藏终端、egui_xterm 细节 |
| Phase 2 工作区与对话框/面板 | 5–8 | SessionDialog/Filer/布局重写量大 |
| Phase 3 高级功能 | 5–8 | tmux、ZMODEM、语义装饰/gutter |
| Phase 4 平台/打包/迁移 | 3–5 | 拖出、更新器签名/安装包、三平台兼容 |
| **合计** | **16–26** | 单人估算；两人并行 UI/协议可压缩 |

---

## 7. 测试、性能与发布

### 7.1 测试策略

- **核心继承**：`src-tauri/src/tests/*` 全部保留并继续跑；会话协议相关测试不依赖 UI。
- **新核心逻辑**：`SessionInput` 增量解码（跨 chunk 多字节、BOM、非法字节）、`SettingsStore` 原子写/版本迁移、`HostBridge` 背压与关闭、tmux 布局解析、ZMODEM/XMODEM 状态机（移植现有 TS 测试向量）。
- **UI 测试**：用 `egui_kittest` 对关键面板/对话框做无头交互测试；视觉回归可截图对比（注意字体渲染跨平台差异，阈值放宽）。
- **集成测试**：本地 shell、真实/容器 SSH/Telnet/FTP、串口 pty 模拟、tmux 会话、rz/sz 互传；CI 中至少跑本地/Telnet/串口模拟，SSH 可起容器。
- **手动回归清单**：输入法组合、CJK 宽字符、emoji/符号回退、Sixel/Kitty 图、鼠标上报、bracketed paste、Kitty keyboard、OSC52、超链接、搜索、resize/reflow、断线重连、窗口状态。

### 7.2 性能目标与测量

- 启动到首帧/首会话可用时间（原生应显著优于 WebView 版；测量冷启动）。
- 大输出吞吐（`yes` / `cat` 大文件）与内存上限；观察 `read_budget_bytes_per_frame`、每帧 drain 预算、`request_repaint` 合并、解码器分配。
- 隐藏多标签页（如 10 个持续输出会话）下的 CPU/内存；确保背压生效且 UI 仍响应。
- 滚动/选区/高亮在 10 万行 scrollback 下的帧时间；语义高亮仅计算可见行并缓存。
- 安装包体积：去掉 WebKitGTK/WebView2 运行时依赖通常显著减小 Linux 安装包；但需要自带渲染器/字体/图标，需实测对比（尤其 Windows wgpu 体积）。

### 7.3 打包与更新

- 打包候选：`cargo-packager`（Windows MSI/NSIS、macOS dmg、Linux deb/AppImage）或平台脚本 + 现有 `flatpak/` manifest。
- 更新：
  - 当前 `latest.json` 包含版本、下载 URL、签名（Tauri updater 公钥）；原生版可继续发布兼容格式，用 Rust 实现“检查 → 下载 → 校验（minisign/ed25519）→ 安装”流程，或改用 `self_update` 并自定义签名验证。
  - Windows：安装器静默/被动模式与 `portableMode` 检测要与现有行为一致（portable 版不运行安装器，跳转 Release 页）。
  - Linux Flatpak：由 Flatpak 商店更新，应用内更新应禁用。
  - **迁移风险**：旧 Tauri 应用内更新器只会下载 Tauri 产物格式；若原生版更换安装器/资产命名，需要保留一个过渡发布策略（例如同版本双资产、或让旧版提示用户手动下载新版），否则旧用户无法自动升级到原生版。该决策应在 Phase 4 前确认。
- CI：保留现有 `rust-toolchain.toml`、fmt/clippy/lint；新增 workspace `cargo test`、`cargo tree -d` 检查、三平台 build、安装包冒烟。

---

## 8. 风险与待确认决策

### 8.1 主要风险

| 风险 | 影响 | 缓解 |
|---|---|---|
| `egui_xterm` 0.3.0 较新、API 可能演进 | 升级成本、行为差异 | 锁定版本；最小 vendor patch 并记录 diff；把补丁点控制在 2–3 个（行元数据、cell 装饰、隐藏 pump 如需要） |
| 语义高亮/gutter 无原生扩展点 | 需要改核心或叠加绘制 | 提前做 Phase 3 技术验证（spike）；决定是否接受 vendor patch |
| tmux `-CC` 复杂度高 | 功能回归、排期拉长 | 独立 crate/模块 + 移植现有测试；可分批交付 |
| ZMODEM/XMODEM 兼容性 | 实际设备互通失败 | 尽早用真实 `rz`/`sz`/串口设备测试；状态机可回退到逐行移植 |
| 拖出/文件承诺的平台差异 | macOS/Windows/Linux 行为不一致，Wayland 限制 | 抽 `DragOut` trait；先交付下载/打开兜底，拖出作为 Phase 4 增量 |
| CJK/字体渲染与 egui 文本栈 | 字体回退、宽字符、TTC/可变字体问题 | 早期用各平台常见 CJK 字体做 spike；保留 symbol fallback 配置；不承诺彩色 emoji |
| 渲染器兼容 | 老 GPU/远程桌面启动失败 | glow 默认 + wgpu 可选回退；启动失败检测与提示 |
| 更新器/安装包切换 | 旧用户无法自动更新 | 设计过渡发布策略和签名校验；Flatpak/portable 分支明确 |
| 设置迁移丢失 | 用户体验受影响 | SettingsStore 版本化；旧版提供导出；首次启动引导 |
| UI 重写工作量（Filer/SessionDialog） | 功能遗漏、回归 | 以现有 TS 组件和测试为规格，分模块清单验收；不追求像素级复制，保持行为与快捷键一致 |
| 无障碍/屏幕阅读器 | egui/accesskit 与 Web 路径不同 | 明确支持范围；对关键控件补 label/快捷键 |

### 8.2 需要产品/负责人确认的决策点

1. **是否接受维护 `egui_xterm` 的小型 vendor patch / fork？** 这决定语义高亮、精确时间戳和隐藏终端渲染的实现质量。若不接受，需要接受覆盖层方案的功能/性能折中。
2. **渲染器默认策略**：`glow` 优先（体积/启动）还是 `wgpu` 优先（兼容性）？是否提供启动参数切换？
3. **窗口标题栏/菜单**：保留现有“页内自绘标题栏 + 自定义菜单”，还是改用原生标题栏/原生菜单（macOS 尤其）？
4. **文件拖出优先级**：是否必须与 WebView 版同功能首发，还是允许后续版本补齐？
5. **旧版设置和自动更新迁移**：是否需要在旧 Tauri 版加一次性迁移导出？原生版资产命名与 `latest.json` 是否保持兼容？
6. **支持平台与最低系统版本**：Windows 10/11、macOS 最低版本、Linux X11/Wayland/Flatpak 的支持矩阵，会影响渲染器、拖出和打包选择。
7. **是否保留 Tauri 过渡版并行发布**，以及最终删除前端/插件的时机。

---

## 9. 建议的第一步

先做一个 **Phase 0 + Phase 1 的垂直切片 spike**（约 1–2 周）：

1. 抽 `edgeterm-core`（先不迁 UI 专属代码），确认旧 Tauri 应用仍可编译测试；
2. 建 `edgeterm-gui`，用 `eframe 0.37 + egui_xterm 0.3` 跑起窗口；
3. 通过 `HostBridge` + `SessionInput` 打开一个本地 shell 和一个 SSH 会话，验证中文编码（GBK/UTF-8）与键盘输入、resize、快速输出背压、切换 tab 不丢输出；
4. 用该 spike 验证两个高风险点：`egui_xterm` 隐藏终端泵（或补丁）与字体加载/CJK 渲染。

这一步的结论会直接决定后续 vendor patch 范围和渲染器选择，再进入 Phase 2 的大规模 UI 移植。
