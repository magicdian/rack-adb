## 上下文

当前实现把 `tcp-forward` runtime 视为一次性会话资源：进入 alias 时总是分配一个新的本地随机端口，执行 `adb -s <upstream> forward tcp:<local> tcp:<remote>`，再 `adb connect 127.0.0.1:<local>`；切换 alias 或退出 shell 时，直接根据当前环境变量做 best-effort cleanup。

这套模型在单 shell 下是可工作的，但在多 shell 共用同一条 forward recipe 时存在两个问题：

- 运行时身份不稳定。同一个 `via + remote_port` 会产生多个不同的 `127.0.0.1:<local>` target，而部分设备一次只接受一个健康的 forwarded adb target，后续 target 会直接进入 `offline`。
- cleanup 语义不安全。当前 shell 无法判断其他 `radb` shell 是否仍在使用同一条逻辑 forward；任何一个 shell 退出，都可能断开另一个 shell 仍在使用的 target。

我们已经在 live adb 视图中看到了这类现象：同一上游与同一 remote port 对应多个 localhost forward，其中旧 target 仍是 `device`，新 target 则为 `offline`。这说明 `tcp-forward` 的真实身份更接近“transport recipe”，而不是“每次激活分配到的 localhost 端口”。

## 目标 / 非目标

**目标：**

- 让同一条 `tcp-forward` recipe 在多个 `radb` shell 间共享同一个 runtime，而不是重复创建多个 localhost target。
- 让 cleanup 具备 owner/release 语义，避免一个 shell 退出时误删另一个 shell 正在使用的 forward。
- 为 `offline` 的 forwarded target 定义确定性的恢复路径，且恢复顺序必须先对该 target 执行单点 `adb disconnect`。
- 保持 `radb.toml` 不记录运行时 localhost 端口，也不引入常驻 daemon。
- 让异常退出后的 stale owner 或 stale runtime 能在后续激活时被收敛，而不是无限堆积。

**非目标：**

- 重构 `usb` 或 `tcp-direct` profile 的连接模型。
- 引入后台服务、数据库或跨机器同步的运行时协调层。
- 把用户手工创建的所有 `adb forward` 都纳入强制托管。
- 在本次提案里一并实现独立的 `radb doctor` 命令。

## 决策

### 1. 用 transport recipe 作为共享 runtime 的稳定身份

`tcp-forward` 的逻辑 runtime key 必须由稳定 recipe 派生，而不是由 alias 或 localhost 端口派生。建议 key 至少包含：

- `profile_kind = tcp-forward`
- `via` 解析出的稳定上游身份
- `remote_port`

这意味着：

- 两个 alias 只要引用同一条 `via + remote_port` recipe，就应该共享同一个 runtime。
- `127.0.0.1:<local>` 只是 runtime 的当前落点，不是 profile 身份。

选择理由：

- 这与现有 profile 模型一致：配置持久化的是 recipe，不是 localhost 端口。
- 这也是 `completion` 当前判断在线状态的真实语义，即“存在任意一个匹配 recipe 的健康 localhost target 即可视为在线”。

备选方案：

- 继续以 alias 作为 runtime 身份：不同 alias 指向同一 recipe 时仍然会重复建链。
- 在配置里固定 `local_port`：可读性更强，但仍无法解决 stale state、端口占用和多 shell cleanup 竞争。

### 2. 使用本地 runtime registry + 文件锁，而不是只靠环境变量

共享 runtime 需要跨 shell 协调，因此环境变量不再足够。建议引入本地 runtime registry，例如：

```text
~/Library/Application Support/radb/runtime/forwards/<key>.toml
~/Library/Application Support/radb/runtime/forwards/<key>.lock
```

registry 至少记录：

- `key`
- `upstream_target`
- `remote_port`
- `local_port`
- `resolved_target`
- `origin`，例如 `created` 或 `recovered`
- `owners`，每个 owner 至少包含 `session_id`、`pid`

所有 acquire/release 都必须在同一把锁下完成，避免两个 shell 同时发现“当前没有 runtime”并各自创建一条新链路。

选择理由：

- 不需要 daemon，也能在多个本地 shell 之间实现共享与串行化。
- runtime 状态与 `radb.toml` 分离，仍满足“配置不污染运行时随机端口”的目标。

备选方案：

- 只靠环境变量：跨 shell 不可见，无法做 owner 计数。
- 引入常驻进程：功能更强，但复杂度与当前问题不匹配。

### 3. 为每个 radb shell 分配稳定 owner 身份

每个 `radb` 子 shell 在启动时必须生成并保留一个稳定的 owner/session 标识，例如 `RADB_SESSION_ID`。同一 shell 内的 `chdev`、`deactivate` 和 `trap EXIT` 都应复用这同一个 owner 标识。

这意味着：

- 激活 alias 时，系统为当前 shell owner 获取或注册共享 runtime。
- shell 切换 alias 或退出时，系统只释放当前 owner，而不是默认销毁 runtime。

选择理由：

- owner 标识是实现“最后一个使用者退出才 teardown”的基础。
- `chdev` 仍可保持单 shell 内切换设备的现有体验，只是底层从“无条件 cleanup”变成“release 当前 owner，再 acquire 新 alias”。

备选方案：

- 仅记录 alias：同一 shell 在多个阶段对同一 runtime 的持有关系无法稳定表达。
- 仅记录 pid：在 crash 回收和 PID 重用场景下不够稳妥，仍建议与 session_id 联合使用。

### 4. 激活流程采用“复用优先，恢复其次，最后重建”

`tcp-forward` 激活流程建议统一为：

```text
resolve upstream
   |
   v
lock runtime key
   |
   v
prune stale owners
   |
   v
check registry runtime
   |
   +--> healthy -> reuse
   |
   +--> offline -> adb disconnect <target> -> reconnect same target -> if still bad, rebuild
   |
   +--> missing/stale -> create new forward runtime
```

更具体地说：

1. 先解析并确保上游可用；若 `via` 是 `tcp-direct`，仍需先 `adb connect <host>:<port>`。
2. 在 runtime key 上加锁，读取 registry，并先清理已失活 owner。
3. 若 registry 指向的 `127.0.0.1:<local>` 在 `adb devices` 中是 `device`，且对应 `adb forward --list` 仍匹配这条 recipe，则直接复用。
4. 若该 target 是 `offline`，必须先执行 `adb disconnect 127.0.0.1:<local>` 做单点断开，再尝试对同一 target 执行 `adb connect 127.0.0.1:<local>`。
5. 若 reconnect 后仍未恢复健康，或 forward 映射已不存在，则重新分配本地端口，重建 `adb forward` 与 `adb connect`，并更新 registry。

选择理由：

- “先 disconnect offline target，再恢复”可以先把 adb server 对该 localhost target 的坏状态清掉，避免在脏连接之上继续叠加恢复动作。
- 优先复用现有健康 runtime，才能真正避免多实例冲突。
- 恢复同一 local port 优先于立即重建，可以减少不必要的新 localhost target。

备选方案：

- 遇到 offline 直接新建随机端口：容易继续制造新的 offline target，无法收敛问题。
- 遇到 offline 直接 `forward --remove`：破坏性更强，也跳过了用户明确希望保留的“先单点 disconnect 再恢复”过程。

### 5. cleanup 改为 release 语义，只有最后一个 owner 才 teardown

cleanup 路径必须改成：

1. 根据 runtime key 加锁。
2. 从 registry 中移除当前 owner，并先 prune 已失活 owner。
3. 若仍有其他存活 owner，直接持久化 registry 并返回，不执行 `adb disconnect` / `adb forward --remove`。
4. 若没有剩余 owner，则对当前 runtime 执行：
   - `adb disconnect 127.0.0.1:<local>`
   - `adb -s <upstream> forward --remove tcp:<local>`
5. 清理 registry 文件。

选择理由：

- 这是避免“另一个 radb 退出后导致原本的 radb 无法使用”的核心。
- release-first 模型与 shell trap、`deactivate`、`chdev` 都兼容。

备选方案：

- 保持当前“谁退出谁 cleanup”：实现简单，但不能满足共享 runtime 的要求。
- 永不 cleanup：能避免误删，但会持续积累 stale target 和 forward。

### 6. stale owner 和 crash recovery 在 acquire/release 时顺手收敛

由于没有 daemon，异常退出后难免留下 stale owner 或 stale runtime。因此 acquire/release 在判断 owner 计数前，必须先做一次本地收敛：

- 识别已失活的 owner 并从 registry 中剔除。
- 若 registry 已无 owner，且 runtime target / forward 映射也不健康，则允许在下一次 acquire 时恢复或重建。

选择理由：

- 把 crash recovery 合并进正常路径，避免必须依赖独立回收命令才能恢复工作流。
- 可以在不引入后台服务的前提下，把坏状态逐渐压缩掉。

备选方案：

- 完全依赖未来的 `radb doctor`：恢复路径过长，用户卡住时无自动收敛能力。

## 风险 / 权衡

- runtime registry 需要跨 shell 并发访问 → 使用单 key 锁、原子写入和最小状态面。
- owner 只靠 pid 可能误判进程复用 → 使用 `session_id + pid` 联合标识，并在需要时补充启动时间等辅助信息。
- offline 恢复包含 `adb disconnect`，可能影响正在诊断同一 localhost target 的人工操作 → 限制为当前共享 runtime 命中的单点 target，不做广泛清扫。
- 历史遗留的 pre-change stale forward 可能仍然存在 → 首次 acquire 时优先恢复 registry 指向的 runtime；更广泛的垃圾回收留给后续 `radb doctor` 提案。

## 迁移计划

- `radb.toml` 结构保持不变，无需配置迁移。
- 首次运行新逻辑时，按需创建 runtime registry 目录与 lock 文件。
- 对已经存在的活动 shell，不做热迁移；新开的 `radb` shell 将开始使用共享 runtime 逻辑。
- 若 rollout 过程中发现 registry 或恢复逻辑存在问题，可以退回当前“每次激活新建 runtime”的策略，但这会重新暴露多实例冲突风险。

## 待定问题

- 是否需要在首版里主动识别并接管“非 registry 创建但匹配同一 recipe 的现存 healthy forward”？
- 是否要在同一变更里附带 `radb doctor`，还是作为后续独立提案处理？
