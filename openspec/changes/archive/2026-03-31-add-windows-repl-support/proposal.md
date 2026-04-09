## 为什么

当前 `radb` 在 macOS/Linux 上通过 shim shell 复用真实 POSIX shell 语义，已经能很好地满足设备上下文切换和日志抓取需求；但这条路径在 Windows 上会遇到 PowerShell、CMD、Git Bash/MSYS 等多种宿主差异，难以稳定复刻同一套注入、prompt、completion 和 alias 行为。

现在需要为 Windows 引入一个由 `radb` 自身控制的 REPL 工作空间，在不推翻 Unix 现有 shim 方案的前提下，为 Windows 提供统一的交互入口、设备上下文体验，以及面向日志抓取的常用 Unix 风格命令能力。

## 变更内容

- 保持 macOS/Linux 的现有 shim shell 方案不变，继续复用真实 `bash`/`zsh` 的原生命令语义。
- 为 Windows 新增 `radb` REPL 工作空间，用于承载空环境、alias 环境、上下文切换、退出与一次性 alias 命令体验。
- 为 Windows REPL 新增一套面向日志处理的命令执行模型，至少支持外部命令调用、管道、顺序执行 `&&`，以及常用 Unix 风格命令如 `ls`、`cat`、`grep`、`pwd`、`echo`。
- 将 `chdev`、`deactivate`、prompt 前缀、`adb` 默认 target 注入和 `adb devices` 过滤语义扩展为“平台相关但行为一致”的交互上下文能力，而不再只绑定 POSIX shim shell。
- 更新 alias 直接命令、transport acquire/release、帮助信息和文档，使其同时覆盖 Unix shim shell 与 Windows REPL 两种交互宿主。

## 功能 (Capabilities)

### 新增功能
- `device-repl-workspaces`: 提供 Windows REPL 工作空间，包含命令读取/解析/执行循环、日志抓取所需的常用 Unix 风格命令、管道与顺序执行能力，以及与 `radb` 设备上下文的集成。

### 修改功能
- `device-shell-contexts`: 将“进入设备上下文”的行为从仅限 POSIX shim shell 扩展为平台相关的交互工作空间；Unix 继续使用 shim shell，Windows 使用 `radb` REPL，但两者都必须保持一致的上下文切换、prompt 标识和 cleanup 语义。
- `alias-cli-entrypoints`: 将 alias 直接命令从“仅由 shim 目录中的可执行脚本暴露”扩展为“由当前交互宿主暴露”；在 Unix 中继续由 shim 命令提供，在 Windows REPL 中由命令解析器直接识别。
- `transport-resolution`: 扩展 transport 激活与释放入口，使其同时适配 Unix shell 会话和 Windows REPL 会话，并保持 alias 直接命令与 forward runtime cleanup 的一致行为。

## 影响

- `src/main.rs` 中交互入口的分发逻辑，以及按平台选择 Unix shim host 或 Windows REPL host 的启动流程。
- `src/shell.rs` 相关逻辑需要抽象为平台 host/interactive adapter，而不是继续直接承载全部交互职责。
- 需要新增 REPL 命令解析与执行层，以及常用 Unix 风格命令的内建实现或兼容包装。
- alias 直接命令、prompt 更新、上下文清理与 transport owner 生命周期需要从“依赖宿主 shell trap”扩展到“由 `radb` 控制的会话生命周期”。
- README、帮助信息、setup 体验与测试矩阵需要明确区分 Unix shim 与 Windows REPL 两条交互路径。
