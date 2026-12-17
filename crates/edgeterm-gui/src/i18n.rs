//! UI language and translations, ported from `src/i18n.ts` and `src/locales/zh-CN.ts`.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiLanguage {
    En,
    ZhCn,
}

impl UiLanguage {
    pub const ALL: [Self; 2] = [Self::En, Self::ZhCn];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "en" => Some(Self::En),
            "zh-CN" => Some(Self::ZhCn),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    /// Autonomous display name shown in the language menu.
    pub fn label(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::ZhCn => "简体中文",
        }
    }

    fn storage_index(self) -> u8 {
        match self {
            Self::En => 0,
            Self::ZhCn => 1,
        }
    }

    fn from_index(index: u8) -> Self {
        match index {
            1 => Self::ZhCn,
            _ => Self::En,
        }
    }

    /// Detects the system language from the usual POSIX locale variables.
    pub fn detect() -> Self {
        for variable in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(value) = std::env::var(variable) {
                let value = value.to_ascii_lowercase();
                if value.starts_with("zh") {
                    return Self::ZhCn;
                }
                if !value.is_empty() {
                    return Self::En;
                }
            }
        }
        Self::En
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);
static INITIALIZED: AtomicU8 = AtomicU8::new(0);

pub fn set_language(language: UiLanguage) {
    INITIALIZED.store(1, Ordering::Relaxed);
    CURRENT.store(language.storage_index(), Ordering::Relaxed);
}

pub fn language() -> UiLanguage {
    if INITIALIZED.load(Ordering::Relaxed) == 0 {
        let detected = UiLanguage::detect();
        set_language(detected);
        return detected;
    }
    UiLanguage::from_index(CURRENT.load(Ordering::Relaxed))
}

/// Translates `key` under the current language without interpolation.
pub fn tr(key: &str) -> String {
    translate(language(), key, &[])
}

/// Translates `key` and replaces `{name}` placeholders from `params`.
#[allow(dead_code)]
pub fn tr_with(key: &str, params: &[(&str, String)]) -> String {
    translate(language(), key, params)
}

/// Translates `key`, keeping unknown `{name}` placeholders intact.
pub fn translate(language: UiLanguage, key: &str, params: &[(&str, String)]) -> String {
    let mut text = match language {
        UiLanguage::ZhCn => lookup_zh(key).unwrap_or(key).to_owned(),
        UiLanguage::En => key.to_owned(),
    };
    if !params.is_empty() {
        let mut output = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else {
                break;
            };
            let name = &after[..close];
            let replacement = if !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                params
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.as_str())
            } else {
                None
            };
            match replacement {
                Some(value) => {
                    output.push_str(&rest[..open]);
                    output.push_str(value);
                    rest = &after[close + 1..];
                }
                None => {
                    output.push_str(&rest[..=open]);
                    rest = after;
                }
            }
        }
        output.push_str(rest);
        text = output;
    }
    text
}

fn lookup_zh(key: &str) -> Option<&'static str> {
    match key {
        " / " => Some(" / "),
        " and " => Some("、"),
        " and its 1 saved Sender command" => Some("及 1 条已保存的发送器命令"),
        " and its {count} saved Sender commands" => Some("及 {count} 条已保存的发送器命令"),
        " as" => Some("，用户为"),
        " via {name}" => Some("（经 {name}）"),
        " will be removed. This cannot be undone." => Some("将被删除。此操作无法撤销。"),
        " · next in {seconds} s" => Some(" · {seconds} 秒后发送"),
        " · no flow control" => Some(" · 无流控"),
        " · sending…" => Some(" · 发送中…"),
        " · {mode} flow" => Some(" · {mode}流控"),
        "\"{name}\" already exists in this folder" => Some("此文件夹中已存在“{name}”"),
        "\"{name}\" is not a valid {label} name" => Some("“{name}”不是有效的{label}名称"),
        "(S)FTP" => Some("(S)FTP"),
        "(S)FTP Sessions" => Some("(S)FTP 会话"),
        "(S)FTP connection" => Some("(S)FTP 连接"),
        "(deleted session)" => Some("（已删除的会话）"),
        ", " => Some("、"),
        "0 = until stopped" => Some("0 = 一直发送"),
        "0 items" => Some("0 个项目"),
        "1 Sender command" => Some("1 条发送器命令"),
        "1 bit" => Some("1 位"),
        "1 saved Sender command" => Some("1 条已保存的发送器命令"),
        "1 session" => Some("1 个会话"),
        "100% hides the image; lower values show it through the terminal color" => {
            Some("100% 时看不到图片；数值越低，图片越明显")
        }
        "2 bits" => Some("2 位"),
        "A command is repeating on a timer" => Some("有命令正在定时重复发送"),
        "A local file named “{name}” already exists." => Some("本地已存在同名文件“{name}”。"),
        "A local folder named “{name}” already exists." => {
            Some("本地已存在同名文件夹“{name}”。")
        }
        "A picture behind the terminal" => Some("终端背后显示的图片"),
        "A program in" => Some("位于"),
        "A remote file named “{name}” already exists." => Some("远程已存在同名文件“{name}”。"),
        "A remote folder named “{name}” already exists." => {
            Some("远程已存在同名文件夹“{name}”。")
        }
        "A small, fast terminal, SSH, SFTP, FTP and serial client. The installer is tiny, it starts instantly, and it stays out of your way." => {
            Some("小巧快速的终端、SSH、SFTP、FTP 与串口客户端。安装包极小，启动飞快，安静不打扰。")
        }
        "About EdgeTerm" => Some("关于 EdgeTerm"),
        "Accept New Key" => Some("接受新密钥"),
        "Accept only if you expect this — the server was reinstalled, or the address now belongs to a different machine. A changed key can also mean the connection is being intercepted; when in doubt, cancel and compare the fingerprint with" => {
            Some(
                "仅在你确认无误时才接受——服务器可能重装过，或该地址现在属于另一台机器。密钥变更也可能意味着连接正被劫持；如有疑问，请取消，并与以下指纹比对",
            )
        }
        "Accepting…" => Some("接受中…"),
        "Add new sessions to" => Some("将新会话添加到"),
        "All Sessions ({count})" => Some("所有会话（{count}）"),
        "All connections will be disconnected and their terminal output discarded." => {
            Some("所有连接都会断开，其终端输出将被丢弃。")
        }
        "All sessions" => Some("所有会话"),
        "Allow" => Some("允许"),
        "Allow Clipboard Access" => Some("允许访问剪贴板"),
        "Already in this folder" => Some("已在该文件夹中"),
        "Always allow programs to set the clipboard" => Some("始终允许程序设置剪贴板"),
        "Answers are sent to the server for this login only; EdgeTerm never stores them." => {
            Some("回答仅用于本次登录发送给服务器；EdgeTerm 不会保存它们。")
        }
        "Applications" => Some("应用程序"),
        "Apply" => Some("应用"),
        "Ascending" => Some("升序"),
        "Ask" => Some("每次询问"),
        "Ask on connect" => Some("连接时询问"),
        "Auth" => Some("认证"),
        "Authentication" => Some("认证"),
        "Automatic" => Some("自动"),
        "Background image" => Some("背景图片"),
        "Background image file" => Some("背景图片文件"),
        "Background opacity" => Some("背景不透明度"),
        "Background opacity percent" => Some("背景不透明度百分比"),
        "Backspace sends" => Some("退格键发送"),
        "Bar" => Some("竖线"),
        "Baud rate" => Some("波特率"),
        "Baud rate must be a positive whole number up to 4294967295." => {
            Some("波特率必须是不超过 4294967295 的正整数。")
        }
        "Blink" => Some("闪烁"),
        "Block" => Some("方块"),
        "Bottom" => Some("底部"),
        "Buffer" => Some("缓冲区"),
        "Buffer font" => Some("终端字体"),
        "Buffer font size" => Some("终端字号"),
        "Busy — wait for the current transfer to finish" => Some("正忙——请等待当前传输结束"),
        "CRLF (\\r\\n)" => Some("CRLF（\\r\\n）"),
        "Cancel" => Some("取消"),
        "Cancel Transfer" => Some("取消传输"),
        "Cancel: {name}" => Some("取消 {name}"),
        "Cancelled" => Some("已取消"),
        "Check for Updates…" => Some("检查更新…"),
        "Checking GitHub Releases for the latest version…" => {
            Some("正在检查 GitHub Releases 获取最新版本…")
        }
        "Choose Image…" => Some("选择图片…"),
        "Choose a background image" => Some("选择背景图片"),
        "Choose a detected COM or TTY device." => Some("请选择检测到的 COM 或 TTY 设备。"),
        "Choose a folder" => Some("选择文件夹"),
        "Choose at least one host." => Some("请至少选择一台主机。"),
        "Clear" => Some("清除"),
        "Clear Buffer" => Some("清空缓冲区"),
        "Clear Command History" => Some("清除命令历史"),
        "Clear Command History…" => Some("清除命令历史…"),
        "Clear command" => Some("清空命令"),
        "Clear the screen and scrollback" => Some("清屏并清空回滚缓冲"),
        "Close" => Some("关闭"),
        "Close All" => Some("全部关闭"),
        "Close Others" => Some("关闭其他"),
        "Close Pane" => Some("关闭窗格"),
        "Close Session" => Some("关闭会话"),
        "Close search" => Some("关闭搜索"),
        "Close session" => Some("关闭会话"),
        "Close the current tab" => Some("关闭当前标签页"),
        "Close tmux Pane" => Some("关闭 tmux 窗格"),
        "Close tmux pane {pane}? The program running in it will be terminated. Use Detach to keep all programs running." => {
            Some("关闭 tmux 窗格 {pane}？其中运行的程序将被终止。如需保留所有程序，请使用“分离”。")
        }
        "Close to the Left" => Some("关闭左侧标签"),
        "Close to the Right" => Some("关闭右侧标签"),
        "Close {count} Sessions" => Some("关闭 {count} 个会话"),
        "Closing and recording" => Some("关闭与录制"),
        "Collapse Sender" => Some("折叠发送器"),
        "Color" => Some("颜色"),
        "Command Suggestions" => Some("命令建议"),
        "Common baud rates" => Some("常用波特率"),
        "Compatibility mode" => Some("兼容模式"),
        "Complete" => Some("已完成"),
        "Confirm Before Quitting" => Some("退出前确认"),
        "Confirm before closing a session" => Some("关闭会话前确认"),
        "Connect" => Some("连接"),
        "Connect SFTP automatically (browse this server's files in the Filer)" => {
            Some("自动连接 SFTP（在文件浏览器中浏览此服务器的文件）")
        }
        "Connect through a saved SSH session (ProxyJump) to reach a host that is only visible from its network." => {
            Some("通过已保存的 SSH 会话（ProxyJump）中转，访问仅在其网络内可见的主机。")
        }
        "Connected sessions will be disconnected and their terminal output discarded; connection attempts will be cancelled." => {
            Some("已连接的会话会断开，其终端输出将被丢弃；连接尝试将被取消。")
        }
        "Connecting to {protocol}…" => Some("正在连接 {protocol}…"),
        "Connecting…" => Some("连接中…"),
        "Connection closed. Reconnect, then run tmux -CC attach to restore this workspace." => {
            Some("连接已关闭。请重新连接，然后运行 tmux -CC attach 恢复此工作区。")
        }
        "Connects to" => Some("连接到"),
        "Continue" => Some("继续"),
        "Continue editing" => Some("继续编辑"),
        "Copied" => Some("已复制"),
        "Copy" => Some("复制"),
        "Copy Folder Path" => Some("复制文件夹路径"),
        "Copy Name" => Some("复制名称"),
        "Copy Names" => Some("复制名称"),
        "Copy Path" => Some("复制路径"),
        "Copy Paths" => Some("复制路径"),
        "Copy cancelled" => Some("复制已取消"),
        "Copy complete" => Some("复制完成"),
        "Copy details" => Some("复制详情"),
        "Copy failed" => Some("复制失败"),
        "Copy failed: {message}" => Some("复制失败：{message}"),
        "Copy on Select" => Some("选中即复制"),
        "Copy or Paste" => Some("复制或粘贴"),
        "Copy the terminal selection" => Some("复制终端选中内容"),
        "Copying" => Some("复制中"),
        "Could not drag {name}: {error}" => Some("无法拖动 {name}：{error}"),
        "Create" => Some("创建"),
        "Current Session" => Some("当前会话"),
        "Cursor" => Some("光标"),
        "Cursor style" => Some("光标样式"),
        "Dark" => Some("深色"),
        "Dark (serialX)" => Some("深色 (serialX)"),
        "Data bits" => Some("数据位"),
        "Default folder" => Some("默认文件夹"),
        "Delete" => Some("删除"),
        "Delete File" => Some("删除文件"),
        "Delete Folder" => Some("删除文件夹"),
        "Delete Group" => Some("删除分组"),
        "Delete Group…" => Some("删除分组…"),
        "Delete Link" => Some("删除链接"),
        "Delete Session" => Some("删除会话"),
        "Delete cancelled" => Some("删除已取消"),
        "Delete complete" => Some("删除完成"),
        "Delete failed" => Some("删除失败"),
        "Delete local folder “{name}” and everything inside it?" => {
            Some("删除本地文件夹“{name}”及其中的全部内容？")
        }
        "Delete local item" => Some("删除本地项"),
        "Delete remote folder “{name}” and everything inside it?" => {
            Some("删除远程文件夹“{name}”及其中的全部内容？")
        }
        "Delete remote item" => Some("删除远程项"),
        "Delete remote {name}?" => Some("删除远程 {name}？"),
        "Delete the group \"{name}\" and everything in it? {consequence}" => {
            Some("删除分组“{name}”及其中的全部内容？{consequence}")
        }
        "Delete the recorded command history used for inline suggestions?" => {
            Some("删除用于行内建议的已记录命令历史？")
        }
        "Delete {count} Items" => Some("删除 {count} 个项目"),
        "Delete {count} Items…" => Some("删除 {count} 个项目…"),
        "Delete {count} items?" => Some("删除 {count} 个项目？"),
        "Delete {type} “{name}”?" => Some("删除{type}“{name}”？"),
        "Delete…" => Some("删除…"),
        "Deleting" => Some("删除中"),
        "Deny" => Some("拒绝"),
        "Descending" => Some("降序"),
        "Detach" => Some("分离"),
        "Device port" => Some("设备端口"),
        "Directory" => Some("目录"),
        "Disconnect" => Some("断开"),
        "Disconnect Session" => Some("断开会话"),
        "Display Settings" => Some("显示设置"),
        "Display Settings…" => Some("显示设置…"),
        "Dock {dock}" => Some("停靠到{dock}"),
        "Don’t warn me again" => Some("不再提醒"),
        "Download" => Some("下载"),
        "Download and Install" => Some("下载并安装"),
        "Download cancelled" => Some("下载已取消"),
        "Download complete" => Some("下载完成"),
        "Download failed" => Some("下载失败"),
        "Download file or folder" => Some("下载文件或文件夹"),
        "Download selected {protocol} file or folder" => Some("下载选中的 {protocol} 文件或文件夹"),
        "Download {count} Items…" => Some("下载 {count} 项…"),
        "Download {count} items" => Some("下载 {count} 项"),
        "Download {count} items into…" => Some("下载 {count} 项到…"),
        "Download {count} selected {protocol} items" => Some("下载 {count} 个选中的 {protocol} 项"),
        "Downloading" => Some("下载中"),
        "Downloading EdgeTerm {version}…" => Some("正在下载 EdgeTerm {version}…"),
        "Download…" => Some("下载…"),
        "Drop files or folders to copy here" => Some("将文件或文件夹拖到这里复制"),
        "Drop files or folders to upload" => Some("将文件或文件夹拖到这里上传"),
        "Duplicate" => Some("创建副本"),
        "Duplicate Tab" => Some("复制当前标签"),
        "Each connection starts a new file, named {file}." => {
            Some("每次连接都会新建一个文件，名为 {file}。")
        }
        "EdgeTerm Is Up to Date" => Some("EdgeTerm 已是最新版本"),
        "EdgeTerm hit an unexpected error" => Some("EdgeTerm 遇到了意外错误"),
        "EdgeTerm will download the signed update, install it, and restart. Active terminal connections will be closed." => {
            Some("EdgeTerm 将下载经签名的更新包并安装，然后重启。活动的终端连接将被关闭。")
        }
        "Edit" => Some("编辑"),
        "Edit Session" => Some("编辑会话"),
        "Edit…" => Some("编辑…"),
        "Encoding" => Some("编码"),
        "Ending" => Some("行尾"),
        "Enter a group name." => Some("请输入分组名称。"),
        "Even (E)" => Some("偶校验 (E)"),
        "Every" => Some("间隔"),
        "Every line after the first runs as its own command." => {
            Some("第一行之后的每一行都会作为独立命令执行。")
        }
        "Everywhere" => Some("所有位置"),
        "Expand Sender" => Some("展开发送器"),
        "Export EdgeTerm Sessions" => Some("导出 EdgeTerm 会话"),
        "Export EdgeTerm Settings" => Some("导出 EdgeTerm 设置"),
        "Export Failed" => Some("导出失败"),
        "Export Sessions…" => Some("导出会话…"),
        "Export Settings…" => Some("导出设置…"),
        "Export failed: {error}" => Some("导出失败：{error}"),
        "FTP Sessions" => Some("FTP 会话"),
        "FTP · passive mode · unencrypted" => Some("FTP · 被动模式 · 未加密"),
        "Failed" => Some("失败"),
        "Failed to delete group" => Some("删除分组失败"),
        "Failed to duplicate session" => Some("创建会话副本失败"),
        "Failed to move session" => Some("移动会话失败"),
        "File" => Some("文件"),
        "File Transfer" => Some("文件传输"),
        "File actions" => Some("文件操作"),
        "File transfer" => Some("文件传输"),
        "File transfer actions" => Some("文件传输操作"),
        "Filer" => Some("文件"),
        "Filer, Session, and Sender panels" => Some("文件、会话与发送器面板"),
        "Files with the same names will be replaced and folders merged." => {
            Some("同名文件将被覆盖，文件夹将合并。")
        }
        "Fill" => Some("铺满"),
        "Filter sessions" => Some("筛选会话"),
        "Find" => Some("查找"),
        "Find Next" => Some("查找下一个"),
        "Find a saved command" => Some("查找已保存的命令"),
        "Find in Selection" => Some("在选定范围内查找"),
        "Find in buffer" => Some("在缓冲区中查找"),
        "Find saved command" => Some("查找已保存的命令"),
        "Find…" => Some("查找…"),
        "Fit" => Some("完整显示"),
        "Fixed" => Some("固定"),
        "Flow control" => Some("流控"),
        "Focus the pane after this one" => Some("聚焦下一个窗格"),
        "Focus the pane before this one" => Some("聚焦上一个窗格"),
        "Folder" => Some("文件夹"),
        "Group" => Some("分组"),
        "Group name" => Some("分组名称"),
        "Group “{path}”" => Some("分组“{path}”"),
        "Help" => Some("帮助"),
        "Hide {panel}" => Some("隐藏“{panel}”面板"),
        "Home" => Some("主目录"),
        "Home directory" => Some("主目录"),
        "Host" => Some("主机"),
        "Host Key Changed" => Some("主机密钥已变更"),
        "Hosts" => Some("主机"),
        "Hosts already saved start unchecked; checking one updates that session’s host, port and user from the file. A single jump host comes along; a multi-hop ProxyJump is not imported. Passwords are never in the file, so imported sessions ask for theirs." => {
            Some(
                "已保存的主机默认不勾选；勾选后会用文件中的主机、端口和用户更新对应会话。单个跳板机会一并导入；多跳 ProxyJump 不会导入。文件中不含密码，导入的会话会再次询问。",
            )
        }
        "How the picture fills the terminal area" => Some("图片如何填充终端区域"),
        "Identity and protocol" => Some("身份与协议"),
        "Image fit" => Some("图片填充"),
        "Image selected" => Some("已选择图片"),
        "Images" => Some("图片"),
        "Import" => Some("导入"),
        "Import EdgeTerm Sessions" => Some("导入 EdgeTerm 会话"),
        "Import EdgeTerm Settings" => Some("导入 EdgeTerm 设置"),
        "Import Failed" => Some("导入失败"),
        "Import OpenSSH Config" => Some("导入 OpenSSH 配置"),
        "Import OpenSSH Config…" => Some("导入 OpenSSH 配置…"),
        "Import Sessions" => Some("导入会话"),
        "Import Sessions…" => Some("导入会话…"),
        "Import Settings" => Some("导入设置"),
        "Import Settings…" => Some("导入设置…"),
        "Import failed: {error}" => Some("导入失败：{error}"),
        "Import settings from “{path}”?\n\nSettings in the file replace the current ones; saved sessions are not affected." => {
            Some("从“{path}”导入设置？\n\n文件中的设置会替换当前设置；已保存的会话不受影响。")
        }
        "Import {summary} from “{path}”?\n\nEntries with the same id replace the local ones; nothing else is removed. Data files never contain passwords. A same-id entry keeps its saved secret only when the host, user, protocol and authentication are unchanged; otherwise you must enter it again." => {
            Some(
                "从“{path}”导入 {summary}？\n\n相同 id 的条目会替换本地条目，其余内容不会移除。数据文件不含密码。只有主机、用户、协议和认证方式均未变化时，同 id 条目才会保留已保存的密钥；否则需要重新输入。",
            )
        }
        "In" => Some("位于："),
        "Installed: {version}" => Some("当前版本：{version}"),
        "Installing EdgeTerm {version} and restarting…" => {
            Some("正在安装 EdgeTerm {version} 并重启…")
        }
        "Interface font" => Some("界面字体"),
        "Invalid regex" => Some("无效的正则表达式"),
        "It contains no sessions." => Some("其中没有会话。"),
        "Its subgroups, {contents} will be deleted with it. This cannot be undone." => {
            Some("其子分组与 {contents} 将一并删除。此操作无法撤销。")
        }
        "Jump host" => Some("跳板机"),
        "Jump to the next match" => Some("跳到下一个匹配项"),
        "Keyboard Shortcuts" => Some("键盘快捷键"),
        "Keyboard Shortcuts…" => Some("键盘快捷键…"),
        "LF (\\n)" => Some("LF（\\n）"),
        "Language" => Some("语言"),
        "Later" => Some("稍后"),
        "Latest: {version}" => Some("最新版本：{version}"),
        "Left" => Some("左侧"),
        "Legacy device compatibility (SHA-1 kex, CBC, ssh-rsa, non-standard host keys)" => {
            Some("老旧设备兼容（SHA-1 密钥交换、CBC、ssh-rsa、非标准主机密钥编码）")
        }
        "Light" => Some("浅色"),
        "Light (serialX)" => Some("浅色 (serialX)"),
        "Line Number Only" => Some("仅行号"),
        "Line ending" => Some("换行符"),
        "Link" => Some("链接"),
        "Loading saved commands…" => Some("正在加载已保存的命令…"),
        "Loading tmux windows…" => Some("正在加载 tmux 窗口…"),
        "Loading…" => Some("加载中…"),
        "Local Computer" => Some("本地计算机"),
        "Local data needs recovery" => Some("本地数据需要恢复"),
        "Local file list. Drop files or folders here to copy them into this folder, or drag an entry out of the window." => {
            Some("本地文件列表。将文件或文件夹拖到这里复制进该文件夹，或将条目拖出窗口。")
        }
        "Local shell" => Some("本地 Shell"),
        "Locale" => Some("语言环境"),
        "Locale must be a locale name such as en_US.UTF-8 or C.UTF-8." => {
            Some("语言环境必须是形如 en_US.UTF-8 或 C.UTF-8 的名称。")
        }
        "Long Text" => Some("长文本"),
        "Made by miskin ·" => Some("由 miskin 开发 ·"),
        "Match Case" => Some("区分大小写"),
        "Match Whole Word" => Some("全字匹配"),
        "Maximize" => Some("最大化"),
        "Menus, tabs, panels and dialogs" => Some("菜单、标签页、面板与对话框"),
        "Merge" => Some("合并"),
        "Merge into local folder “{name}”? Existing files with the same names will be replaced." => {
            Some("合并到本地文件夹“{name}”？同名文件将被覆盖。")
        }
        "Merge into remote folder “{name}”? Existing files with the same names will be replaced." => {
            Some("合并到远程文件夹“{name}”？同名文件将被覆盖。")
        }
        "Minimize" => Some("最小化"),
        "Mode {mode}" => Some("权限 {mode}"),
        "Modified" => Some("修改时间"),
        "More" => Some("更多"),
        "Move to Group" => Some("移动到分组"),
        "Name" => Some("名称"),
        "New" => Some("新建"),
        "New File…" => Some("新建文件…"),
        "New Folder…" => Some("新建文件夹…"),
        "New Group" => Some("新建分组"),
        "New Group…" => Some("新建分组…"),
        "New Session" => Some("新建会话"),
        "New Session…" => Some("新建会话…"),
        "New Subgroup" => Some("新建子分组"),
        "New Subgroup…" => Some("新建子分组…"),
        "New file" => Some("新文件"),
        "New file name" => Some("新文件名"),
        "New folder" => Some("新文件夹"),
        "New folder name" => Some("新文件夹名"),
        "New key" => Some("新密钥"),
        "New local folder" => Some("新建本地文件夹"),
        "New local folder name" => Some("新本地文件夹名"),
        "New remote folder" => Some("新建远程文件夹"),
        "New remote folder name" => Some("新远程文件夹名"),
        "New session" => Some("新建会话"),
        "New tmux Window" => Some("新建 tmux 窗口"),
        "Next Pane" => Some("下一个窗格"),
        "Next Session" => Some("下一个会话"),
        "Next match" => Some("下一个匹配"),
        "Next page" => Some("下一页"),
        "No Gutter" => Some("不显示"),
        "No active session" => Some("没有活动会话"),
        "No folder is open yet" => Some("尚未打开文件夹"),
        "No groups yet" => Some("暂无分组"),
        "No matching commands" => Some("没有匹配的命令"),
        "No results" => Some("无结果"),
        "No saved commands apply to this session; they are listed under the sessions, groups or kinds they were saved to." => {
            Some("此会话没有适用的已保存命令；命令按其保存位置（会话、分组或类型）列出。")
        }
        "No selection" => Some("没有选定范围"),
        "No serial ports detected. Refresh to scan again." => {
            Some("未检测到串口，刷新后重新扫描。")
        }
        "No sessions match “{filter}”." => Some("没有会话匹配“{filter}”。"),
        "None" => Some("无"),
        "None (N)" => Some("无 (N)"),
        "None — connect directly" => Some("无——直接连接"),
        "Number of sends, 0 for until stopped" => Some("发送次数，0 表示一直发送"),
        "OK" => Some("确定"),
        "Odd (O)" => Some("奇校验 (O)"),
        "Off" => Some("关闭"),
        "On" => Some("开启"),
        "Only the link itself is removed; what it points to is left alone. This cannot be undone." => {
            Some("只删除链接本身，不会影响其指向的内容。此操作无法撤销。")
        }
        "Open" => Some("打开"),
        "Open Download Page" => Some("打开下载页"),
        "Open With" => Some("打开方式"),
        "Open With…" => Some("打开方式…"),
        "Open a drive to copy files into" => Some("打开一个磁盘以复制文件"),
        "Open a new session, or pick one from the Session panel." => {
            Some("打开新会话，或从会话面板中选择。")
        }
        "Open the current session's profile again in a pane below" => {
            Some("在下方窗格中用当前会话的配置再开一个")
        }
        "Open the current session's profile again in a pane to the right" => {
            Some("在右侧窗格中用当前会话的配置再开一个")
        }
        "Open the new-session dialog" => Some("打开新建会话对话框"),
        "Open “{name}” with…" => Some("用其他方式打开“{name}”…"),
        "Optional" => Some("可选"),
        "Optional for anonymous FTP" => Some("匿名 FTP 可留空"),
        "Other…" => Some("其他…"),
        "Panel Layout" => Some("面板布局"),
        "Panel font size" => Some("面板字号"),
        "Panels" => Some("面板"),
        "Parent folder" => Some("上级文件夹"),
        "Parity" => Some("校验位"),
        "Passphrase" => Some("私钥口令"),
        "Password" => Some("密码"),
        "Paste" => Some("粘贴"),
        "Paste failed: {message}" => Some("粘贴失败：{message}"),
        "Paste the clipboard into the terminal" => Some("粘贴剪贴板内容到终端"),
        "Point the Filer at the shell's directory" => Some("让文件面板定位到 shell 所在目录"),
        "Port" => Some("端口"),
        "Port 23 opens with the usual telnet negotiation. On any other port the connection stays plain until the server negotiates, so text services such as HTTP or SMTP can be tested too; lines are edited and echoed locally until the server echoes them itself." => {
            Some(
                "端口 23 会进行常规 Telnet 协商；其他端口将保持明文连接，直到服务器发起协商，因此也可用来测试 HTTP、SMTP 等文本服务；在服务器自己回显之前，输入的行会在本地编辑并回显。",
            )
        }
        "Press" => Some("按"),
        "Press Enter to reconnect." => Some("按 Enter 重新连接。"),
        "Press Enter to retry." => Some("按 Enter 重试。"),
        "Press keys…" => Some("请按下组合键…"),
        "Press the combination, or Esc to keep the current one." => {
            Some("按下组合键，或按 Esc 保留当前设置。")
        }
        "Previous Pane" => Some("上一个窗格"),
        "Previous Session" => Some("上一个会话"),
        "Previous match" => Some("上一个匹配"),
        "Previous page" => Some("上一页"),
        "Private key" => Some("私钥"),
        "Process and working directory" => Some("进程与工作目录"),
        "Programs Can Set Clipboard" => Some("程序可设置剪贴板"),
        "Protocol" => Some("协议"),
        "Public key" => Some("公钥"),
        "Quit" => Some("退出"),
        "Quit EdgeTerm" => Some("退出 EdgeTerm"),
        "Quit with" => Some("退出将关闭"),
        "RTS/CTS (hardware)" => Some("RTS/CTS（硬件）"),
        "Receive via XMODEM…" => Some("通过 XMODEM 接收…"),
        "Receive via {protocol}" => Some("通过 {protocol} 接收"),
        "Reconnect" => Some("重新连接"),
        "Reconnect Session" => Some("重连会话"),
        "Record this session's output to a file" => Some("将此会话的输出录制到文件"),
        "Recorded in" => Some("记录于"),
        "Recording folder" => Some("录制文件夹"),
        "Refresh" => Some("刷新"),
        "Refresh serial ports" => Some("刷新串口"),
        "Refusing to replace local symlink “{name}”." => Some("拒绝替换本地符号链接“{name}”。"),
        "Release notes" => Some("更新说明"),
        "Remote shell" => Some("远程 Shell"),
        "Remove" => Some("移除"),
        "Remove shortcut" => Some("移除快捷键"),
        "Remove the {label} shortcut" => Some("移除 {label} 的快捷键"),
        "Rename" => Some("重命名"),
        "Rename Group" => Some("重命名分组"),
        "Rename Group…" => Some("重命名分组…"),
        "Rename local item" => Some("重命名本地项"),
        "Rename remote item" => Some("重命名远程项"),
        "Repeat" => Some("重复"),
        "Repeat on a timer" => Some("定时重复发送"),
        "Repeating" => Some("重复中"),
        "Repeating {text} · click to stop" => Some("正在重复发送 {text} · 点击停止"),
        "Replace" => Some("替换"),
        "Replace local file “{name}”?" => Some("替换本地文件“{name}”？"),
        "Replace remote file “{name}”?" => Some("替换远程文件“{name}”？"),
        "Reset Defaults" => Some("恢复默认"),
        "Reset Panel Layout" => Some("重置面板布局"),
        "Response" => Some("响应"),
        "Restore" => Some("恢复"),
        "Restore Default Settings" => Some("恢复默认设置"),
        "Restore Default Settings…" => Some("恢复默认设置…"),
        "Restore Down" => Some("向下还原"),
        "Restore panel visibility and layout, timestamp and line display, theme, font sizes, scrollback, command suggestions, keyboard shortcuts, mouse copy / paste, compatibility mode, and the confirmation prompts to their defaults?" => {
            Some(
                "将面板显示与布局、时间戳与行号显示、主题、字号、回滚行数、命令建议、键盘快捷键、鼠标复制/粘贴、兼容模式以及各项确认弹窗恢复为默认值？",
            )
        }
        "Reveal Working Directory" => Some("显示工作目录"),
        "Reveal Working Directory in Filer" => Some("在文件面板中显示工作目录"),
        "Right" => Some("右侧"),
        "Right Click" => Some("鼠标右键"),
        "Right-click a heading in the Session panel to create groups." => {
            Some("在会话面板中右键标题即可创建分组。")
        }
        "Right-click to add a group" => Some("右键添加分组"),
        "Run command" => Some("运行命令"),
        "Run command (Enter)" => Some("运行命令（Enter）"),
        "SFTP Sessions" => Some("SFTP 会话"),
        "SFTP stays off for legacy devices because their SFTP subsystem may hang or be missing. Tick the box above to browse the server's files anyway." => {
            Some(
                "老旧设备的 SFTP 默认关闭，因为其 SFTP 子系统可能挂起或不存在。若仍要浏览服务器文件，请勾选上面的选项。",
            )
        }
        "SFTP · encrypted file transfer over SSH" => Some("SFTP · 基于 SSH 的加密文件传输"),
        "SSH / Telnet" => Some("SSH / Telnet"),
        "SSH / Telnet Sessions" => Some("SSH / Telnet 会话"),
        "SSH Sessions" => Some("SSH 会话"),
        "SSH Sessions (no group)" => Some("SSH 会话（未分组）"),
        "SSH agent" => Some("SSH 代理"),
        "SSH connection" => Some("SSH 连接"),
        "Save" => Some("保存"),
        "Save Session" => Some("保存会话"),
        "Save Session…" => Some("保存会话…"),
        "Save a command to add it here." => Some("保存一条命令后它会显示在这里。"),
        "Save and list under" => Some("保存并列于"),
        "Save folder “{name}” into…" => Some("将文件夹“{name}”保存到…"),
        "Save the command — asks where to list it" => Some("保存命令——将询问保存位置"),
        "Saved command tag name" => Some("已保存命令的标签名"),
        "Saved commands" => Some("已保存的命令"),
        "Saving…" => Some("正在保存…"),
        "Scope" => Some("作用范围"),
        "Scroll Left" => Some("向左滚动"),
        "Scroll Right" => Some("向右滚动"),
        "Scrollback" => Some("回滚"),
        "Search" => Some("搜索"),
        "Search the terminal buffer" => Some("在终端缓冲区中搜索"),
        "Seconds between sends" => Some("发送间隔秒数"),
        "Select All" => Some("全选"),
        "Select a common value or enter any custom positive integer." => {
            Some("可选择常用值，或输入任意自定义正整数。")
        }
        "Select a port…" => Some("选择端口…"),
        "Select all hosts" => Some("全选主机"),
        "Select local items to upload or {protocol} items to download; {modifier}-click or Shift-click selects several." => {
            Some(
                "选择要上传的本地项或要下载的 {protocol} 项；按住 {modifier} 或 Shift 点击可选择多项。",
            )
        }
        "Select the tab on the left" => Some("选择左侧的标签页"),
        "Select the tab on the right" => Some("选择右侧的标签页"),
        "Select the whole terminal buffer" => Some("选中整个终端缓冲区"),
        "Send Repeatedly" => Some("定时发送"),
        "Send via XMODEM-1K…" => Some("通过 XMODEM-1K 发送…"),
        "Send via XMODEM…" => Some("通过 XMODEM 发送…"),
        "Send via {protocol}" => Some("通过 {protocol} 发送"),
        "Send {name}: {text}" => Some("发送 {name}：{text}"),
        "Sender" => Some("发送器"),
        "Sender targets" => Some("发送器目标"),
        "Sending…" => Some("发送中…"),
        "Sends the command to the chosen targets on a timer, e.g. to keep a session alive." => {
            Some("按设定间隔向所选目标重复发送命令，例如用于保持会话活跃。")
        }
        "Serial" => Some("串口"),
        "Serial Sessions" => Some("串口会话"),
        "Serial connection" => Some("串口连接"),
        "Server and authentication" => Some("服务器与认证"),
        "Session" => Some("会话"),
        "Session behavior" => Some("会话行为"),
        "Session color" => Some("会话颜色"),
        "Session disconnected — reconnect to browse and upload files" => {
            Some("会话已断开——重连后可浏览和上传文件")
        }
        "Session “{name}”" => Some("会话“{name}”"),
        "Shape of the terminal cursor" => Some("终端光标的形状"),
        "Shell" => Some("Shell"),
        "Shell Sessions" => Some("Shell 会话"),
        "Show Menu" => Some("显示菜单"),
        "Show or hide the bottom panel" => Some("显示或隐藏底部面板"),
        "Show or hide the left panel" => Some("显示或隐藏左侧面板"),
        "Show or hide the right panel" => Some("显示或隐藏右侧面板"),
        "Show saved commands in one row" => Some("在一行内显示已保存的命令"),
        "Showing 100 of {count}; type to narrow" => {
            Some("共 {count} 条，显示前 100 条；输入以筛选")
        }
        "Signing in to" => Some("正在登录"),
        "Size" => Some("大小"),
        "Software Update" => Some("软件更新"),
        "Sort by" => Some("排序方式"),
        "Sort by {key}" => Some("按{key}排序"),
        "Sort by {key} ({direction})" => Some("按{key}排序（{direction}）"),
        "Sort by {key} ({direction}); folders first" => {
            Some("按{key}排序（{direction}）；文件夹始终置顶")
        }
        "Sort by {key}, {direction}" => Some("按{key}排序，{direction}"),
        "Sort files" => Some("文件排序"),
        "Split Down" => Some("向下分屏"),
        "Split Right" => Some("向右分屏"),
        "Split tmux Pane Down" => Some("向下拆分 tmux 窗格"),
        "Split tmux Pane Right" => Some("向右拆分 tmux 窗格"),
        "Standard FTP sends credentials and file contents without encryption. Use it only on a trusted network — choose SFTP when transport security is required." => {
            Some(
                "标准 FTP 以明文发送凭据和文件内容。请仅在可信网络使用；需要传输安全时请选择 SFTP。",
            )
        }
        "Start" => Some("开始"),
        "Stop" => Some("停止"),
        "Stop after the current line" => Some("发送完当前行后停止"),
        "Stop bits" => Some("停止位"),
        "Stop repeat" => Some("停止重复"),
        "Stop sending" => Some("停止发送"),
        "Switch to tab N" => Some("切换到第 N 个标签页"),
        "Sync cancelled" => Some("同步已取消"),
        "Sync failed" => Some("同步失败"),
        "Sync {name}: {message}" => Some("同步 {name}：{message}"),
        "Synced" => Some("已同步"),
        "Syncing" => Some("同步中"),
        "System default" => Some("系统默认"),
        "Tag name (optional)" => Some("标签名（可选）"),
        "Targets" => Some("目标"),
        "Telnet Sessions" => Some("Telnet 会话"),
        "Telnet connection" => Some("Telnet 连接"),
        "Telnet sends everything you type, passwords included, without encryption. Use it only on a trusted network — choose SSH when the device supports it." => {
            Some(
                "Telnet 会明文发送你输入的全部内容（包括密码）。请仅在可信网络使用；设备支持时请选择 SSH。",
            )
        }
        "Telnet · login typed at the server's prompt · unencrypted" => {
            Some("Telnet · 在服务器提示符处输入登录信息 · 未加密")
        }
        "Terminal folder" => Some("终端文件夹"),
        "Terminal folder ({key})" => Some("终端文件夹（{key}）"),
        "Terminal history retained per session" => Some("每个会话保留的终端历史"),
        "Terminal output and its gutter" => Some("终端输出及其边栏"),
        "Terminal scrollback lines" => Some("终端回滚行数"),
        "Terminal typeface; pick a monospaced one" => Some("终端字体；请选择等宽字体"),
        "The FTP server returned a legacy or non-UTF-8 directory listing. Reconnect after updating EdgeTerm and try again." => {
            Some("FTP 服务器返回了旧式或非 UTF-8 的目录列表。请更新 EdgeTerm 后重新连接再试。")
        }
        "The clipboard holds" => Some("剪贴板内容共"),
        "The connection attempt will be cancelled." => Some("连接尝试将被取消。"),
        "The connection attempts will be cancelled." => Some("各连接尝试将被取消。"),
        "The current compatibility setting applies to this session, but it could not be saved for the next launch. The native graphics change will not take effect after restart.\n\n{error}" => {
            Some(
                "当前兼容设置已在本次运行中生效，但无法保存到下次启动。重启后不会应用原生图形变更。\n\n{error}",
            )
        }
        "The file is the raw output the terminal received, escape sequences included, so it replays in a terminal with cat. What you type appears only as the far end echoes it, so a password entered without echo is not recorded." => {
            Some(
                "该文件保存终端收到的原始输出（含转义序列），可用 cat 在终端中回放。你输入的内容只有在对端回显时才会出现，因此无回显输入的密码不会被记录。",
            )
        }
        "The file will be removed. This cannot be undone." => {
            Some("该文件将被删除。此操作无法撤销。")
        }
        "The folder and everything inside it will be removed. This cannot be undone." => {
            Some("该文件夹及其中的所有内容都会被删除。此操作无法撤销。")
        }
        "The interface stopped rendering. Open sessions keep running; try again, or copy the details before quitting." => {
            Some("界面已停止渲染。已打开的会话仍在后台运行；可以重试，或在退出前复制详情。")
        }
        "The locale becomes the shell's LANG. Empty inherits the environment, with a UTF-8 locale filled in when the environment names none." => {
            Some(
                "该语言环境将作为 shell 的 LANG。留空则继承环境变量；若环境未指定，会自动填入 UTF-8 语言环境。",
            )
        }
        "The locale is sent as LANG when the shell starts, so a server with AcceptEnv LANG prints file names in UTF-8 instead of octal escapes. Empty keeps the server's default." => {
            Some(
                "shell 启动时会把该语言环境作为 LANG 发送，支持 AcceptEnv LANG 的服务器将以 UTF-8 打印文件名而非八进制转义。留空保持服务器默认。",
            )
        }
        "The saved session, any stored credentials for it" => Some("保存的会话及其存储的凭据"),
        "The selected files will be removed. This cannot be undone." => {
            Some("选中的文件将被删除。此操作无法撤销。")
        }
        "The selected items will be removed, including everything inside their folders. This cannot be undone." => {
            Some("选中的项目将被删除，文件夹中的所有内容也会一并删除。此操作无法撤销。")
        }
        "The session will be disconnected and its terminal output discarded." => {
            Some("该会话将断开，其终端输出将被丢弃。")
        }
        "The sessions will be disconnected and their terminal output discarded." => {
            Some("这些会话将断开，其终端输出将被丢弃。")
        }
        "Theme" => Some("主题"),
        "This compatibility mode accepts cryptography old firmware can do — SHA-1 algorithms, or host keys encoded in violation of RFC 4251. Keep it off unless this device needs it." => {
            Some(
                "该兼容模式允许老旧固件才支持的加密方式——SHA-1 算法，或违反 RFC 4251 编码的主机密钥。仅在该设备确有需要时开启。",
            )
        }
        "This device" => Some("本机"),
        "This file contains no sessions." => Some("此文件不包含会话。"),
        "This file contains no settings." => Some("此文件不包含设置。"),
        "This folder is empty." => Some("此文件夹为空。"),
        "This is a portable copy, so the update is not installed in place. The download page opens in your browser; replace this copy with the new portable archive." => {
            Some(
                "当前为便携版副本，更新不会就地安装。将在浏览器中打开下载页；请用新的便携版压缩包替换当前副本。",
            )
        }
        "Tile" => Some("平铺"),
        "Times" => Some("次数"),
        "Timestamp & Line" => Some("时间戳与行号"),
        "Timestamp + Line Number" => Some("时间戳 + 行号"),
        "Timestamp Only" => Some("仅时间戳"),
        "Toggle Filer Panel" => Some("切换文件面板"),
        "Toggle Sender Panel" => Some("切换发送器面板"),
        "Toggle Session Panel" => Some("切换会话面板"),
        "Transfer speed" => Some("传输速度"),
        "Try Again" => Some("重试"),
        "Tutorial" => Some("使用教程"),
        "Type a command ({ending}); Shift+Enter adds a line" => {
            Some("输入命令（{ending}）；Shift+Enter 换行")
        }
        "Unassigned" => Some("未设置"),
        "Underline" => Some("下划线"),
        "Update" => Some("更新"),
        "Update \"{name}\" — asks where to list it" => Some("更新“{name}”——将询问保存位置"),
        "Update Available" => Some("有可用更新"),
        "Update Failed" => Some("更新失败"),
        "Update and list under" => Some("更新并列于"),
        "Upload" => Some("上传"),
        "Upload Files…" => Some("上传文件…"),
        "Upload Folder…" => Some("上传文件夹…"),
        "Upload cancelled" => Some("上传已取消"),
        "Upload complete" => Some("上传完成"),
        "Upload failed" => Some("上传失败"),
        "Upload files or folders" => Some("上传文件或文件夹"),
        "Upload files…" => Some("上传文件…"),
        "Upload folder…" => Some("上传文件夹…"),
        "Upload selected local file or folder" => Some("上传选中的本地文件或文件夹"),
        "Upload {count} selected local items" => Some("上传 {count} 个选中的本地项"),
        "Uploading" => Some("上传中"),
        "Use Regular Expression" => Some("使用正则表达式"),
        "Use SFTP for file transfers while tmux integration is active." => {
            Some("tmux 集成模式下请使用 SFTP 传输文件。")
        }
        "Use session color {color}" => Some("使用会话颜色 {color}"),
        "Username" => Some("用户名"),
        "Uses the DOM terminal renderer and reduces transparency, blur, shadows and animation; after a successful save, native graphics changes apply on the next launch" => {
            Some(
                "使用 DOM 终端渲染器，并减少透明、模糊、阴影和动画；保存成功后，原生图形设置将在下次启动时生效",
            )
        }
        "Verification Required" => Some("需要验证"),
        "View" => Some("查看"),
        "Warn Before Multi-line Paste" => Some("多行粘贴前警告"),
        "When the device prints a login prompt (Username:, login:, Password:) within a minute of connecting, the saved answer is typed for you, once. Leave a field empty to type it yourself." => {
            Some(
                "若设备在连接后一分钟内打印登录提示（Username:、login:、Password:），会自动代填一次保存的回答。留空则由你手动输入。",
            )
        }
        "XON/XOFF (software)" => Some("XON/XOFF（软件）"),
        "You already have the latest version{version}." => Some("你已在使用最新版本{version}。"),
        "[connection failed: {message}]" => Some("[连接失败：{message}]"),
        "[input not sent: session is busy]" => Some("[输入未发送：会话繁忙]"),
        "[session closed]" => Some("[会话已关闭]"),
        "a session" => Some("会话"),
        "active" => Some("活动"),
        "active session" => Some("个活动会话"),
        "active sessions" => Some("个活动会话"),
        "all sessions" => Some("所有会话"),
        "allow" => Some("允许"),
        "ascending" => Some("升序"),
        "cancel" => Some("取消"),
        "characters" => Some("个字符"),
        "characters to the clipboard. Allowing it lets this session set the clipboard until it closes." => {
            Some("个字符写入剪贴板。允许后，该会话在关闭前都可以设置剪贴板。")
        }
        "close" => Some("关闭"),
        "command" => Some("命令"),
        "connection failed" => Some("连接失败"),
        "default shell" => Some("默认 Shell"),
        "delete" => Some("删除"),
        "deny" => Some("拒绝"),
        "descending" => Some("降序"),
        "enter a command before repeating it" => Some("请先输入命令再重复发送"),
        "every {every}" => Some("每 {every}"),
        "failed" => Some("失败"),
        "file" => Some("文件"),
        "folder" => Some("文件夹"),
        "for a new session, or pick one from the Session panel." => {
            Some("新建会话，或从会话面板中选择。")
        }
        "line" => Some("行"),
        "lines" => Some("行"),
        "link" => Some("链接"),
        "local" => Some("本地"),
        "local copy kept" => Some("已保留本地副本"),
        "local file" => Some("本地文件"),
        "multi-hop, not imported" => Some("多跳，未导入"),
        "no session selected" => Some("未选择会话"),
        "o-i-i-o branch ·" => Some("o-i-i-o 分支 ·"),
        "on one line." => Some("，位于单行。"),
        "on the server. Accepting replaces every key recorded for this host." => {
            Some("（该指纹来自服务器）。接受后，将替换此主机已记录的全部密钥。")
        }
        "one session" => Some("一个会话"),
        "paste" => Some("粘贴"),
        "presented a key that does not match the one recorded for it." => {
            Some("出示的密钥与已记录的不一致。")
        }
        "quit" => Some("退出"),
        "sent {count}" => Some("已发送 {count} 次"),
        "sent {count} of {times}" => Some("已发送 {count}/{times} 次"),
        "sessions" => Some("个会话"),
        "tmux windows" => Some("tmux 窗口"),
        "updates" => Some("将更新"),
        "via" => Some("经"),
        "wants to copy" => Some("的程序想复制"),
        "working…" => Some("处理中…"),
        "{activity} — select to view" => Some("{activity} — 选择即可查看"),
        "{chord} was taken from {command}." => Some("{chord} 已从 {command} 移除。"),
        "{count} Lines" => Some("{count} 行"),
        "{count} Sender commands" => Some("{count} 条发送器命令"),
        "{count} bits" => Some("{count} 位"),
        "{count} file" => Some("{count} 个文件"),
        "{count} files" => Some("{count} 个文件"),
        "{count} folder" => Some("{count} 个文件夹"),
        "{count} folders" => Some("{count} 个文件夹"),
        "{count} items" => Some("{count} 个项目"),
        "{count} items already exist in the local folder: {names}." => {
            Some("本地文件夹中已存在 {count} 项：{names}。")
        }
        "{count} items already exist in the remote folder: {names}." => {
            Some("远程文件夹中已存在 {count} 项：{names}。")
        }
        "{count} link" => Some("{count} 个链接"),
        "{count} links" => Some("{count} 个链接"),
        "{count} saved Sender commands" => Some("{count} 条已保存的发送器命令"),
        "{count} saved commands" => Some("{count} 条已保存命令"),
        "{count} selected" => Some("已选 {count} 项"),
        "{count} sessions" => Some("{count} 个会话"),
        "{downloaded} downloaded" => Some("已下载 {downloaded}"),
        "{downloaded} of {total}" => Some("已下载 {downloaded}/{total}"),
        "{label} (connected SSH sessions only)" => Some("{label}（仅限已连接的 SSH 会话）"),
        "{label} shortcut" => Some("{label} 快捷键"),
        "{label}: {name}" => Some("{label}：{name}"),
        "{location} · right-click for options" => Some("{location} · 右键打开菜单"),
        "{name} finished copying after the drag ended; drag it again to drop it" => {
            Some("{name} 在拖拽结束后才完成复制；请重新拖放一次")
        }
        "{name}: download cancelled" => Some("{name}：下载已取消"),
        "{name}: {message}" => Some("{name}：{message}"),
        "{number}. {title}" => Some("{number}. {title}"),
        "{number}. {title} · {activity}" => Some("{number}. {title} · {activity}"),
        "{panel} on {dock}" => Some("{panel}位于{dock}"),
        "{protocol} Server" => Some("{protocol} 服务器"),
        "{protocol} file list. Drop files or folders here to upload, or drag an entry out of the window to download it." => {
            Some("{protocol} 文件列表。将文件或文件夹拖入此处即可上传，把条目拖出窗口即可下载。")
        }
        "{protocol} unavailable" => Some("{protocol} 不可用"),
        "{protocol} · no host yet" => Some("{protocol} · 尚未指定主机"),
        "{protocol} · no port selected" => Some("{protocol} · 未选择端口"),
        "{protocol} · {port} · {baud} baud" => Some("{protocol} · {port} · {baud} 波特"),
        "{section} (no group)" => Some("{section}（无分组）"),
        "{selected} of {total} selected" => Some("已选 {selected}/{total} 项"),
        "{skipped} of {total} items were already in this folder" => {
            Some("{total} 项中有 {skipped} 项已存在于该文件夹")
        }
        "{subject} finished" => Some("{subject}已完成"),
        "{subject} running" => Some("{subject}运行中"),
        "{title} files" => Some("{title}文件"),
        "{title} path" => Some("{title}路径"),
        "{title} · {tab}" => Some("{title} · {tab}"),
        "{transferred} at {rate} per second" => Some("{transferred}，每秒 {rate}"),
        "{transferred} of {total} at {rate} per second" => {
            Some("{transferred}/{total}，每秒 {rate}")
        }
        "“{name}” is not a file name that can be saved here." => {
            Some("“{name}”不是可保存到这里的文件名。")
        }
        "… and {count} more" => Some("…以及另外 {count} 个"),
        "… and {count} more lines" => Some("…以及另外 {count} 行"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_zh_and_interpolates() {
        let zh = translate(UiLanguage::ZhCn, "Cancel", &[]);
        assert_eq!(zh, "取消");
        let missing = translate(UiLanguage::ZhCn, "Not a real key", &[]);
        assert_eq!(missing, "Not a real key");
        let sentence = translate(
            UiLanguage::ZhCn,
            "{count} selected",
            &[("count", "3".to_string())],
        );
        assert_eq!(sentence, "已选 3 项");
    }

    #[test]
    fn english_passes_keys_through() {
        assert_eq!(translate(UiLanguage::En, "Cancel", &[]), "Cancel");
    }

    #[test]
    fn parses_language_codes() {
        assert_eq!(UiLanguage::parse("en"), Some(UiLanguage::En));
        assert_eq!(UiLanguage::parse("zh-CN"), Some(UiLanguage::ZhCn));
        assert_eq!(UiLanguage::parse("fr"), None);
    }
}
