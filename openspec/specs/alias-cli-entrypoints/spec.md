# alias-cli-entrypoints 规范

## 目的
待定 - 由归档变更 add-reset-and-alias-cli-entrypoints 创建。归档后请更新目的。
## 需求
### 需求:系统必须在 radb shim shell 中暴露 alias 命令入口
系统必须在当前 `radb` 交互工作空间中，为每个可用 alias 提供同名命令入口；在 Unix 中该入口可以来自 shim 可执行文件，在 Windows REPL 中该入口必须由命令解析器直接识别，使用户无需先执行 `chdev` 也能直接对该 alias 运行 adb 命令。

#### 场景:在空环境中执行 alias 命令
- **当** 用户已经进入 `(radb)` 空环境
- **当** 当前配置中存在 alias `8676_android`
- **当** 用户执行 `8676_android shell`
- **那么** 系统必须将该命令解释为针对 `8676_android` 对应 target 的一次性 adb 调用
- **那么** 系统必须支持交互式 stdin/stdout/stderr 透传，而不是要求用户先进入新的 `radb` 子 shell 或新的 REPL 会话

#### 场景:无参数执行 alias 命令
- **当** 用户在当前 `radb` 交互工作空间中直接执行 `8676_android`
- **那么** 系统必须返回非零退出码
- **那么** 系统必须输出明确 usage，提示用户使用 `8676_android <adb-args...>` 或 `radb 8676_android`

### 需求:alias 命令必须保持一次性调用，不得隐式切换当前 shell 上下文
alias 命令必须只影响当前这一条 adb 调用，而不得把当前 `radb` 交互工作空间的活动上下文隐式切换为该 alias。

#### 场景:在已有 alias 环境中执行另一个 alias 命令
- **当** 用户当前交互 prompt 为 `(radb:test_dev_1)`
- **当** 用户执行 `box_debug logcat`
- **那么** 系统必须按 `box_debug` 解析 transport 并执行该条命令
- **那么** 命令结束后当前工作空间的活动上下文必须仍然是 `test_dev_1`
- **那么** 交互 prompt 不得被隐式改写为 `(radb:box_debug)`

### 需求:alias 命令必须沿用 alias 绑定的 adb 语义
alias 命令必须沿用现有 alias 环境的 adb 语义：未显式指定 target 时绑定到 alias 的 resolved target，而 `devices` 命令必须只展示该 alias 当前解析出的 target。

#### 场景:alias 命令执行普通 adb 子命令
- **当** 用户在当前 `radb` 交互工作空间中执行 `8676_android shell`
- **那么** 系统必须将该命令等效执行为 `adb -s <8676_android-resolved-target> shell`

#### 场景:alias 命令执行 devices
- **当** 用户在当前 `radb` 交互工作空间中执行 `8676_android devices`
- **那么** 输出必须只显示 `8676_android` 当前解析出的真实 target
- **那么** 输出中的 target 标识必须保持真实 serial 或真实 `ip:port`，而不是用 alias 替换

