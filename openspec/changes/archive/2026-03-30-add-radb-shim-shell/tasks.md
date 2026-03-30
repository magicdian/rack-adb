## 1. CLI 与配置基础

- [x] 1.1 初始化 Rust CLI 命令面，覆盖 `radb setup`、默认 shell 进入、alias shell 进入，以及 shell 内部辅助子命令。
- [x] 1.2 实现 `radb.toml` 的版本化配置模型、标准配置目录解析，以及缺失配置时的提示与退出行为。

## 2. Profile 注册表与自动发现

- [x] 2.1 实现 `usb`、`tcp-direct`、`tcp-forward` 三类 profile 的序列化、校验和 typed upstream 引用模型。
- [x] 2.2 实现基于 `adb devices -l` 与 `adb forward --list` 的 live discovery，并支持将结果导入配置文件。

## 3. Transport 解析与会话生命周期

- [x] 3.1 实现 alias 激活时的 target 解析流程，覆盖 USB、直连 TCP 自动 `adb connect`、以及 forward 链路解析。
- [x] 3.2 实现 forward profile 的随机本地端口分配、`adb forward`/`adb connect` 建立，以及切换或退出时的 best-effort cleanup。

## 4. Shell 适配与环境注入

- [x] 4.1 实现 `zsh` 与 `bash` 的 shell adapter，支持子 shell 启动、原 rc 保留、`PATH` 注入和退出 cleanup trap。
- [x] 4.2 实现 prompt 前缀、`chdev` 命令、`deactivate` 行为以及 alias completion 输出。

## 5. `adb` Shim 行为

- [x] 5.1 实现 `adb` shim 包装层，在 alias 环境下自动为未指定 target 的命令注入 `-s <resolved_target>`。
- [x] 5.2 实现 alias 环境中的 `adb devices` / `adb devices -l` 过滤逻辑，并保持显式 target 参数的透传行为。

## 6. Setup TUI

- [x] 6.1 基于 `ratatui + crossterm` 实现 `General`、`Profiles`、`Discovery` 三个主视图及其状态切换。
- [x] 6.2 将 `radb setup` 与 TUI 串联，支持首次引导、`adb` 路径自动发现、profile 增删改查以及一键导入当前连接。

## 7. 验证与文档

- [x] 7.1 为配置解析、adb 输出解析、transport 解析和 shell 注入生成测试夹具与自动化测试。
- [x] 7.2 补充用户文档，说明 `radb setup`、空环境、alias 环境、prompt 标识、`chdev` 和 forward profile 的使用方式。
