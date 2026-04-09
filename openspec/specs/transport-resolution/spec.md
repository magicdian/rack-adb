# transport-resolution 规范

## 目的
待定 - 由归档变更 add-radb-shim-shell 创建。归档后请更新目的。
## 需求
### 需求:系统必须在 alias 激活时解析 transport
系统必须仅在用户进入某个 alias 环境时解析并建立该 alias 对应的 transport，而不是在程序启动时预先建立所有连接。

#### 场景:激活 USB profile
- **当** 用户进入一个 `usb` 类型 alias
- **那么** 系统必须将该 profile 的 USB serial 解析为当前环境的 target

#### 场景:激活直连 TCP profile
- **当** 用户进入一个 `tcp-direct` 类型 alias 且目标尚未连接到 adb server
- **那么** 系统必须先尝试 `adb connect <host>:<port>`
- **那么** 连接成功后系统必须将 `<host>:<port>` 解析为当前环境的 target

### 需求:系统必须在 forward profile 激活时懒建立链路
系统必须在 `tcp-forward` profile 被激活时按稳定 transport recipe 解析共享 runtime，并优先复用同一 `via + remote_port` 已存在的 registry runtime；当 registry 中不存在可复用 runtime 时，系统必须扫描当前 live adb 视图中的匹配 localhost forward target，在健康时接管为 `origin=external` 的 runtime，在 external target 处于 `offline` 时先单点 `adb disconnect`，再创建新的 `origin=managed` runtime。

#### 场景:激活已存在的健康 registry shared runtime
- **当** 用户进入一个 `tcp-forward` alias，且当前 runtime key 的 registry 中已存在健康的 localhost target
- **那么** 系统必须复用该 localhost target 作为当前环境的 resolved target
- **那么** 系统禁止为同一条 transport recipe 再创建新的本地随机端口

#### 场景:激活已存在的健康 external forward runtime
- **当** 用户进入一个 `tcp-forward` alias，且当前 runtime key 的 registry 中不存在可复用 runtime
- **当** live adb 视图中存在一个或多个与同一 `via + remote_port` 匹配且状态为 `device` 的 localhost forward target
- **那么** 系统必须选择一个确定性的健康 target 作为接管对象
- **那么** 系统必须为该 target 创建 shared runtime registry，并将其标记为 `origin=external`
- **那么** 系统必须将该 target 作为当前环境的 resolved target
- **那么** 系统禁止为同一条 transport recipe 再创建新的本地随机端口

#### 场景:激活遇到离线的 registry shared runtime
- **当** 用户进入一个 `tcp-forward` alias，且当前 runtime key 的 registry 中已存在 localhost target
- **当** 该 target 在 `adb devices` 中处于 `offline`
- **那么** 系统必须先执行 `adb disconnect 127.0.0.1:<local>`，对该离线 target 做单点断开
- **那么** 系统必须再尝试恢复该 runtime；恢复可以是重新 `adb connect 127.0.0.1:<local>`，或在仍不健康时重建 runtime
- **那么** 系统只有在恢复成功后，才能把该 target 作为当前环境的 resolved target

#### 场景:激活遇到离线的 external forward runtime
- **当** 用户进入一个 `tcp-forward` alias，且当前 runtime key 的 registry 中不存在可复用 runtime
- **当** live adb 视图中存在与同一 `via + remote_port` 匹配且状态为 `offline` 的 localhost forward target
- **那么** 系统必须先对命中的 external offline target 执行单点 `adb disconnect 127.0.0.1:<local>`
- **那么** 系统禁止将该离线 target 注册为 `origin=external`
- **那么** 系统必须随后创建新的 `origin=managed` runtime

#### 场景:激活需要新建 managed forward runtime
- **当** 用户进入一个 `tcp-forward` alias，且不存在可复用或可恢复的 registry runtime
- **当** live adb 视图中不存在可接管的健康 external forward runtime
- **那么** 系统必须选择一个随机可用本地端口
- **那么** 系统必须执行 `adb -s <upstream-target> forward tcp:<local> tcp:<remote_port>`
- **那么** 系统必须执行 `adb connect 127.0.0.1:<local>`
- **那么** 系统必须创建 `origin=managed` 的 shared runtime registry
- **那么** 系统必须将 `127.0.0.1:<local>` 作为当前环境的 resolved target

#### 场景:激活基于直连 TCP 上游的共享 forward runtime
- **当** 用户进入一个 `tcp-forward` alias，且其 `via` 引用的是直连 `host:port`
- **那么** 系统必须先确保上游 `host:port` 已连接到 adb server
- **那么** 系统必须再执行共享 runtime 的复用、接管、恢复或创建流程

### 需求:系统必须在离开 alias 时执行 best-effort cleanup
系统必须在用户切换 alias 或退出 shell 环境时，以 owner/release 语义处理当前 alias 的 `tcp-forward` runtime；只有当同一共享 runtime 不再被任何存活的 shell owner 持有时，系统才允许执行最终 teardown，并且 teardown 规则必须按 runtime 的 `origin` 分流：`origin=managed` 时允许执行 `adb disconnect` 与 `adb forward --remove`，`origin=external` 时禁止移除外部 forward，只能清理 `radb` 自己的 registry / owner 状态。

#### 场景:cleanup 前清理陈旧 owner
- **当** 系统评估某个共享 runtime 的剩余 owner 数量
- **那么** 系统必须先剔除已不再存活的 owner
- **那么** 系统必须基于剔除后的 owner 集合决定是否执行 teardown

#### 场景:退出仍被其他 shell 使用的 forward alias
- **当** 用户离开一个已建立共享 forward runtime 的 alias，且仍有其他 shell owner 持有同一 runtime
- **那么** 系统必须只释放当前 owner
- **那么** 系统禁止执行 `adb disconnect 127.0.0.1:<local>`
- **那么** 系统禁止执行 `adb -s <upstream-target> forward --remove tcp:<local>`

#### 场景:最后一个 owner 退出 managed forward runtime
- **当** 用户离开一个已建立共享 forward runtime 的 alias
- **当** 当前 owner 是最后一个存活 owner
- **当** 该 runtime 的 `origin` 为 `managed`
- **那么** 系统必须尝试执行 `adb disconnect 127.0.0.1:<local>`
- **那么** 系统必须尝试执行 `adb -s <upstream-target> forward --remove tcp:<local>`

#### 场景:最后一个 owner 退出 external forward runtime
- **当** 用户离开一个已建立共享 forward runtime 的 alias
- **当** 当前 owner 是最后一个存活 owner
- **当** 该 runtime 的 `origin` 为 `external`
- **那么** 系统必须清理该 runtime 的 registry / owner 状态
- **那么** 系统禁止执行 `adb disconnect 127.0.0.1:<local>`
- **那么** 系统禁止执行 `adb -s <upstream-target> forward --remove tcp:<local>`

#### 场景:从一个 alias 切换到另一个 alias
- **当** 用户从当前 alias 执行 `chdev <other-alias>`
- **那么** 系统必须先释放旧 alias 对共享 runtime 的 owner 持有
- **那么** 系统必须再解析并激活新 alias 的 transport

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

