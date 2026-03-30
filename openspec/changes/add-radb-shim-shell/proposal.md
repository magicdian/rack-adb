## 为什么

当前 `adb` 在多设备、多传输场景下的上下文成本很高：USB serial、直连 `ip:port`、以及通过 `adb forward` 生成的 `127.0.0.1:<local>` target 会同时出现在同一套命令流里，用户需要反复记忆真实 target 并手工补 `-s`。现在适合把这些连接细节抽象成可命名、可持久化、可激活的设备环境，为后续扩展跨平台版本打下稳定的产品模型。

## 变更内容

- 新增 `radb setup`，自动发现 `adb` 可执行文件，在系统标准用户配置目录创建 `radb.toml`，并启动基于 `ratatui` 的配置界面。
- 新增设备 profile 注册表，支持 `usb`、`tcp-direct`、`tcp-forward` 三类 transport recipe，并使用稳定的 typed upstream 引用而不是 alias 引用 forward 来源。
- 新增自动发现与导入流程，可将当前 `adb devices -l` 和 `adb forward --list` 中可识别的目标固化到配置文件。
- 新增 shim shell 模式：支持空环境与 alias 环境，进入环境后注入 `adb` shim、`chdev` 命令以及 `(radb:<alias>)` prompt 前缀。
- 新增 lazy transport activation：仅在进入目标 alias 时尝试 `adb connect`、`adb forward` 和 `adb disconnect`/cleanup，forward 的本地端口使用运行时随机可用端口而非配置项。
- 本次提案聚焦 macOS/Linux 的 POSIX shell 体验，不包含 Windows、PowerShell、CMD 或独立 REPL 的实现。

## 功能 (Capabilities)

### 新增功能
- `device-profiles`: 管理 `radb.toml`、`adb` 路径、设备 profile、以及对当前连接设备的发现与导入。
- `transport-resolution`: 在 alias 激活时解析 USB、直连 TCP、forward TCP 三类 transport，并负责 runtime connect/forward/cleanup。
- `device-shell-contexts`: 提供空环境和 alias 环境的 shim shell，包含 prompt 前缀、`adb` 自动定向、`adb devices` 过滤以及 `chdev` 切换体验。

### 修改功能

## 影响

- 新增 Rust CLI 命令面与配置加载层。
- 新增 `ratatui`/`crossterm` TUI 依赖与状态管理。
- 新增 shell adapter、prompt 注入、completion 输出与 `adb` shim 包装逻辑。
- 新增与 `adb devices -l`、`adb forward --list`、`adb connect`、`adb forward` 交互的 transport 解析层。
