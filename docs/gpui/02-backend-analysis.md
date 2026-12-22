# EdgeTerm Tauri 后端分析

本文分析 EdgeTerm 的 Rust/Tauri 后端（`src-tauri/src/**`）以及前端暴露层 `src/api.ts`，覆盖模块职责、数据模型、持久化与凭据加密、IPC 命令与事件、各会话协议与生命周期、文件操作、传输/录制、导入导出及安全不变量。源码引用均相对于仓库根目录。

## 1. 总体结构与分层

EdgeTerm 的后端位于 `src-tauri/src`，遵循「命令层 → 领域/存储/会话层 → 主机适配层」的分层：

| 层级 | 模块 | 职责 |
| --- | --- | --- |
| 入口与装配 | `src-tauri/src/lib.rs`, `main.rs` | 注册 Tauri 插件、创建隐藏主窗口、管理 `AppState`、注册全部 `invoke_handler`、窗口事件与退出清理 |
| IPC 命令层 | `src-tauri/src/commands/*.rs` | 每个 `#[tauri::command]` 的参数校验、状态访问与结果转换 |
| 数据模型 | `src-tauri/src/model.rs` | 所有跨 IPC / 存储共享的序列化类型与导出格式常量 |
| 持久化 | `src-tauri/src/store.rs` | 配置目录、JSON 文件、凭据保险库、恢复隔离、原子写入、导入合并、外观设置 |
| 会话核心 | `src-tauri/src/session/mod.rs` | 与窗口工具无关的会话抽象：`EventSink`、`ProgressSink`、命令队列、输出泵、SFTP 请求枚举 |
| 协议实现 | `src-tauri/src/session/{ssh,sftp-via-ssh,ftp,telnet,serial,local}.rs` | 各协议的连接、认证、输入输出与关闭 |
| 协议辅助 | `src-tauri/src/session/{auth,host_keys,encoding,locale,cwd,recording,transfer}.rs` | 认证挑战、主机密钥变更缓存、字符编码、Locale、工作目录查询、录制、传输安全辅助 |
| 主机边界 | `src-tauri/src/host.rs` | 把 `EventSink`/`ProgressSink` 转成 Tauri 事件与 `Channel` |
| 文件与安全 | `src-tauri/src/{fs_local,local_scope,transfer_access,transfer_io,remote_edit,file_promise}.rs` | 本地文件系统、Filer 本地作用域、ZMODEM/XMODEM 访问授权、远程编辑同步、拖拽 promise |
| 其它能力 | `src-tauri/src/{ssh_config,fonts,appearance-via-commands,window_state,graphics_compat,nvidia_quirk,logging}.rs` | OpenSSH 配置导入、系统字体、启动外观、窗口几何、图形兼容、NVIDIA Wayland 规避、日志 |

`lib.rs` 在 `setup` 中完成 `Store::load()` 并 `manage(AppState { sessions, store, remote_edits, auth_prompts, host_key_changes, transfers, ssh_transports, transfer_access, local_scope })`（`src-tauri/src/lib.rs:377-387`，`src-tauri/src/commands/mod.rs:27-49`）。所有持久化状态由 `Store` 内的 `Mutex` 保护，并通过后台写线程落盘；会话是独立线程/异步任务，通过通道与命令层交互。

### 1.1 依赖与技术栈

`src-tauri/Cargo.toml` 的关键依赖：

- `tauri 2.12`、`tauri-plugin-{opener,dialog,process,updater,single-instance}`（`lib.rs:350-365`）。
- SSH：`russh 0.64`（仓库内 `patches/russh` 补丁）与 `russh-sftp`。
- FTP：`suppaftp 12.2.1`。
- 终端/串口：`portable-pty`、`serialport`。
- 编码：`encoding_rs`；字体：`fontdb`；拖拽：`drag`。
- 并发与同步：`tokio`、`parking_lot`、`notify`（文件监听）。
- 加密：`ring`（HKDF-SHA256、ChaCha20-Poly1305、系统随机数）。
- 平台：`windows-sys`、`objc2`、`core-foundation`、`clipboard-win`。
- Release 配置 `panic = "abort"`，因此设置了进程 panic hook 写日志（`src-tauri/src/logging.rs`）。

## 2. 数据模型（`src-tauri/src/model.rs`）

所有模型使用 `serde`，大多数结构体 `#[serde(rename_all = "camelCase")]` 输出 camelCase JSON，与 `src/types.ts` / `src/api.ts` 对齐。

### 2.1 枚举

| 类型 | 取值/序列化 | 说明 |
| --- | --- | --- |
| `SessionKind` | `local` / `ssh` / `ftp` / `sftp` / `serial` / `telnet` | 会话类型（`model.rs:3-12`） |
| `Theme` | `dark` / `light` / `serialx-dark` / `serialx-light` | 启动窗口背景色；默认 `Dark`（`model.rs:14-31`） |
| `AuthKind` | `password`（默认）/ `publicKey` / `agent` | SSH 认证方式（`model.rs:34-42`） |
| `LineEnding` | `none` / `lf` / `crlf` | Sender 保存命令的换行策略（`model.rs:366-372`） |
| `CommandScope` | `{"type":"global"}` / `{"type":"kind","kind":...}` / `{"type":"group","id":...}` / `{"type":"profile","id":...}` | Sender 标签的可见范围，默认 `Global`（`model.rs:387-407`） |
| `OpenSessionOutcome` | `{"status":"connected","info":...}` / `{"status":"hostKeyChanged","change":...}` | `open_session` 的两种结果（`model.rs:357-364`） |

### 2.2 `SessionProfile`

一条已保存连接的完整定义（`model.rs:44-167`）：

- 身份与外观：`id`、`name`、`kind`、`color: Option<String>`、`group_id: Option<String>`。
- 终端文本（本地/SSH/Telnet/串口）：
  - `encoding: Option<String>`：WHATWG 编码标签（`gbk`、`big5`、`shift_jis`…），缺省或未知即 UTF-8；输出在前端 ZMODEM/XMODEM 哨兵之后解码，键盘输入由后端 `write_text` 编码。
  - `locale: Option<String>`：传给 shell 的 `LANG`（本地）或向 SSH 服务器请求（需 `AcceptEnv LANG`），缺省自动决定。
  - `backspace: Option<String>`：`controlH` 表示 `^H`，缺省 `^?`；纯前端按键翻译。
  - `record: bool`、`record_dir: Option<String>`：每连接一份原始输出录制。
  - `confirm_close: Option<bool>`：关闭会话是否确认；缺省为 `true`，仅有显式 `false` 关闭。
- 本地：`shell: Option<String>`（可含参数的命令行）、`cwd: Option<String>`。
- 网络通用：`host`、`port`、`username`、`auth`、`password`、`private_key_path`、`passphrase`。
- SSH：
  - `jump_profile_id: Option<String>`：ProxyJump 跳板档案，可递归形成链（上限 `MAX_JUMP_HOPS = 8`，`model.rs:169-172`）。
  - `legacy_compat: bool`：启用旧设备兼容算法集（SHA-1 KEX、CBC 加密、SHA-1 MAC、`ssh-rsa` 及宽松 mpint 解码）。
  - `auto_sftp: Option<bool>`：SSH 会话是否向 Filer 提供 SFTP；缺省/`Some(true)` 为开，`Some(false)` 关闭。
  - 只读兼容字段 `legacyAlgorithms`、`lenientKeyEncoding`（`skip_serializing`），加载时由 `fold_legacy_compat()` 折叠进 `legacy_compat`，并据此默认关闭旧档案的 `auto_sftp`（`model.rs:181-206`）。
- 串口：`port_name`、`baud_rate`、`data_bits`、`stop_bits`、`parity`（`none`/`odd`/`even`）、`flow_control`（`none`/`software`/`hardware`）。

`SessionProfile` 的辅助方法：

- `is_ssh_transport()`：`Ssh`/`Sftp` 才可当跳板或使用跳板。
- `address()`：本地返回 shell 命令行；SSH/SFTP/FTP/Telnet 返回 `host:port`（默认端口分别 22/22/21/23）；串口返回 `port@baud`（默认 115200）。`protocol()` 返回 `shell`/`ssh`/`ftp`/`sftp`/`serial`/`telnet`（`model.rs:226-267`）。
- `shell_command_line()`：空白则使用平台默认 shell（Windows `COMSPEC` 或 `powershell.exe`，其它 `SHELL` 或 `/bin/bash`，`model.rs:613-622`）。

秘密字段 `password`/`passphrase` 虽在模型上，但持久化时分离到 `credentials.json`，从 Store 读出的公开档案及导出文件都会剥离它们（见第 4、7 节）。

### 2.3 其它共享结构

- `SessionGroup`：`id`、`name`、`kind`、`parent_id`；组属于某类会话并可嵌套，FTP/SFTP、SSH/Telnet 共享分组类别（`model.rs:270-282`，`store.rs:1069-1080`）。
- `SessionInfo`：运行时会话摘要 —— `id`、`profile_id`、`name`、`kind`、`protocol`、`address`、`color`、`supports_remote_files`（`model.rs:284-297`）。
- `HostKeyChange`：主机密钥变化报告 —— `id`（一次性注册 id）、`host`、`port`、`key_type`、`fingerprint`、`public_key`、`known_hosts` 路径、冲突行号 `line`、`message`（`model.rs:299-324`）。
- `AuthPromptField`/`AuthPrompt`：keyboard-interactive 一轮问题 —— `prompt`、`echo`，以及 `id`、`session_id`、`address`、`username`、`name`、`instructions`、`prompts`（`model.rs:326-355`）。
- `CommandHistoryEntry`：`command`、`host`（`protocol:address`）、`count`、`last_used`（Unix 毫秒）（`model.rs:374-385`）。
- `SavedCommand`：`id`、`name`、`text`、`ending`、`scope`、`color`（`model.rs:409-426`）。
- `AppData`：导出文件结构 —— `app`、`format`、`exported_at`、可选 `settings`、`profiles`、`groups`、`sender_commands`；常量 `APP_DATA_APP = "EdgeTerm"`、`APP_DATA_FORMAT = 3`、`APP_DATA_EXTENSION = "edgeterm"`（`model.rs:428-463`）。Format 版本历史：1 初始；2 Sender 命令带 `scope`；3 移除旧的 `format` 字段。
- `DataSummary`：`profiles`、`groups`、`sender_commands`、`skipped_sender_commands`（`model.rs:465-474`）。
- `FileEntry`/`DirListing`：文件列表统一模型，`name`、`path`、`is_dir`、`is_symlink`、`size`、`modified`（Unix 秒）、`permissions`、`owner`、`group`（`model.rs:495-515`）。
- `ZmodemFileInfo`：`name`、`size`、`modified`（`model.rs:517-527`）。
- `SerialPortDesc`：`port_name`、`port_type`、`description`（`model.rs:529-535`）。
- `RemoteEditPath { path, reuse }`、`LocalCopySummary { files, skipped }`（`model.rs:476-493`）。

### 2.4 命令行拆分

`split_command_line(line, windows)`（`model.rs:537-611`）把 Shell 字段拆为程序与参数：空白分词，双引号分组（`""` 保留空参数），Unix 下额外支持单引号及双引号内 `\" \\ \$ \``、未引用反斜杠转义；Windows 下反斜杠为普通路径字符、单引号不具特殊含义；未闭合引号报错。

## 3. 存储、安全与持久化（`src-tauri/src/store.rs`）

### 3.1 配置位置与便携模式

- `portable_data_dir()`：若可执行文件同目录存在 `data` 目录，则使用该目录（便携模式）（`store.rs:1389`）。便携模式下不原地更新，且 Windows 上 `WEBVIEW2_USER_DATA_FOLDER` 指向 `data/webview`，让前端 `localStorage` 随数据目录迁移（`lib.rs:323-337`）。
- 否则使用 `dirs::config_dir()/EdgeTerm`（`store.rs:1410`）。
- 日志文件同样放在配置位置旁，按 1 MiB 轮转保留一个 `.1`（`src-tauri/src/logging.rs:17-25`）。

各文件（均位于配置目录，路径辅助函数见 `store.rs:1364-1386`）：

| 文件 | 内容 |
| --- | --- |
| `sessions.json` | 公开 `SessionProfile` 列表，不含凭据 |
| `credentials.json` | 加密后的凭据映射，key 为 profile id，值 `{password, passphrase}` |
| `session_groups.json` | `SessionGroup` 列表 |
| `sender_commands.json` | `SavedCommand` 列表，上限 `MAX_SAVED_COMMANDS = 1000` |
| `command_history.json` | 命令历史，上限 `MAX_COMMAND_HISTORY = 5000`，单条命令最长 `MAX_HISTORY_COMMAND_LEN = 500`，紧凑 JSON（每次执行重写） |
| `appearance.json` | `theme`、`compatibilityMode`、`window` 几何（`store.rs:885-996`） |
| `backgrounds/` | 背景图副本（`commands/appearance.rs:18-20`） |

### 3.2 凭据保险库

凭据与公开配置分离，避免在 `list_profiles`、导出或其它公开路径泄露，同时应用重启后无需向系统钥匙串逐项申请权限（`store.rs:19-24`）。

- 加密信封 `EncryptedCredentials`：`encrypted: true`、`kdf: "hkdf-sha256"`、`cipher: "chacha20-poly1305"`、`salt`、`nonce`、`ciphertext`（`store.rs:42-60`）。
- 密钥派生 `VaultKey`：以 `EdgeTerm\0{machine_id}\0{username}` 为 IKM，HKDF-SHA256 + 随机 16 字节盐（盐保存在文件内）扩展出 32 字节密钥（`store.rs:62-100`）。
  - `machine_id` 按平台读取：macOS `IOPlatformUUID`（`ioreg`）、Windows `MachineGuid` 注册表、Linux `/etc/machine-id` 或 `/var/lib/dbus/machine-id`；取不到时退化为只绑定用户名并记日志。
  - 每次重新加密使用新的随机盐（`VaultKey::fresh`），nonce 12 字节；`ChaCha20Poly1305` AEAD。
- 加密文件复制到另一台机器或另一账户后无法解密。注意其安全边界：它保护静态文件，不防御以同一用户身份运行的恶意程序（密钥可被同用户重新派生）。
- 兼容迁移：`CredentialsFile` 允许反序列化旧的明文 `HashMap<String, StoredSecrets>`；加载后迁移并重新密封为加密信封（`store.rs:54-58`、`1156-1190`）。
- 保存档案时 `sync_secrets` 同步凭据映射；Dialog 传入的 `password`/`passphrase` 若非空会覆盖已保存值（`commands/mod.rs:51-61`）。删除档案、更新档案时通过 `secrets_can_move_between` 判断机密是否允许随身份迁移，防止把已存凭据赋给不同目标；不允许时移除旧凭据（`store.rs:1316-1338`、`781-785`）。

### 3.3 原子写入与权限

- `write_owner_only`：在目标同目录创建 `.edgeterm-<pid>-<serial>.tmp`，Unix 上以 0600 模式打开，写完后 `sync` 并 `rename` 覆盖目标；保留 `WriteJob`/后台 `Writer` 线程串行化写盘（`store.rs:1415-1524`）。
- 所有 Store 文件、录制文件、导出文件、`known_hosts` 更新均走 owner-only 写入，防止共享机器上其它账户读取。
- 加载时遇到无法解析的 JSON 会将其隔离为 `.corrupt-<timestamp>` 并记录恢复警告；若恢复状态不允许继续写入，则通过 `ensure_recovery_writes_allowed` 阻止覆盖（`store.rs:1250-1361`）。`store_recovery_warnings` 命令暴露给前端展示。

### 3.4 档案、分组与 Sender 约束

- `save`：生成 id（若空）、折叠旧兼容字段、校验跳板链（不存在的跳板、循环、超过 8 跳拒绝）、校验 `group_id` 存在且类别匹配，然后写入并同步凭据（`store.rs:365-428`）。
- `duplicate`：复制档案与凭据，名称用 `(copy)`/`(copy 2)` 规则去重（`store.rs:430-453`、`1035-1054`）。
- `delete`：删除档案、其凭据，以及作用域指向该 profile 的 Sender 命令（`store.rs:455-472`）。
- `save_group`/`delete_group`：组名去空白，父组不能是自身或形成环且类别一致；删除组时级联删除子树，组内档案移到被删组的父组（`store.rs:481-580`、`1102-1115`）。
- Sender 命令：保存时非空校验与 id 生成，超过 1000 拒绝；删除按 id。命令历史 `record_command` 对命令裁剪/截断（上限 500 字符），按命令合并计数与 `last_used`，超过 5000 按 LRU 淘汰（`store.rs:582-693`）。

### 3.5 外观、窗口与启动状态

- `appearance.json` 保存 `theme`、`compatibilityMode`、窗口几何（宽高逻辑像素、maximized、位置等由 `WindowGeometry` 定义）；启动时 `startup_theme()` 决定窗口背景色，`startup_window()` 决定初始尺寸与最大化状态（`store.rs:885-994`，`lib.rs:138-176`）。
- 窗口几何由 `WindowMemory` 在 `Resized` 时合并、静止 500ms 后写入，关闭/退出时再刷新（`src-tauri/src/window_state.rs`，`lib.rs:395-412`、`510-518`）。
- `graphics_compat::apply()` 在创建窗口前运行，按 `appearance.json` 的兼容开关修改 WebKitGTK/WebView2 图形环境变量并记录原值，本地 shell 会恢复原环境（`src-tauri/src/graphics_compat.rs:1-91`，`session/local.rs:98-109`）。
- `nvidia_quirk::apply()` 仅针对 Linux Wayland + NVIDIA 专有驱动主 GPU 的已知崩溃组合设置 `WEBKIT_DISABLE_DMABUF_RENDERER` / `__NV_DISABLE_EXPLICIT_SYNC` 等，并尊重用户已有环境变量；本地 shell 会移除注入变量（`src-tauri/src/nvidia_quirk.rs`，`lib.rs:338-344`）。

## 4. IPC 命令面（`lib.rs` 注册表与 `src/api.ts`）

所有命令注册在 `src-tauri/src/lib.rs:413-501`；前端包装见 `src/api.ts`。Tauri 参数按 camelCase 传递，后端以 snake_case 形参接收。

### 4.1 配置档案与分组（`commands/profiles.rs`, `commands/mod.rs`）

| 命令 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- |
| `list_profiles` | — | `SessionProfile[]` | 不含凭据的档案列表 |
| `store_recovery_warnings` | — | `string[]` | 加载时的恢复/隔离警告 |
| `save_profile` | `profile` | `SessionProfile` | 保存/更新档案，含秘密合并与跳板校验 |
| `duplicate_profile` | `id` | `SessionProfile` | 连同已存凭据复制 |
| `delete_profile` | `id` | `void` | 删除档案、凭据及专属 Sender 命令 |
| `list_session_groups` | — | `SessionGroup[]` | 分组列表 |
| `save_session_group` | `group` | `SessionGroup` | 保存分组并校验父组 |
| `delete_session_group` | `id` | `void` | 级联删除子树，档案上移父组 |

注意：`save_profile` 前端可能只传用户新输入的秘密；后端 `merge_secrets` 在 `password`/`passphrase` 为 `Some` 时覆盖已存值，未传则保留旧秘密（`commands/mod.rs:53-61`，`commands/sessions.rs:86-95`）。

### 4.2 Sender 快捷命令与命令历史（`commands/sender.rs`）

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| `list_sender_commands` | — | `SavedCommand[]` |
| `save_sender_command` | `command` | `SavedCommand` |
| `delete_sender_command` | `id` | `void` |
| `list_command_history` | — | `CommandHistoryEntry[]` |
| `record_command` | `command`, `host` | `void` |
| `delete_command_history` | `command` | `void` |
| `clear_command_history` | — | `void` |

### 4.3 数据导入导出与 OpenSSH 配置（`commands/data.rs`）

| 命令 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- |
| `export_session_data` | `path`, `exportedAt` | `DataSummary` | 导出档案/分组/Sender 命令，无秘密、无 settings；路径须为绝对路径、无 `..`、扩展名 `.edgeterm`；0600 原子写 |
| `export_settings_data` | `path`, `settings`, `exportedAt` | `void` | 只导出前端设置的 `AppData`（profiles/groups/sender 为空） |
| `read_app_data` | `path` | `AppData` | 预览数据文件：检查扩展名、大小 ≤ 64 MiB、UTF-8、JSON、`app`/`format` 校验，并剥离凭据 |
| `import_app_data` | `data` | `DataSummary` | 将预览所得 `AppData` 合并进 Store（按 id 替换/新增，不删除本地项） |
| `default_ssh_config_path` | — | `string` | 默认 `~/.ssh/config` |
| `read_ssh_config` | `path` | `SshConfigPreview` | 解析 OpenSSH 配置并标注已保存别名 |
| `import_ssh_config` | `path`, `aliases`, `groupId` | `SshImportSummary` | 将所选 Host 别名导入为 SSH 档案 |

细节：

- 导出与读取的路径校验 `require_data_file_path` 使用 `local_scope::checked_absolute` 并要求 `.edgeterm` 扩展名（`commands/data.rs:129-142`）。读取还通过 `metadata` 与 `take(MAX+1)` 双重限制 64 MiB（`commands/data.rs:83-123`）。
- `validate_app_data` 要求 `app == "EdgeTerm"`、`format != 0` 且 `format <= 3`（拒绝更新版本写出的文件）（`store.rs:1016-1033`）。
- 导入合并规则（`store.rs:721-883`）：
  - 组：按 id 替换或新增，空 id 生成 UUID；不允许改变已有组的类别类别；清理无效父组并打断环。
  - 档案：先 `redact_profile`，折叠旧兼容字段；按 id 替换或新增，清理无效 `group_id`；替换时若 `secrets_can_move_between` 不通过则移除旧凭据，绝不导入文件中的密码/口令。
  - Sender 命令：解析并校验 scope（无效 scope 退回/解析为可用范围，见 `resolve_scope`），按 id 替换，新增受 1000 条上限限制，超出计入 `skipped_sender_commands`。
  - 最后依次持久化 groups、profiles、sender commands。

### 4.4 终端背景图（`commands/appearance.rs`）

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| `save_background_image` | `path`, `keep: Option<String>` | 新文件名 |
| `read_background_image` | `name` | 原始字节 `tauri::ipc::Response`（前端封装为 `Blob`） |
| `delete_background_image` | `name` | `void` |

- 仅接受 png/jpg/jpeg/webp/gif/bmp，单文件 ≤ 8 MiB；复制到配置目录 `backgrounds/background-<nanos>.<ext>`，清理其它旧副本但保留 `keep` 指定的仍在使用文件（`commands/appearance.rs:15-89`）。
- 读取/删除只接受无路径分隔符的 `background-*` 裸文件名，阻止路径穿越（`checked_path`，`appearance.rs:36-47`）；删除不存在的文件视为成功。

### 4.5 会话生命周期与输入（`commands/sessions.rs`）

| 命令 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- |
| `open_session` | `profile`, `sessionId`, `reuseSessionId`, `cols`, `rows` | `OpenSessionOutcome` | 打开会话；前端自造 session id 以便先挂监听；`reuseSessionId` 复用已有 SSH 传输 |
| `accept_host_key` | `id` | `void` | 接受后端登记的主机密钥变更，只按一次性 id 查找，绝不接受前端传入的 host/key |
| `answer_auth_prompt` | `id`, `responses: string[] \| null` | `void` | 回答/取消一轮 keyboard-interactive 挑战 |
| `close_session` | `id`, `cancelPending: bool` | `void` | 关闭会话；可同时取消正在连接中的尝试 |
| `list_sessions` | — | `SessionInfo[]` | 当前存活会话摘要 |
| `default_recording_dir` | — | `string` | 默认录制目录 |
| `write_session` | `id`, `data: string` | `void` | 文本输入，按会话编码编码 |
| `write_session_binary` | `id`, `data: base64` | `void` | 原始二进制写入，不做编码转换，带反压确认 |
| `resize_session` | `id`, `cols`, `rows` | `void` | 调整 PTY/SSH/Telnet NAWS/串口（串口忽略不支持） |
| `list_serial_ports` | — | `SerialPortDesc[]` | 枚举系统串口 |
| `list_system_fonts` | — | `FontFamily[]` | 扫描系统字体（名称、等宽、Nerd 字体符号能力） |
| `system_monospace_family` | — | `string \| null` | Linux fontconfig 的 monospace 字体族 |

`open_session` 的关键流程（`commands/sessions.rs:19-265`）：

1. 若 `session_id` 为空生成 UUID；先调用 `ssh_transports.begin_connect(&id)` 登记连接中状态，使尚未插入 `SessionManager` 时的 `close_session` 也能取消连接。
2. 若 `profile.id` 非空则从 Store 读取已保存档案并合并 Dialog 新输入的秘密（`merge_secrets`）；否则直接使用内联 profile（快速连接）。
3. 创建命令通道（容量 `COMMAND_QUEUE = 256`）、`TauriHost` 事件汇。
4. 若 profile 要求录制，在会话开始产生输出前启动 `Recorder`（SSH 在握手成功后启动，避免认证失败留下空文件）。
5. 按协议分支：FTP 在阻塞线程连接后启动 owner 线程；Local/Serial 启动线程；SSH/SFTP 走异步连接/传输共享，Telnet 连接并启动线程。
6. 成功后将 `SessionHandle` 插入 `SessionManager`，发射 `connected` 状态并返回 `SessionInfo`；若主机密钥变化返回 `HostKeyChanged` 且不建立会话。

### 4.6 ZMODEM / XMODEM 磁盘流式命令（`commands/transfer.rs`, `transfer_io.rs`, `transfer_access.rs`）

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| `pick_transfer_path` | `mode: "open"\|"save"`, `multiple`, `title`, `defaultPath`, `directory`, `extensions` | `string[] \| null` |
| `zmodem_file_info` | `path` | `ZmodemFileInfo` |
| `zmodem_read_chunk` | `path`, `offset: u64`, `length: u32` | base64 字符串（≤ 1 MiB） |
| `zmodem_create_file` | `path` | `void` |
| `zmodem_write_chunk` | `path`, `offset: u64`, `data: base64` | `void` |
| `zmodem_finish_file` | `path`, `size: u64` | `void` |

- 这些命令不接受任意路径：`pick_transfer_path` 打开原生对话框（文件/多选/目录），并将用户选择的路径登记进 `TransferAccess`，带 `Read`/`Write` 类型；文件授权是精确路径，目录授权对子项递归（读取覆盖子孙、写入允许在其下创建目录树）。授权列表上限 `MAX_PICKS = 256`，旧授权逐出（`transfer_access.rs:16-152`）。
- 另外，Tauri 的窗口级 `DragDropEvent::Drop` 文件路径会自动授予 `TransferAccess`（`lib.rs:388-394`）。
- `CHUNK_SIZE = 1 MiB`；分块读写避免在 WebView 中一次性持有大文件（`transfer_io.rs:16-22`）。读取带偏移与长度校验，写入按偏移（顺序/有界），`finish_file` 校验最终大小后提交（`transfer_io.rs:23-164`）。
- 前端 `terminalTransfer.ts` 负责协议帧；后端只做受限磁盘 I/O。

### 4.7 远程文件系统（`commands/remote_fs.rs`）

通过会话的 SFTP（SSH）或 FTP 后端执行统一的 `SftpRequest`：

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| `sftp_home` | `id` | `string`（远端家目录） |
| `sftp_list` | `id`, `path` | `DirListing` |
| `sftp_canonicalize` | `id`, `path` | `string` |
| `sftp_mkdir` | `id`, `path` | `void` |
| `sftp_create_file` | `id`, `path` | `void`（不覆盖已存在文件） |
| `sftp_remove` | `id`, `path`, `isDir`, `recursive`, `onProgress: Channel<TransferProgress>`, `transfer?` | `void` |
| `sftp_rename` | `id`, `from`, `to` | `void` |
| `sftp_download` | `id`, `remote`, `local`, `onProgress`, `transfer?` | `void` |
| `sftp_download_directory` | `id`, `remote`, `local`, `onProgress`, `transfer?` | `void` |
| `sftp_upload` | `id`, `local`, `remote`, `onProgress`, `transfer?` | `void` |
| `sftp_upload_directory` | `id`, `local`, `remote`, `onProgress`, `transfer?` | `void` |
| `cancel_transfer` | `transfer` | `void` |

- 本地路径必须经 `local_scope::checked_absolute`（绝对路径、无 `..`）；下载/目录下载/删除还需位于已展示的本地目录范围内，或持有 `TransferAccess` 授权（`commands/remote_fs.rs:103-237`）。
- 可选 `transfer` 标识用于 `cancel_transfer`；`Transfers` 维护活动取消标记，复制按块检查并在取消时清理半成品。
- 进度通过 `Channel<TransferProgress>`（`{transferred, total}`）以节流方式回传（见第 6 节）。

### 4.8 本地文件系统与本地 Filer（`commands/local_fs.rs`, `commands/drag_out.rs`, `fs_local.rs`, `local_scope.rs`）

| 命令 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- |
| `local_home` | — | `string` | 用户主目录 |
| `session_cwd` | `id` | `string` | 查询会话 shell 当前工作目录（本地或 SSH 远端） |
| `local_hostname` | — | `string` | 本机主机名 |
| `local_list` | `path` | `DirListing` | 列目录，并把结果目录登记进 `LocalScope`；Windows 支持虚拟根 `"This PC"` 列出盘符 |
| `local_parent` | `path` | `string` | 上级路径（Windows 盘符根返回 `This PC`） |
| `local_is_directory` | `path` | `bool` | 目录判断 |
| `local_mkdir` | `path` | `void` | 需在 `LocalScope` 内 |
| `local_create_file` | `path` | `void` | 独占创建（`create_new`），需在 `LocalScope` 内 |
| `local_rename` | `from`, `to` | `void` | 两端均需在 `LocalScope` 内 |
| `local_remove` | `path`, `isDir`, `recursive`, `onProgress`, `transfer?` | `void` | 需在 `LocalScope` 内；可取消 |
| `local_copy_into` | `source`, `destination`, `onProgress` | `LocalCopySummary` | 将系统拖入文件复制到本地 Filer 当前目录（目标需在 `LocalScope` 内） |
| `open_local_path` | `path`, `with: Option<string>` | `void` | 调用 `tauri-plugin-opener` 打开文件/程序 |
| `open_with_dialog` | `path` | `void` | 仅 Windows 的「打开方式」 |
| `remote_edit_path` | `id`, `remote`, `name` | `RemoteEditPath { path, reuse }` | 为本地编辑远程文件分配/复用私有临时路径 |
| `watch_remote_edit` | `id`, `local`, `remote` | `void` | 监听本地副本并在保存后自动回传 |
| `stop_remote_edits` | `id` | `void` | 停止某会话全部远程编辑监听（标签页永久关闭时） |
| `drag_staging_path` | `name` | `string` | 为拖出远程文件分配暂存路径并授予写权限 |
| `start_file_drag` | `paths`, `onEvent: Channel<FileDragOutcome>` | `void` | 触发系统文件拖拽（Windows/Linux 预下载后） |
| `start_promised_file_drag` | `name`, `isDir`, `onEvent: Channel<PromisedDragEvent>` | `void` | 仅 macOS：文件 promise 拖拽 |
| `finish_promised_file` | `token`, `error` | `void` | 仅 macOS：结算 promise 下载结果 |
| `local_scope` / `transfer_access` | 内部控制 | — | 见下文安全边界 |

本地路径安全边界：

- `LocalScope` 记录 `local_list` 展示过的目录；创建、重命名、删除等写命令只允许操作这些目录内的条目（`local_scope.rs:1-293`，`commands/local_fs.rs:34-60`，`commands/drag_out.rs:164-193`）。这是一道「防路径猜测/注入」而非防页面主动先列目录的防线；作者在模块注释中明确说明了其边界（`local_scope.rs:10-24`）。
- 远程下载/目录传输的目标可超出 `LocalScope`，但必须持有 `TransferAccess`（用户通过原生对话框选目录/保存路径或系统拖入获得）。
- `local_remove` 递归删除前拒绝文件系统根；遍历时不跟随符号链接（`fs_local.rs:353-429`）。Windows 虚拟 `This PC` 下不允许创建/删除。
- `local_copy_into`：目标不能位于源内部（防止递归复制自身）；文件夹合并、文件覆盖，源与目标规范路径相同则计入 `skipped` 而不截断；符号链接文件按目标文件复制，符号链接目录跳过（`fs_local.rs:461-619`）。
- 本地列目录在 macOS 上对瞬时权限错误（TCC 授权刚通过时的 EPERM/EACCES）做延迟重试（`fs_local.rs:60-190`）。

### 4.9 窗口、外观、剪贴板与便携模式（`commands/local_fs.rs`, `lib.rs`）

| 命令 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- |
| `portable_mode` | — | `bool` | 是否便携数据目录模式 |
| `set_startup_theme` | `theme: Theme` | `void` | 记住下次启动主题色 |
| `set_startup_compatibility_mode` | `enabled: bool` | `void` | 记住下次启动图形兼容模式 |
| `show_main_window` | — | `void` | 首次渲染提交后显示窗口；Windows 解除 DWM cloak 并聚焦 |
| `finish_main_window` | — | `void` | Windows：两帧动画后揭示；其它平台空操作 |
| `read_clipboard_text` | — | `string` | 进程侧读取剪贴板（macOS 粘贴主路径、Windows 兜底） |
| `write_clipboard_text` | `text` | `void` | 仅 Windows/macOS：写入剪贴板（OSC 52 等场景） |
| `show_pointer` | — | `void` | 打开原生对话框前恢复鼠标指针显示（macOS 细节） |
| `window_control` | `action: "minimize" \| "toggle-maximize"` | `void` | Windows 用 `WM_SYSCOMMAND` 保留 DWM 动画；其它平台转发窗口方法 |

窗口创建细节（`lib.rs:127-192`）：主窗口按最近保存的尺寸/最大化状态创建并适配显示器工作区，初始 `visible(false)`；`create: false` 由 Rust 端创建；Windows/Linux 无系统装饰由前端菜单栏绘制；设置背景色匹配上次主题避免启动闪烁；4 秒定时器兜底显示窗口，防止前端加载失败后应用无窗可操作。macOS 替换默认 Quit 菜单项，发出 `app:quit-requested` 事件让前端先确认并处理会话关闭，然后退出（`lib.rs:281-315`）。

### 4.10 系统字体与目录查询

- `list_system_fonts` 通过 `fontdb` 扫描系统字体，返回 `FontFamily { name, monospaced, symbols }`，其中 `symbols` 判断字体是否包含 Nerd Font 图标私有区码点，供前端补全终端字体回退（`src-tauri/src/fonts.rs`）。
- `session_cwd`：本地 shell 读取 pty 前台进程组（`tcgetpgrp`）或子进程的 cwd（macOS `proc_pidinfo`、Linux `/proc/<pid>/cwd`）；SSH 通过同一条连接新开 exec 通道运行 `REMOTE_CWD_SCRIPT`，用 `SSH_CONNECTION` 环境变量定位同连接的 shell 并通过 `/proc` 读取前台进程 cwd，输出带 `EDGETERM-CWD ` 标记（`src-tauri/src/session/cwd.rs`）。Windows 本地 shell 尚不支持。

## 5. 会话运行时模型（`session/mod.rs`）

### 5.1 接口与命令

`session` 模块不依赖窗口类型，通过两个 trait 与宿主解耦（`session/mod.rs:37-66`）：

- `EventSink`：`output(id, bytes)`、`state(id, state, message)`、`auth_prompt(&AuthPrompt) -> bool`。
- `ProgressSink`：`send(TransferProgress)`。

`SessionHandle` 包含 `SessionInfo`、命令发送端 `mpsc::Sender<SessionCommand>`、会话编码 `&'static Encoding`、可选串口 owner 线程句柄、关闭取消标记 `close_cancel`、FTP 控制 socket 克隆（`session/mod.rs:208-225`）。

`SessionCommand` 枚举（`session/mod.rs:183-206`）：

- `Write(Vec<u8>)`：普通写入（可经编码层）。
- `WriteConfirmed { data, reply }`：二进制写入，owner 在真正写入并刷新后通过 oneshot 回复，提供传输级反压。
- `Resize { cols, rows }`：窗口大小变化。
- `Sftp { request, reply }`：远程文件系统请求（统一用于 SFTP 和 FTP），返回 `SftpResponse::{Listing, Path, Done}`。
- `QueryCwd { reply }`：查询工作目录。
- `Close`：关闭会话。

`COMMAND_QUEUE = 256` 防止粘贴洪水无限占用内存；单次 `write_text` 最大 `MAX_WRITE_BYTES = 4 MiB`（`session/mod.rs:227-271`）。`reject_unsupported` 对不适用于某协议的会话命令返回明确错误（`session/mod.rs:385`）。

### 5.2 输出泵与状态事件

- 每个会话有 `OutputPump`：聚合读取到的字节，最大 64 KiB 批量输出给 `EventSink`，同时把输出喂给 `Recorder`（`session/mod.rs` 中 `OutputPump` 定义与实现）。`TauriHost` 再把字节 base64 编码为 `session:output` 事件（`host.rs:39-61`）。
- 状态通过 `emit_state` 发送 `session:state`：`connected` 与 `closed`。前端自己请求的关闭（`Close` 命令）不会回发 `closed`；进程自行退出、连接断开或设备失败时才报告 `closed`，可附带说明（如退出状态、shell 命令、串口 `port @ baud`）。各协议实现遵循同一约定（`session/mod.rs:335`，`session/local.rs`、`serial.rs`、`ftp.rs`、`telnet.rs`、`ssh.rs`）。
- 崩溃/退出清理：应用 `RunEvent::Exit` 时调用 `remote_edits.stop_all(app)`；窗口退出/`ExitRequested` 刷新窗口几何（`lib.rs:510-518`）；启动时清理上次遗留的远程编辑临时文件与拖拽暂存文件（`lib.rs:369-374`）。

### 5.3 文本编码

- `session/encoding.rs`：采用 WHATWG 编码注册表解析 profile 的 `encoding` 标签；未知标签以及 UTF-16 回退为 UTF-8，确保终端控制流不被破坏。
- 键盘/粘贴文本通过 `SessionManager::write_text` 用该编码编码；不能映射的字符编码为 `?`（而非 HTML 数字实体）。二进制写入（`write_session_binary`）完全不转换。
- FTP 另有自己的命令/列表编码探测（见 6.5）。

### 5.4 Locale

`session/locale.rs` 负责给本地 shell 和 SSH 会话选择 `LANG`：避免 GUI 启动的 shell 处于 C locale 导致中文文件名显示为 `???`。显式配置优先；自动模式下在可用候选中选择 UTF-8 locale；对 SSH 通过环境请求发送（服务器需接受 `LANG`）。

### 5.5 录制（`session/recording.rs`）

- 每个 `record = true` 的档案每次连接生成独立文件：`<清洗后的档案名>_<YYYYMMDD>_<HHMMSS>.log`，同名秒内加 `_2`、`_3`…（上限 1000 个/秒），Unix 上以 0600 模式 `create_new` 独占创建（`recording.rs:38-45`、`210-248`）。
- 目录：profile 的 `record_dir`（非空）；否则便携模式用 `data/recordings`，常规为「文档/EdgeTerm Recordings」（无文档目录时用主目录）（`recording.rs:47-59`）。
- 内容：PuTTY 风格头行（会话名、协议、地址、开始时间）+ 原始输出字节（含转义序列）+ 结束尾行；只记录输出，不记录键盘输入，因此不回显的密码不会进入录制文件（`recording.rs:1-25`、`97-112`、`186`）。
- 独立写线程：`write` 提交批并等待刷新确认；会话读循环在确认后才继续读取，保证异常退出/强杀时已读输出都已落盘（`recording.rs:120-195`）。写失败记一次日志并停止录制，会话继续。`Drop` 时关闭通道、排空并写尾行、join 写线程。

## 6. 协议实现

### 6.1 本地 Shell（`session/local.rs`）

- 使用 `portable-pty` 打开原生 PTY，尺寸初始为前端给定 `cols`×`rows`，以 `shell_command_line()` 解析命令并在 macOS 上为已知 shell 的单程序命令追加 `-l` 作为 login shell（`login_flag`，`session/local.rs:14-45`）；Linux 不自动加 `-l`。
- 环境：设置 `TERM=xterm-256color`、`COLORTERM=truecolor`、`TERM_PROGRAM=EdgeTerm`、`TERM_PROGRAM_VERSION`、`LANG`（按 locale 逻辑）；`cwd` 为空时用主目录；恢复 `graphics_compat`/`nvidia_quirk` 为本进程注入的环境变量，避免污染终端里的子程序（`session/local.rs:47-130`）。
- 两条线程：PTY 读取线程 + 命令队列线程；支持 `Write`/`WriteConfirmed`/`Resize`/`QueryCwd`/`Close`，不支持 SFTP（`reject_unsupported`）。关闭时终止子进程并 join/等待退出；自发退出发射 `closed` 与退出状态（`session/local.rs:130-242`）。录制器随读取线程结束而关闭。

### 6.2 SSH 与 SFTP（`session/ssh.rs`，约 4758 行）

#### 算法与握手

- 按 profile 的 `legacy_compat` 选择算法列表：现代优先集（KEX、AEAD/CTR 加密、ETM MAC、现代主机密钥）始终在前；兼容模式追加 `LEGACY_KEX`（含 SHA-1 组交换等）、`LEGACY_CIPHERS`（CBC）、`LEGACY_MACS`（SHA-1/ETM）以及 `ssh-rsa` 主机密钥算法，并开启 `lenient_host_key_encoding` 以容纳违反 RFC 4251、带多余前导零的 mpint（`session/ssh.rs:120-260`）。
- 默认参数：`HANDSHAKE_TIMEOUT = 120s`、`AUTH_REPLY_TIMEOUT = 120s`、`CHANNEL_OPEN_TIMEOUT = 60s`、关闭 2s、写入 30s；keepalive 间隔 30s、最多 3 次失败；GEX 最小群 2048 位（`ssh.rs:132-190`）。
- `handshake_failure` 将 russh 错误翻译为可操作提示：列出服务器实际提供的算法，若服务器仅提供兼容模式覆盖的算法则提示开启 "Legacy device compatibility"；检测 RFC 4251 mpint 编码错误并给出同样提示（`ssh.rs:213-280`）。

#### 主机密钥策略（TOFU + 变更拒绝）

- 默认 `~/.ssh/known_hosts`；`Client::check_server_key` 对服务器呈现的密钥/证书调用 `verify_host_identity`（`ssh.rs:286-391`）：
  - 已知主机：与记录比对；证书按 CA 规则校验，不先降级为叶子密钥。
  - 未知主机：采用 OpenSSH `StrictHostKeyChecking=accept-new` 的 trust-on-first-use，将新记录追加写回 `known_hosts`（owner-only 原子写）。
  - 密钥不匹配：拒绝握手，生成 `HostKeyChange`（host、port、key_type、SHA256 指纹、OpenSSH 公钥行、known_hosts 路径、冲突行号、说明）。
  - `known_hosts` 无法读取/解析，或新密钥写入失败：均拒绝握手（`Unverifiable`/`Unrecorded`），不把损坏文件当作「未知主机」而绕过校验。
- 进程内用 `KNOWN_HOSTS_LOCK` 串行化 check-then-learn，防止并发标签页重复追加不同密钥（`ssh.rs:372-375`）。
- 变更上报流程：`connect` 遇到拒绝返回 `ConnectOutcome::HostKeyChanged`；命令层通过 `HostKeyChanges::register` 生成一次性 id（UUID v4，TTL 10 分钟，最多 16 条，最旧淘汰）后返回给前端（`session/host_keys.rs`，`commands/sessions.rs:267-283`）。`accept_host_key(id)` 只按 id 取出后端当时看见的记录，调用 `accept_host_key(host, port, public_key)` 重写该主机在 `known_hosts` 中的记录（替换为精确看见的密钥），成功后 `forget(id)`；失败则保留以便重试。前端永远不能指定 host/port/key。

#### 认证

`authenticate_inner`（`ssh.rs:1525-...`）：

1. 始终先尝试 `none` 认证：既用于获取服务器允许的方法列表，也支持无密码设备（如未设 root 密码的路由器）直接成功。
2. 按 `profile.auth`（缺省 `Password`）执行：
   - `Password`：密码认证；密码尝试上限 `PASSWORD_ATTEMPTS = 3`，已有保存密码失败后可提示用户重新输入。
   - `PublicKey`：加载 `private_key_path`，用 `passphrase` 解密后公钥认证。
   - `Agent`：通过 SSH agent 认证。
   - 服务器要求 `keyboard-interactive` 时进入挑战流程，认证轮次上限 `MAX_AUTH_ROUNDS = 16`。
3. keyboard-interactive 挑战通过 `AuthPrompts`：每个挑战分配一次性 UUID，经 `EventSink::auth_prompt` 发出 `session:auth-prompt`；等待 `answer_auth_prompt` 回答或取消，超时 `ANSWER_TIMEOUT = 180s`；`None` 回答表示取消连接。回答只存在于内存中，不写入 profile/历史；若连接提前放弃或取消，`PromptRegistration` 的 Drop 清理注册表（`session/auth.rs`）。
4. `auth_failure` 按认证类型生成可读错误，连接失败（非取消）由 `open_session` 写入日志（`commands/sessions.rs:35-54`）。

#### 跳板机（ProxyJump）与连接复用

- `jump_chain` 在 Store 保存/加载时校验：跳板 profile 必须是 SSH/SFTP 传输类型，不能循环，最多 8 跳（`store.rs:333`、`MAX_JUMP_HOPS`）。
- `connect_handle` 递归连接跳板链：每一跳完成 TCP+SSH 握手/认证，下一跳通过上一跳的 `direct-tcpip` 通道连接目标 `host:port`，形成端到端隧道（`ssh.rs:1100-1330`）。认证提示中 `address` 标明是哪一跳在提问（`AuthPrompt.address`）。
- 每个跳板/目标的建立受握手超时约束，取消通过 `CancellationToken` 传播。
- `SharedTransport` 封装认证后的 `Handle`、跳板 `Hops` 和登录端点 `Endpoint { username, host, port, jump_profile_id }`。`SshTransports` 以 session id 登记弱引用，`open_session` 的 `reuseSessionId` 仅在同一端点且传输仍存活时复用，否则重新拨号（`ssh.rs:759-1060`，`commands/sessions.rs:60-110`）。这样在 MFA 之后「复制标签页」不会再次触发二次验证。最后一个使用者释放 `Arc` 时异步发送 disconnect 并关闭跳板（`SharedTransport::drop`）。
- 连接中的尝试由 `begin_connect`/`ActiveConnect` 登记取消令牌，`close_session(id, cancel_pending=true)` 可取消握手。

#### SSH Shell 与 SFTP 子系统

- `open_shell`：在已认证传输上打开 session channel，请求 PTY（`pty_terminal_type(profile)`、80×24 初始）、等待成功；请求环境 `COLORTERM=truecolor`、`TERM_PROGRAM=EdgeTerm`，并按 locale 请求 `LANG`（服务器可忽略）；随后启动 shell 并处理 `Write`/`WriteConfirmed`/`Resize`/`Sftp`/`QueryCwd`/`Close`。通道输出经 `OutputPump` 发送并录制；退出时发射 `closed` 附带退出状态（`ssh.rs:1361-1470`，`spawn` 部分）。
- `profile.auto_sftp_enabled()` 控制 SSH shell 是否向 Filer 提供 SFTP；`SshConnection` 懒加载 SFTP 会话（`ensure_sftp`/`ensure_sftp_shared`），打开 `sftp` 子系统前等待服务器接受，子系统握手超时 `SFTP_SUBSYSTEM_TIMEOUT`；旧固件不回应时不会无限等待（`ssh.rs:2249-2297`）。SFTP 健康检查周期与失败会报告 `closed`（`spawn_sftp`）。
- `run_sftp`（`ssh.rs:2305-2425`）将 `SftpRequest` 映射到 `russh_sftp::client::SftpSession`：
  - `Home`：`canonicalize(".")`；`Canonicalize`；`List`（填充 `FileEntry`，权限/owner/group/时间处理，排序）。
  - `Mkdir`、`CreateFile`（不覆盖已有文件）、`Rename`。
  - `Remove`：非递归目录/文件；递归删除前 `is_remote_filesystem_root` 拒绝根/逃逸路径，遍历不跟随符号链接，按条目上报进度并检查取消。
  - `Download`/`DownloadDirectory`/`Upload`/`UploadDirectory`：单文件按块复制并周期上报进度；目录依次规划、创建目录后逐文件传输并合并结果；取消时删除临时文件。
- 文件传输安全由 `session/transfer.rs` 提供：
  - `safe_local_child` 拒绝包含 `/`、`\`、NUL、`.`、`..` 或非普通组件的远端文件名，防止远端利用恶意文件名写出目标目录。
  - `ensure_local_directory` 拒绝穿过本地符号链接或覆盖文件；`validate_local_file_target` 只允许新建或覆盖普通文件，拒绝符号链接/目录。
  - 下载先写入目标同目录的唯一临时文件 `.<name>.edgeterm-<pid>-<uuid>.part`，完成后 `LocalCommit` 将旧文件改名备份、原子替换新文件，失败则恢复备份；提交成功后才删除备份（`transfer.rs:23-170`）。
  - 上传在远端使用 `.<name>.edgeterm-<uuid>.part` 临时名和 `.bak` 备份，再原子替换目标；根目录拒绝删除等规则同样适用于 FTP。
  - `plan_local_upload` 遍历本地目录生成 `UploadPlan`：远端目录先父后子，符号链接文件按目标内容上传，符号链接目录跳过以防环路/越界，socket/FIFO/设备跳过；文件名须有效 UTF-8 且不含分隔符；总大小溢出报错（`transfer.rs:230-330`）。
  - `ProgressReporter` 限制最多每 50 ms 一次进度回调，开始与结束强制更新（`transfer.rs:332-380`）。

### 6.3 Telnet（`session/telnet.rs`）

- 纯字节协议层 `Telnet`：解析/应答 RFC 854 NVT 的 `IAC`（255）、`WILL/WONT/DO/DONT`、`SB … SE` 子协商，处理 `ECHO`、`SGA`、`TTYPE`、`NAWS`、`BINARY` 选项；子协商缓冲上限 256 字节（`telnet.rs:38-75`）。
- 行为贴近 BSD `telnet`（`telnet.rs:9-20`）：
  - 仅在默认 telnet 端口 23 主动发起选项协商；其它端口保持被动，仍会应答服务器发起的协商，避免向 HTTP/SMTP/Redis 等端口首包注入 `IAC` 字节。
  - 服务器未提供回显（`WILL ECHO`）前，启用本地行编辑与本地回显，整行以 CRLF 发送；服务器接管回显后逐键发送。
  - 终端类型 `xterm-256color`；窗口变化以 NAWS 子协商上报（`SessionCommand::Resize`）。
- `AutoLogin`：只在登录提示行（行尾的 `login:`/`username:`/`password:` 等，忽略转义序列，窗口 `LOGIN_WINDOW = 60s` 内）自动键入 profile 的用户名/密码；输入按 Telnet 规则转义并直接走 socket，不经过本地行编辑与回显，避免密码上屏（`telnet.rs:492-667`）。这一能力用于串口/网络设备自动登录。
- 连接超时 15s，`spawn` 单线程拥有 socket，通过命令通道处理输入、NAWS、关闭；读取输出送 `OutputPump`/录制。不支持 SFTP，关闭/EOF 后按约定发 `closed`。

### 6.4 串口（`session/serial.rs`）

- `list_ports()` 枚举 `serialport::available_ports()`，归类为 `usb`/`bluetooth`/`pci`/`unknown`，USB 提供描述（`serial.rs:14-45`）。
- 打开参数：profile 的 `port_name`、`baud_rate`（默认 115200）、数据位（5–8，默认 8）、停止位（1/2，默认 1）、奇偶校验（none/odd/even）、流控（none/software/hardware）；读超时 10 ms，使命令队列（尤其是 XMODEM 块写）能及时响应（`serial.rs:48-103`）。
- 独立 owner 线程独占串口句柄（避免克隆句柄导致设备无法释放）：循环 `try_recv` 处理 `Write`/`WriteConfirmed`（写入并 flush 后回复）、`Resize` 等不支持命令被拒绝、`Close`；轮询读 8 KiB 输出到 `OutputPump`/录制。`close_session` 会 join owner 线程，确保返回前设备句柄已关闭（`serial.rs:105-247`，`commands/sessions.rs` 的关闭逻辑）。

### 6.5 FTP（`session/ftp.rs`）

- 标准被动模式 FTP（suppaftp `FtpStream`），控制连接逐个解析 DNS 地址尝试并用 15s 连接超时；读写超时 60s、`TCP_NODELAY`（`ftp.rs:25-30`、`110-184`）。
- 地址为 IPv6 时使用扩展被动模式（EPSV）；启用 NAT 变通，将服务器 PASV 回复中不可路由地址替换为控制连接对端地址（`ftp.rs:72-93`）。
- 默认值：端口 21，用户名缺省 `anonymous`，匿名密码缺省 `anonymous@`；登录后切换二进制传输模式（`TYPE I`），记录 `PWD` 作为 home（`ftp.rs:44-101`）。
- 编码探测 `FtpEncoding`：首个非 ASCII 字节若为合法 UTF-8 则锁定 UTF-8，否则锁定 GBK（会话内粘性），命令编码与响应/列表解码共用（`ftp.rs:144-177`）。
- 目录列表降级链：服务器支持时用 `MLSD`（解析 `type=cdir`/`pdir` 过滤），遇 500/502 等明确不支持则永久改用 `LIST`（尝试多种解析），仍失败则以 `NLST` + `CWD` 探测目录/文件兜底；条目统一为 `FileEntry` 并排序，FTP 权限不可靠故 `permissions = None`（`ftp.rs:434-600`）。
- `run_ftp` 实现统一 `SftpRequest`（`ftp.rs:250-372`）：
  - `Home` 返回登录时 PWD；`Canonicalize` 通过临时 `CWD` 到目标后读 `PWD`，无论成功与否恢复原 cwd；`List` 切换目录并返回绝对路径列表。
  - `Mkdir`；`CreateFile` 使用 `APPE` 空内容以不截断已有文件（不靠 SIZE 区分缺失与错误）；`Rename`。
  - `Remove`：拒绝递归删除远端根；递归删除按栈后序遍历，链接不展开，按删除条目数上报进度并可取消；进入子目录遍历后恢复 cwd 防止服务器相对路径语义失败。
  - `Download`/`DownloadDirectory`/`Upload`/`UploadDirectory` 与 SFTP 共用 `session/transfer.rs` 的安全落盘/临时文件/备份/进度辅助，固定 1 MiB 缓冲逐个文件复制。
- FTP 没有交互终端：忽略 `Write`/`Resize`；支持 `Sftp` 与 `Close`，其它命令 `reject_unsupported`。Java? 否。`spawn` 在阻塞线程中顺序处理命令；`open_session` 先在阻塞任务中建立控制连接，避免 DNS/登录阻塞异步运行时。关闭时先触发 `close_cancel`，再对克隆的控制 socket 执行 `shutdown` 以唤醒阻塞在服务器响应上的命令，最后尝试 `QUIT`；非前端主动关闭时发射 `closed`（`ftp.rs:186-248`）。

## 7. 事件与 Channel

### 7.1 Tauri 事件（`src-tauri/src/host.rs`, `lib.rs`, `file_promise.rs`, `remote_edit.rs`）

| 事件名 | 载荷 | 发射方/触发时机 | 前端监听 |
| --- | --- | --- | --- |
| `session:output` | `{ id: string, data: string(base64) }` | 会话每批输出（`TauriHost::output`，`host.rs:39-53`） | `onSessionOutput` |
| `session:state` | `{ id: string, state: "connected" \| "closed", message: string \| null }` | 会话建立/自行结束（`host.rs:55-69`） | `onSessionState` |
| `session:auth-prompt` | `AuthPrompt` | SSH keyboard-interactive 一轮挑战（`host.rs:71-79`） | `onAuthPrompt` |
| `remote-edit:state` | `RemoteEditEvent { sessionId, remotePath, name, status: "uploading" \| "synced" \| "error" \| "kept", message }` | 远程编辑监听回传状态（`remote_edit.rs`，`src/api.ts:649-661`） | `onRemoteEditState` |
| `app:quit-requested` | 无 | macOS 菜单 Quit（`lib.rs:309-313`） | `onQuitRequested` |

### 7.2 Channel 回调（由 invoke 调用时传入）

| 通道 | 载荷 | 使用命令 |
| --- | --- | --- |
| `Channel<TransferProgress>` | `{ transferred: u64, total: u64 }` | `sftp_remove`、`sftp_download*`、`sftp_upload*`、`local_remove`、`local_copy_into` |
| `Channel<FileDragOutcome>` | `{ dropped: boolean, error: string \| null }` | `start_file_drag` |
| `Channel<PromisedDragEvent>` | `{kind:"write", token, destination}` / `{kind:"ended", dropped}` / `{kind:"failed", error}` | `start_promised_file_drag`（仅 macOS） |

`TransferProgress` 由 `ProgressReporter` 节流（约 50 ms），`TauriProgress` 将 `ProgressSink::send` 转发到 Tauri `Channel`（`host.rs:85-93`）。

## 8. 本地文件工作流与安全边界

### 8.1 远程编辑（`src-tauri/src/remote_edit.rs`, `commands/local_fs.rs:252-293`）

- 流程：Filer 中的远程文件通过 `remote_edit_path(id, remote, name)` 得到本地临时路径（位于私有临时目录下，Unix 上 0700 权限保护），前端用现有 SFTP 下载接口把文件写入该路径；随后调用 `watch_remote_edit(id, local, remote)` 建立基线并开始 `notify` 文件监听。保存本地文件后，监听线程在 mtime/大小变化去抖后通过该会话的 `SftpRequest::Upload` 写回远端，期间发 `remote-edit:state` 的 `uploading`/`synced`/`error`/`kept` 事件。
- 授权校验 `authorized_local`：只允许对已经分配给该会话/远端路径的临时文件开启监听，防止 WebView 借 `watch_remote_edit` 上传任意本地文件到远端。
- `reuse` 标志表示已存在未变化监听副本时可复用而不重新下载；重新打开正在监听的文件会刷新基线。
- `stop_remote_edits(id)` 停止某会话所有监听；若仍有未上传更改会以 `kept` 结束并保留本地副本。应用启动时 `clean_leftovers()` 清理上次残留，退出时 `stop_all` 结束监听。

### 8.2 拖出文件（`commands/drag_out.rs`, `fs_local.rs:620-746`, `src-tauri/src/file_promise.rs`）

- Windows/Linux：`drag_staging_path(name)` 在 `<temp>/EdgeTerm/drag/` 下分配唯一路径并授予 `TransferAccess::Write`；前端先把远程条目下载到该暂存路径，再调用 `start_file_drag(paths, onEvent)`。拖拽由 `drag` crate 在主线程启动（AppKit/GTK 要求），使用应用 32×32 图标作为预览；结果通过 Channel 返回 `{dropped, error}`。暂存目录不在拖拽结束时立即清空（放置目标可能仍在异步读取），而在下次启动时清理（`lib.rs:369-374`，`fs_local::clean_drag_staging`）。暂存目录以私有权限创建，拒绝符号链接。
- macOS：使用 `start_promised_file_drag(name, isDir, onEvent)` 发起 `NSFilePromiseProvider` 拖拽，不在拖拽开始时下载任何东西。放置目标接受时产生 `write` 事件（携带一次性 `token` 与目标路径 `destination`），前端此时才开始把远端条目下载到 `destination`（前端 Filer 已有的传输 UI/取消能力），完成后调用 `finish_promised_file(token, error)` 把结果交还给等待的接收方；`ended` 表示拖拽结束及是否成功放置，`failed` 表示拖拽无法启动。后端登记并跟踪 promise/token，防止页面伪造任意 promise 写路径（`file_promise.rs`）。

### 8.3 访问控制汇总

| 机制 | 保护对象 | 来源 |
| --- | --- | --- |
| `TransferAccess` | ZMODEM/XMODEM 读写路径；仅来自原生对话框选择或系统拖入；最多 256 条；文件精确、目录递归并区分读/写 | `transfer_access.rs` |
| `LocalScope` | 本地 Filer 创建/重命名/删除/复制目标；仅允许 `local_list` 展示过的目录内；传输可通过 `TransferAccess` 例外 | `local_scope.rs` |
| `checked_absolute` | 来自 WebView 的本地路径必须是绝对路径且不含 `..` 组件 | `local_scope.rs`、`commands/data.rs`、`commands/remote_fs.rs` |
| 临时目录权限 | 远程编辑与拖拽暂存目录 owner-only（Unix 0700），拒绝被符号链接替换 | `fs_local.rs:620-746`、`remote_edit.rs:23-26` |
| `known_hosts` 变更绑定 | 接受变更只按后端一次性 id，密钥内容取自握手当时注册记录 | `session/host_keys.rs`、`commands/sessions.rs:267-283` |
| 认证提示一次性 | 挑战 id 一次性、180s 超时、回答不持久化；取消即中止 | `session/auth.rs` |
| 目录遍历安全 | 递归删除拒绝根；远程下载文件名净化；本地拒绝符号链接目标；上传跳过符号链接目录、跟随文件链接 | `session/transfer.rs`、`fs_local.rs`、`session/ssh.rs`、`session/ftp.rs` |
| 数据文件校验 | 仅 `.edgeterm`、绝对路径无 `..`、≤64 MiB UTF-8、应用标记与格式版本校验、凭据剥离 | `commands/data.rs`、`store.rs` |

## 9. OpenSSH 配置导入（`src-tauri/src/ssh_config.rs`）

- 解析 `~/.ssh/config` 风格文本：`Host` 块、通配符匹配（`*`、`?` 等）、关键字大小写不敏感、首个值生效；`Host *` 作为默认值；`Include` 原地展开文件，限制递归深度 `MAX_INCLUDE_DEPTH = 16`；支持常用令牌展开（`%h`、`%p`、`%r`、`%u` 等，取决于 `Context`）以及引号/参数拆分（`ssh_config.rs:1-475`）。
- 每个别名解析为 `SshConfigEntry`：HostName、Port、User、IdentityFile（默认身份文件候选 `id_ed25519`/`id_ecdsa`/`id_rsa`）、ProxyJump、ForwardAgent 等映射到 `SessionProfile` 字段。
- `ProxyJump` 解析为跳板链：优先匹配已保存的跳板档案；没有则可根据配置创建/复用字面跳板 profile 并建立 `jump_profile_id` 关系；多跳逗号链按顺序连接（`parse_hop`、`literal_hop_profile`、`link_jump`，`ssh_config.rs:549-805`）。
- 预览 `SshConfigPreview` 标注哪些别名已存在；导入时对已存在档案按匹配规则更新（保留合适字段），新别名为 `SessionKind::Ssh` 并放入可选 `group_id` 下；返回 `SshImportSummary` 统计（`ssh_config.rs:494-748`）。导入不携带任何密码/口令。

## 10. 安全不变量与设计要点总结

1. **凭据与公开数据分离**：`sessions.json`、`list_profiles`、导出文件与前端预览中不包含密码/口令；机密只在加密的 `credentials.json` 中，按机器 ID + 用户派生密钥、HKDF-SHA256 + ChaCha20-Poly1305 加密；同用户恶意进程不在防护范围（`store.rs:19-197`、`redact_profile`）。
2. **所有敏感文件 owner-only、原子写入**：配置、凭据、导出、录制、远程编辑、拖拽暂存与 `known_hosts` 写入均避免世界可读；先写临时文件再 fsync+rename，避免中途崩溃留下半截文件；被隔离的损坏文件阻止覆盖原路径。
3. **TOFU 主机密钥 + 变更显式确认**：默认接受新主机并写入 `known_hosts`，但记录不可校验/写入失败都拒绝连接；变更绝不静默接受，必须前端展示指纹后由后端绑定的一次性 id 接受，且重写的是握手时实际看到的密钥。
4. **会话 id 由前端预分配、后端提前登记连接取消**：乐观打开的标签页可以在连接未完成时取消；会话关闭时按协议释放资源（终止子进程、关闭通道/串口 join、FTP socket shutdown、SSH 共享传输引用计数归零后断开并关跳板）。
5. **资源有界**：命令队列 256、单次文本写 4 MiB、ZMODEM 分块 1 MiB、背景图 8 MiB、数据文件 64 MiB、Sender 命令 1000、历史 5000、提示等待 180s、主机密钥变更 TTL 10 分钟/16 条、传输授权 256 条、SSH 跳板 8 跳、握手/认证/通道各级超时、Telnet 子协商 256 字节、录制同秒 1000 文件上限。这些限制防止 WebView 或对端以超大输入/无限流耗尽内存、磁盘或挂起线程。
6. **文件系统写操作的最小授权**：面向 WebView 的路径要么来自原生对话框/系统拖拽（`TransferAccess`），要么位于本应用已展示的目录（`LocalScope`）；本地删除拒绝文件系统根且不跟随符号链接；远程路径不被信任（`safe_local_child`、根删除拒绝、临时文件 + 备份 + 原子替换），防止路径穿越或覆盖链接目标。
7. **协议防御性实现**：Telnet 非 23 端口不主动协商避免探测污染；ssh `known_hosts` 并发加锁；FTP 编码/列表特性随服务器降级但不会把未知权限伪装成权威值；SFTP 子系统握手有超时；所有输出交给前端时以 base64 保持任意字节完整，编码转换集中在文本输入/前端输出，二进制路径不经过转换。
8. **IPC 契约明确**：所有命令在 `lib.rs` 注册，事件名与载荷形状集中在 `host.rs`、`file_promise.rs`、`remote_edit.rs`，前端 `src/api.ts` 一一对应；测试分布于 `src-tauri/src/tests/` 与各模块 `#[cfg(test)]` 单元测试中，覆盖存储、分组、机密、文件、列表、Sender、设置导入、SSH 导入、远程编辑等逻辑。
