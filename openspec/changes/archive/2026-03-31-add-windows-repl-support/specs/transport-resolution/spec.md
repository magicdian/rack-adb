## MODIFIED Requirements

### 需求:系统必须在离开 alias 时执行 best-effort cleanup
系统必须在用户切换 alias 或退出当前交互工作空间时，以 owner/release 语义处理当前 alias 的 `tcp-forward` runtime；只有当同一共享 runtime 不再被任何存活的交互会话 owner 持有时，系统才允许执行 `adb disconnect` 与 `adb forward --remove`。

#### 场景:cleanup 前清理陈旧 owner
- **当** 系统评估某个共享 runtime 的剩余 owner 数量
- **那么** 系统必须先剔除已不再存活的 owner
- **那么** 系统必须基于剔除后的 owner 集合决定是否执行 teardown

#### 场景:退出仍被其他会话使用的 forward alias
- **当** 用户离开一个已建立共享 forward runtime 的 alias，且仍有其他交互会话 owner 持有同一 runtime
- **那么** 系统必须只释放当前 owner
- **那么** 系统禁止执行 `adb disconnect 127.0.0.1:<local>`
- **那么** 系统禁止执行 `adb -s <upstream-target> forward --remove tcp:<local>`

#### 场景:最后一个 owner 退出 forward alias
- **当** 用户离开一个已建立共享 forward runtime 的 alias，且当前 owner 是最后一个存活 owner
- **那么** 系统必须尝试执行 `adb disconnect 127.0.0.1:<local>`
- **那么** 系统必须尝试执行 `adb -s <upstream-target> forward --remove tcp:<local>`

#### 场景:从一个 alias 切换到另一个 alias
- **当** 用户从当前 alias 执行 `chdev <other-alias>`
- **那么** 系统必须先释放旧 alias 对共享 runtime 的 owner 持有
- **那么** 系统必须再解析并激活新 alias 的 transport

#### 场景:在 Windows REPL 中执行退出
- **当** 用户在 Windows REPL 中执行 `deactivate`
- **当** 当前活动 alias 持有一个共享 forward runtime
- **那么** 系统必须在退出 REPL 前释放当前会话 owner
- **那么** cleanup 必须继续遵守共享 runtime 的 owner/release 规则

### 需求:系统必须为 alias 直接命令解析并释放 transport
系统必须在用户于当前 `radb` 交互工作空间中执行 alias 直接命令时，按与 alias 环境相同的规则解析 transport，并在该条命令结束后释放本次调用持有的运行时资源。

#### 场景:alias 直接命令解析普通 transport
- **当** 用户在当前 `radb` 交互工作空间中执行 `lab_wifi shell`
- **那么** 系统必须先按 `lab_wifi` 的 profile 解析 transport
- **那么** 系统必须再以解析出的 target 执行该条 adb 命令

#### 场景:alias 直接命令释放 forward runtime
- **当** 用户在当前 `radb` 交互工作空间中执行 `box_debug shell`
- **当** `box_debug` 是一个 `tcp-forward` alias
- **那么** 系统必须在命令开始前获取该 alias 对应的 forward runtime 持有
- **那么** 系统必须在命令退出后释放本次调用持有的 runtime owner
- **那么** cleanup 必须继续遵守共享 runtime 的 owner/release 规则

#### 场景:REPL 管道中的 alias 命令释放 forward runtime
- **当** 用户在 Windows REPL 中执行 `box_debug logcat | grep crash`
- **当** `box_debug` 是一个 `tcp-forward` alias
- **那么** 系统必须在 alias 命令阶段开始前获取该 alias 对应的 forward runtime 持有
- **那么** 系统必须在该 alias 命令阶段结束后释放本次调用持有的 runtime owner
- **那么** cleanup 必须继续遵守共享 runtime 的 owner/release 规则
