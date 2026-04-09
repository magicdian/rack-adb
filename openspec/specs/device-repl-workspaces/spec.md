# device-repl-workspaces 规范

## 目的
待定 - 由归档变更 add-windows-repl-support 创建。归档后请更新目的。
## 需求
### 需求:系统必须在 Windows 上提供 radb REPL 工作空间
系统必须在 Windows 平台将 `radb` 与 `radb <alias>` 启动为 `radb` 自身管理的交互式 REPL 工作空间，而不是要求用户依赖外部 shell 注入才能获得核心设备上下文能力。

#### 场景:在 Windows 上进入空环境
- **当** 用户在 Windows 上执行不带 alias 的 `radb`
- **那么** 系统必须启动 `radb` REPL 工作空间
- **那么** REPL prompt 必须显示空环境前缀，例如 `(radb)`

#### 场景:在 Windows 上进入 alias 环境
- **当** 用户在 Windows 上执行 `radb test_dev_1`
- **那么** 系统必须启动一个绑定到 `test_dev_1` 的 `radb` REPL 工作空间
- **那么** REPL prompt 必须显示 `(radb:test_dev_1)` 一类的 alias 前缀

### 需求:系统必须在 REPL 中支持面向日志处理的命令组合
系统必须在 Windows REPL 中支持最小可用的命令组合语义，当前版本至少必须包含管道 `|` 与顺序短路执行 `&&`。

#### 场景:使用管道过滤 logcat
- **当** 用户在 Windows REPL 中执行 `adb logcat | grep ActivityManager`
- **那么** 系统必须将前一段命令的标准输出作为后一段命令的标准输入
- **那么** REPL 最终输出必须只保留 `grep` 过滤后的结果

#### 场景:使用 && 顺序执行
- **当** 用户在 Windows REPL 中执行 `chdev test_dev_1 && adb logcat`
- **那么** 系统必须先执行 `chdev test_dev_1`
- **那么** 只有当前一段命令成功时，系统才允许继续执行 `adb logcat`

### 需求:系统必须在 REPL 中提供常用 Unix 风格命令
系统必须在 Windows REPL 中提供面向导航和日志处理的常用 Unix 风格命令；当前版本至少必须覆盖 `ls`、`cat`、`grep`、`pwd`、`echo`、`clear`、`cls`、`cd`。

#### 场景:列出当前目录
- **当** 用户在 Windows REPL 中执行 `ls`
- **那么** 系统必须输出当前工作目录下的条目列表

#### 场景:使用 grep 过滤文件或管道输入
- **当** 用户在 Windows REPL 中执行 `cat latest.log | grep crash`
- **那么** 系统必须允许 `grep` 读取上一段命令输出
- **那么** 最终输出必须只包含匹配 `crash` 的行

#### 场景:切换当前目录
- **当** 用户在 Windows REPL 中执行 `cd ..`
- **那么** 系统必须切换当前工作目录
- **那么** 后续 `pwd` 输出必须反映切换后的目录

#### 场景:不支持的命令参数
- **当** 用户在 Windows REPL 中执行 `ls -al`
- **那么** 系统必须返回非零退出码并输出明确 usage/unsupported option 提示
- **那么** REPL 会话必须继续可用，不得因为该错误退出

#### 场景:grep 兼容日志常用参数顺序
- **当** 用户在 Windows REPL 中执行 `adb shell logcat -b all | grep "netd|ConnectivityService|test" -Ei`
- **那么** 系统必须正确解析 `grep` 的 pattern 与 `-Ei` 选项
- **那么** 最终输出必须按 `-E` 正则和大小写不敏感规则过滤日志

#### 场景:清屏命令兼容
- **当** 用户在 Windows REPL 中执行 `clear`、`cls` 或 `!cls`
- **那么** 系统必须执行清屏行为
- **那么** 该命令不得被当作外部程序查找并报 program not found

### 需求:系统必须支持流式日志过滤
系统必须在 Windows REPL 中为长时间输出命令提供流式过滤能力，避免等待上游命令完全结束后才输出结果。

#### 场景:对持续输出的 logcat 做流式 grep
- **当** 用户在 Windows REPL 中执行 `adb shell logcat -b all | grep "netd"`
- **那么** 系统必须在上游日志持续输出时实时显示匹配行
- **那么** 系统不得要求上游命令先自然退出才显示过滤结果

### 需求:系统必须将 Ctrl+C 视为前台任务中断，而非退出 REPL
系统必须在 Windows REPL 中将 `Ctrl+C` 用于中断当前前台命令或管道；只有显式执行 `deactivate` 或 `exit` 才允许退出 `radb` 会话。

#### 场景:中断前台日志命令
- **当** 用户在 Windows REPL 中执行 `adb shell logcat -b all | grep netd`
- **当** 用户按下 `Ctrl+C`
- **那么** 系统必须中断当前前台命令
- **那么** REPL 必须返回新提示符并保持在当前 `radb` 会话中

#### 场景:通过 exit 主动退出
- **当** 用户在 Windows REPL 中执行 `exit`
- **那么** 系统必须按 `deactivate` 等价语义退出当前 REPL 会话并执行 cleanup

### 需求:系统必须在 Windows setup TUI 中抑制方向键重复触发
系统必须在 Windows setup TUI 中对方向键 repeat/release 事件做去抖，避免一次按键导致多次跳选。

#### 场景:在 setup 列表中使用方向键选择
- **当** 用户在 Windows setup TUI 中按一次方向键
- **那么** 选中项只允许移动一个步长
- **那么** 系统不得因按键重复事件导致连续跳过多个选项

### 需求:系统必须为交互式 adb 命令保留终端直通
系统必须在 Windows REPL 中为交互式 adb 命令保留终端直通能力；当命令未参与管道或顺序组合时，系统禁止把它们强制降级为文本缓冲执行。

#### 场景:执行 adb shell
- **当** 用户在 Windows REPL 中执行 `adb shell`
- **那么** 系统必须将当前终端直接连接到该 adb 子进程
- **那么** 系统禁止把该会话当作普通文本管道缓冲后再输出

#### 场景:执行 alias 绑定的交互式 shell
- **当** 用户在 Windows REPL 中执行 `box_debug shell`
- **那么** 系统必须以与 `adb shell` 等价的交互式方式执行该命令
- **那么** 系统必须继续沿用 `box_debug` 对应 alias 的 transport 解析与 cleanup 语义

