# device-profiles 规范

## 目的
待定 - 由归档变更 add-radb-shim-shell 创建。归档后请更新目的。
## 需求
### 需求:首次引导必须创建版本化配置
系统必须提供 `radb setup`，用于发现 `adb` 可执行文件、创建版本化 `radb.toml`，并在配置创建后进入交互式配置界面。

#### 场景:首次执行 setup
- **当** 用户在尚未存在 `radb.toml` 的机器上执行 `radb setup`
- **那么** 系统必须在系统标准用户配置目录创建包含 `version` 与 `adb_path` 字段的 `radb.toml`
- **那么** 系统必须在配置创建完成后启动配置界面

#### 场景:缺失配置时启动主命令
- **当** 用户直接执行 `radb` 或 `radb <alias>` 且配置文件不存在
- **那么** 系统必须阻止进入 shell 环境
- **那么** 系统必须提示用户运行 `radb setup`

### 需求:系统必须持久化三类设备 profile
系统必须允许用户在配置文件中持久化 `usb`、`tcp-direct`、`tcp-forward` 三类 profile，并为每个 profile 保存唯一 alias 和连接所需的最小稳定信息。

#### 场景:创建 USB profile
- **当** 用户新增一个 USB 设备 profile
- **那么** 系统必须保存该设备的 USB serial 与用户定义 alias

#### 场景:创建直连 TCP profile
- **当** 用户新增一个直连 TCP profile
- **那么** 系统必须保存远端 host、远端 port 与用户定义 alias

#### 场景:创建 forward TCP profile
- **当** 用户新增一个 forward TCP profile
- **那么** 系统必须保存 `via` 的 typed upstream 引用、远端 port 与用户定义 alias
- **那么** 系统禁止将运行时生成的 `127.0.0.1:<local>` 端口作为持久化身份写入配置

### 需求:系统必须支持从当前 adb 连接导入 profile
系统必须允许用户从当前 live adb 连接中导入 profile，并尽可能保留原始 transport 语义。

#### 场景:导入当前 USB 连接
- **当** `adb devices -l` 中存在在线 USB target 且用户在 Discovery 中选择导入
- **那么** 系统必须创建或更新对应的 `usb` profile

#### 场景:导入当前直连 TCP 连接
- **当** `adb devices -l` 中存在在线 `ip:port` target 且该 target 不属于本地 forward 结果
- **那么** 系统必须创建或更新对应的 `tcp-direct` profile

#### 场景:导入当前 forward 连接
- **当** `adb devices -l` 中存在在线 `127.0.0.1:<local>` target，且 `adb forward --list` 中存在匹配的 local port 映射
- **那么** 系统必须将该连接导入为 `tcp-forward` profile
- **那么** 系统必须记录 upstream identity 与 `remote_port`
- **那么** 系统禁止把 `127.0.0.1:<local>` 作为长期 profile 身份保存

