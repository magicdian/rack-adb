## 1. Interactive Host 抽象

- [x] 1.1 抽取当前 Unix shim 启动逻辑，建立共享的 interactive host / session state 抽象，统一承载 prompt、上下文切换和 alias/adb 命令分发入口。
- [x] 1.2 更新 CLI 入口与平台分发逻辑，使 macOS/Linux 继续进入 shim host，而 Windows 自动进入 REPL host，并保持 `radb <alias>` 的初始激活语义。

## 2. Windows REPL 基础能力

- [x] 2.1 为 Windows 引入 REPL 主循环、行编辑、history 与 prompt 渲染，并实现 `chdev`、`chdev --clear`、`deactivate`、`help` 等上下文控制命令。
- [x] 2.2 实现 Windows REPL 的 alias/status completion，至少覆盖 `chdev` 的 alias 建议与状态展示。
- [x] 2.3 实现 REPL 中 alias 直接命令入口的识别与 usage 行为，使 `<alias> <adb-args...>` 和无参数错误提示与 Unix shim 保持一致。

## 3. REPL 命令解析与执行

- [x] 3.1 实现受限命令语法解析器，覆盖基础分词/引用、管道 `|` 与顺序短路执行 `&&`。
- [x] 3.2 实现 REPL 执行器，支持外部命令、`adb` 命令、alias 直接命令以及管道中的 stdin/stdout 连接。
- [x] 3.3 为 REPL 实现 `ls`、`cat`、`grep`、`pwd`、`echo`、`clear` 等常用 Unix 风格内建命令，并保证其可参与管道过滤。
- [x] 3.4 为单条交互式命令保留终端直通能力，确保 `adb shell`、`<alias> shell` 等场景不被错误降级为文本缓冲执行。

## 4. Transport 生命周期与跨平台清理

- [x] 4.1 将 forward runtime owner 从“shell 进程”抽象为“interactive session owner”，同时适配 Unix shim 和 Windows REPL。
- [x] 4.2 用跨平台进程存活探测替换当前 Unix-only 的 `ps` 方案，并将 stale owner 清理接入共享 runtime release 逻辑。
- [x] 4.3 为 Windows REPL 的 alias 切换、alias 直接命令、REPL 退出接入 transport acquire/release，确保 `tcp-forward` cleanup 继续遵守共享 runtime 规则。

## 5. 验证与说明

- [x] 5.1 为 REPL 解析器、内建命令、alias 直接命令、prompt 切换、completion 和 transport cleanup 补充自动化测试与夹具。
- [x] 5.2 更新 README、帮助文本和 setup/TUI 文案，明确 Unix 继续使用 shim shell、Windows 使用 REPL，以及 Windows REPL 当前支持的命令与语法边界。

## 6. Windows 体验加固（实测反馈）

- [x] 6.1 修复 Windows setup TUI 方向键 repeat/release 导致的连续跳选问题，确保单次按键只移动一个步长。
- [x] 6.2 为 REPL 内建命令增加不支持参数的兜底提示（如 `ls -al`），并保证错误后会话不中断。
- [x] 6.3 补齐 REPL 控制命令与兼容别名：`exit`（等价 `deactivate`）、`clear`、`cls`、`!cls`、`cd`。
- [x] 6.4 增强 Windows REPL prompt 与补全体验：显示当前目录，并支持首命令词（如 `chde`）的 Tab 补全。
- [x] 6.5 修复 `adb ... | grep ...` 的流式过滤链路，并将 `Ctrl+C` 语义调整为“中断前台任务而非退出 REPL”。
