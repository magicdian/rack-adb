## 新增需求

### 需求:系统必须为 alias 直接命令解析并释放 transport
系统必须在用户执行 alias 直接命令时，按与 alias 环境相同的规则解析 transport，并在该条命令结束后释放本次调用持有的运行时资源。

#### 场景:alias 直接命令解析普通 transport
- **当** 用户在 `radb` shim shell 中执行 `lab_wifi shell`
- **那么** 系统必须先按 `lab_wifi` 的 profile 解析 transport
- **那么** 系统必须再以解析出的 target 执行该条 adb 命令

#### 场景:alias 直接命令释放 forward runtime
- **当** 用户在 `radb` shim shell 中执行 `box_debug shell`
- **当** `box_debug` 是一个 `tcp-forward` alias
- **那么** 系统必须在命令开始前获取该 alias 对应的 forward runtime 持有
- **那么** 系统必须在命令退出后释放本次调用持有的 runtime owner
- **那么** cleanup 必须继续遵守共享 runtime 的 owner/release 规则

## 修改需求
<!-- 无 -->

## 移除需求
<!-- 无 -->
