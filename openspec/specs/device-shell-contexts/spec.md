# device-shell-contexts 规范

## 目的
待定 - 由归档变更 add-radb-shim-shell 创建。归档后请更新目的。
## 需求
### 需求:系统必须提供带环境标识的 shim shell
系统必须为 `radb` 空环境和 alias 环境提供带环境标识的交互工作空间；在 macOS/Linux 上该工作空间必须表现为 shim shell，在 Windows 上该工作空间必须表现为 `radb` REPL，并在交互 prompt 中显示当前 `radb` 上下文。

#### 场景:在 macOS/Linux 上进入空环境
- **当** 用户在 macOS 或 Linux 上执行不带 alias 的 `radb`
- **那么** 系统必须启动一个带 `radb` 上下文的交互式子 shell
- **那么** shell prompt 必须显示空环境前缀，例如 `(radb)`

#### 场景:在 macOS/Linux 上进入 alias 环境
- **当** 用户在 macOS 或 Linux 上执行 `radb test_dev_1`
- **那么** 系统必须启动一个绑定到 `test_dev_1` 的交互式子 shell
- **那么** shell prompt 必须显示 `(radb:test_dev_1)` 一类的 alias 前缀

#### 场景:在 Windows 上进入空环境
- **当** 用户在 Windows 上执行不带 alias 的 `radb`
- **那么** 系统必须启动 `radb` REPL 工作空间
- **那么** REPL prompt 必须显示空环境前缀，例如 `(radb)`
- **那么** REPL prompt 必须同时显示当前工作目录，例如 `(radb) C:\Users $`

#### 场景:在 Windows 上进入 alias 环境
- **当** 用户在 Windows 上执行 `radb test_dev_1`
- **那么** 系统必须启动一个绑定到 `test_dev_1` 的 `radb` REPL 工作空间
- **那么** REPL prompt 必须显示 `(radb:test_dev_1)` 一类的 alias 前缀
- **那么** REPL prompt 必须同时显示当前工作目录

### 需求:alias 环境中的 adb 命令必须默认作用于当前 target
当 alias 环境处于激活状态时，系统必须让未显式指定 target 的 `adb` 命令默认作用于当前 alias 解析出的真实 target。

#### 场景:在 alias 环境中执行 adb shell
- **当** 用户已进入 `test_dev_1` alias 环境并执行 `adb shell`
- **那么** 系统必须将该命令等效执行为 `adb -s <resolved_target> shell`

#### 场景:在 alias 环境中执行带显式 target 的 adb 命令
- **当** 用户在 alias 环境中执行已显式包含 `-s`、`-d`、`-e` 或 `-t` 的 `adb` 命令
- **那么** 系统必须保留用户显式指定的 target 语义，不重复注入当前 alias target

### 需求:alias 环境中的 adb devices 必须仅显示当前 target
当 alias 环境处于激活状态时，`adb devices` 与 `adb devices -l` 的输出必须仅保留当前 alias 对应的真实 target 信息。

#### 场景:查看 alias 环境中的 devices 列表
- **当** 用户在 `test_dev_1` alias 环境中执行 `adb devices`
- **那么** 输出必须只显示 `test_dev_1` 当前解析出的真实 target
- **那么** 输出中的 target 标识必须保持真实 serial 或真实 `ip:port`，而不是用 alias 替换

### 需求:系统必须提供 chdev 切换命令与状态感知 completion
系统必须在当前交互工作空间中提供 `chdev`，用于切换 alias；在支持补全的宿主中，系统必须提供带状态信息的 alias 建议。

#### 场景:在当前工作空间中切换 alias
- **当** 用户在 Unix shim shell 或 Windows REPL 中执行 `chdev test_dev_2`
- **那么** 系统必须在当前会话中切换到 `test_dev_2`
- **那么** 交互 prompt 必须同步更新为新的 alias 前缀

#### 场景:在 Unix shim shell 中请求 chdev completion
- **当** 用户在支持 completion 的 Unix shell 中请求 `chdev` 的补全建议
- **那么** 系统必须返回可选 alias 列表
- **那么** 系统必须在补全展示中包含设备当前状态信息，例如 `online`、`offline` 或 `not-connected`

#### 场景:在 Windows REPL 中请求 chdev completion
- **当** 用户在 Windows REPL 中对 `chdev` 触发补全
- **那么** 系统必须返回可选 alias 列表
- **那么** 系统必须在补全展示中包含设备当前状态信息，例如 `online`、`offline` 或 `not-connected`

### 需求:系统必须支持在当前 shim shell 中恢复到 radb 空环境
系统必须允许用户在不退出当前 `radb` 交互工作空间的前提下，从当前 alias 环境恢复到 `(radb)` 空环境；当前版本必须通过 `chdev --clear` 提供该能力。

#### 场景:从 alias 环境清空上下文
- **当** 用户当前交互 prompt 为 `(radb:test_dev_1)`
- **当** 用户执行 `chdev --clear`
- **那么** 系统必须释放当前 alias 持有的运行时资源
- **那么** 系统必须清空当前会话的活动 alias 与 target 上下文
- **那么** 交互 prompt 必须恢复为 `(radb)`

#### 场景:清空后查看 devices 列表
- **当** 用户刚刚执行过 `chdev --clear`
- **当** 用户随后执行 `adb devices`
- **那么** 系统不得再按旧 alias 过滤输出
- **那么** 输出必须重新展示 adb server 当前可见的完整 devices 列表

#### 场景:在空环境中重复执行清空
- **当** 用户当前交互 prompt 已经是 `(radb)`
- **当** 用户执行 `chdev --clear`
- **那么** 系统必须保持当前会话处于空环境
- **那么** 该操作不得因为“当前没有活动 alias”而失败

### 需求:系统必须在 Windows REPL 中提供命令词补全
系统必须在 Windows REPL 中支持首个命令词的 Tab 补全，降低常用控制命令输入成本。

#### 场景:补全 chdev 命令词
- **当** 用户在 Windows REPL 中输入 `chde` 并触发 Tab 补全
- **那么** 系统必须将其补全为 `chdev`

