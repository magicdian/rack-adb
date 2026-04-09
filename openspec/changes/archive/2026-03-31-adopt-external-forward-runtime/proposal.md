## 为什么

当前 `radb` 会用 `adb devices` 与 `adb forward --list` 判断某条 `tcp-forward` recipe 已经“online”，但在真正激活 alias 时只会查自己的 shared runtime registry。结果是：外部工具预先创建的健康 localhost forward 明明可用，`radb` 仍会再新建一条随机本地端口，部分设备上新 target 直接变成 `offline`。

现在需要把 `tcp-forward` 的共享 runtime 语义继续向前推进一步：不仅复用 `radb` 自己创建的 runtime，也允许在满足条件时接管外部已存在的 forward target，并为 external `offline` target 定义安全的收敛路径。

## 变更内容

- 扩展 `tcp-forward` 激活流程：当 registry 中不存在可复用 runtime 时，系统必须扫描当前 live adb 视图，识别与同一 `via + remote_port` 匹配的外部 localhost forward target。
- 新增 external runtime 接管语义：当且仅当存在唯一健康的匹配 localhost target 时，系统必须为其创建 shared runtime registry，并标记 `origin=external`，随后将其作为当前 alias 的 resolved target。
- 新增 external offline 收敛语义：当发现匹配的外部 localhost forward target 处于 `offline` 时，系统允许先对该 target 执行单点 `adb disconnect`，然后不复用该 target，而是按当前 recipe 自建新的 managed runtime registry、`adb forward` 与 localhost 连接。
- 明确 cleanup 边界：`origin=external` 的 runtime 在最后一个 owner 释放时，只应清理 `radb` 自己的 registry / owner 状态，默认不得对外部 forward 执行 `adb forward --remove`。
- 保持 `radb.toml` 配置模型不变；external runtime 仍然是运行时状态，不把外部 `127.0.0.1:<local>` 端口持久化为 profile 身份。

## 功能 (Capabilities)

### 新增功能

### 修改功能

- `transport-resolution`: `tcp-forward` 的共享 runtime 解析从“仅识别 registry 中已有 runtime”扩展为“优先复用 registry runtime，并在缺失时按 recipe 接管唯一健康的 external runtime；若 external target 为 offline，则先单点 disconnect，再自建 managed runtime”。

## 影响

- `src/transport.rs` 的 forward runtime acquire / recover / release 流程，以及 registry 元数据语义。
- `src/shell.rs` 与用户文档中关于 `online` 状态和实际复用行为的一致性说明。
- transport 相关测试夹具，尤其是 external healthy reuse、external offline rebuild 和 external cleanup 边界。
- OpenSpec 主规范 `transport-resolution` 的场景定义。
