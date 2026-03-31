## 为什么

当前 `tcp-forward` profile 在每次激活时都会新建随机本地端口并执行一轮新的 `adb forward` / `adb connect`。当两个 `radb` shell 指向同一条 forward recipe 时，这会把同一个逻辑 target 拆成多条 localhost runtime；在部分设备上，后建立的 target 会直接进入 `offline`，而先退出的 shell 还可能把仍在使用中的连接清掉。

现在需要把 `tcp-forward` 的运行时语义从“每个 shell 一次性创建一条链路”升级为“同一 transport recipe 共享一个可复用 runtime”，并明确 offline target 的恢复顺序。

## 变更内容

- 将 `tcp-forward` runtime 的身份从随机 `127.0.0.1:<local>` 提升为稳定的 transport recipe，即 `via + remote_port`。
- 新增共享 runtime 机制：多个 `radb` shell 激活同一条 `tcp-forward` recipe 时，必须优先复用同一个健康的 localhost target，而不是重复创建新端口。
- 新增 owner/release cleanup 语义：shell 切换 alias 或退出时，只释放当前 owner；只有最后一个存活 owner 离开后，系统才允许执行真实的 `adb disconnect` 与 `adb forward --remove`。
- 新增 offline 恢复策略：当匹配的 localhost target 处于 `offline` 时，系统必须先对该 target 执行单点 `adb disconnect`，再尝试 reconnect 或重建 forward runtime。
- 保持 `radb.toml` 配置模型不变；共享 runtime 状态继续作为运行时数据管理，不把 `127.0.0.1:<local>` 持久化为配置身份。

## 功能 (Capabilities)

### 新增功能

### 修改功能

- `transport-resolution`: `tcp-forward` 的激活、恢复和 cleanup 语义从“每次激活新建随机 runtime”修改为“按 transport recipe 共享 runtime，并以 owner/release 模型执行 teardown”。

## 影响

- `src/transport.rs` 的 forward 解析、重用、恢复和 cleanup 路径。
- shell 环境注入与 cleanup 上下文，例如运行时 owner/session 标识的传递方式。
- 运行时状态存储与并发控制逻辑，例如共享 registry、锁和 stale owner 清理。
- transport 相关测试、README 以及 OpenSpec 主规范。
