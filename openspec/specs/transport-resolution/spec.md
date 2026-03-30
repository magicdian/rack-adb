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
系统必须在 `tcp-forward` profile 被激活时才建立 `adb forward` 与 `adb connect 127.0.0.1:<local>` 链路，并使用运行时随机可用端口作为本地落点。

#### 场景:激活基于 USB 上游的 forward profile
- **当** 用户进入一个 `tcp-forward` alias，且其 `via` 引用的是 USB serial
- **那么** 系统必须选择一个随机可用本地端口
- **那么** 系统必须执行 `adb -s <usb-serial> forward tcp:<local> tcp:<remote_port>`
- **那么** 系统必须执行 `adb connect 127.0.0.1:<local>`
- **那么** 系统必须将 `127.0.0.1:<local>` 作为当前环境的 resolved target

#### 场景:激活基于直连 TCP 上游的 forward profile
- **当** 用户进入一个 `tcp-forward` alias，且其 `via` 引用的是直连 `host:port`
- **那么** 系统必须先确保上游 `host:port` 已连接到 adb server
- **那么** 系统必须再建立 `adb forward` 与 `adb connect 127.0.0.1:<local>` 链路

### 需求:系统必须在离开 alias 时执行 best-effort cleanup
系统必须在用户切换 alias 或退出 shell 环境时，对当前 alias 运行时创建的 forward 连接执行 best-effort cleanup。

#### 场景:退出 forward alias
- **当** 用户离开一个已建立 forward 链路的 alias
- **那么** 系统必须尝试执行 `adb disconnect 127.0.0.1:<local>`
- **那么** 系统必须尝试执行 `adb -s <upstream-target> forward --remove tcp:<local>`

#### 场景:从一个 alias 切换到另一个 alias
- **当** 用户从当前 alias 执行 `chdev <other-alias>`
- **那么** 系统必须先对旧 alias 的运行时资源执行 cleanup
- **那么** 系统必须再解析并激活新 alias 的 transport

