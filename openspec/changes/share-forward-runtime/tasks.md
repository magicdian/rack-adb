## 1. 共享 runtime 状态基础

- [x] 1.1 为 `tcp-forward` 引入共享 runtime registry、key 解析与锁文件机制，并将其存放在 `radb.toml` 之外的运行时目录。
- [x] 1.2 为每个 `radb` 子 shell 生成稳定的 owner/session 标识，并让激活、切换 alias、退出 cleanup 共享该标识。

## 2. Acquire / Recover / Release 语义

- [x] 2.1 更新 `tcp-forward` transport 解析流程，优先复用同一 `via + remote_port` 的健康 runtime，仅在不可复用时创建新的本地端口。
- [x] 2.2 实现 offline 恢复路径：先对命中的 localhost target 执行单点 `adb disconnect`，再尝试 reconnect；若仍不健康，则重建 forward runtime。
- [x] 2.3 将 cleanup 改为 owner release 语义，并确保只有最后一个存活 owner 退出时才执行 `adb disconnect` 和 `adb forward --remove`。

## 3. 验证与说明

- [x] 3.1 为共享 runtime 复用、stale owner 清理、最后一个 owner cleanup、offline 恢复补充自动化测试夹具。
- [x] 3.2 更新 README 与相关用户说明，明确 `tcp-forward` 现在会在多个 `radb` shell 间共享 runtime，并解释 offline 恢复行为。
