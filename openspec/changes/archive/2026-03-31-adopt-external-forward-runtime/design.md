## 上下文

当前 `radb` 已经把 `tcp-forward` runtime 提升为按 transport recipe 共享的运行时对象，但 acquire 路径仍然只认 runtime registry 中已有的记录。与此同时，completion / 状态展示与 live discovery 已经会把 `adb devices` + `adb forward --list` 中匹配同一 `via + remote_port` 的 localhost target 视为“这条 recipe 当前在线”。

这导致了一个体验断层：

- 用户或外部脚本先创建了可用的 `adb forward` 与 `adb connect 127.0.0.1:<local>`。
- `radb` 在补全或观察层会把该 profile 识别为 `online`。
- 但真正 `chdev <alias>` 时，`radb` 因为缺少 registry 记录，仍会再分配一个随机本地端口并新建链路。

部分设备一次只接受一个健康的 forwarded adb localhost target，后建出来的 target 会直接 `offline`。因此现在不仅要共享 `radb` 自己创建的 runtime，还要为“外部先建好的 runtime”定义可接管、可收敛、但不越权托管的规则。

## 目标 / 非目标

**目标：**

- 让 `tcp-forward` alias 在缺少 registry runtime 时，可以按同一 `via + remote_port` 识别并接管外部已存在的健康 localhost forward target。
- 当发现匹配的 external localhost target 处于 `offline` 时，允许先执行单点 `adb disconnect`，再创建新的 managed runtime，而不是继续复用坏状态。
- 让 runtime registry 能明确表达“这是 `radb` 自建的 managed runtime”还是“借用的 external runtime”，以便 cleanup 采取不同策略。
- 保持 `radb.toml` 配置模型不变，不把外部 `127.0.0.1:<local>` 当作 profile 身份持久化。
- 继续维持共享 runtime 的 owner/release 模型，不引入 daemon。

**非目标：**

- 把所有用户手工创建的 `adb forward` 都纳入 `radb` 的强制托管或清理范围。
- 新增第四种持久化 profile 类型，或把 `tcp-forward` profile 改写成 `tcp-direct 127.0.0.1:<local>`。
- 在本次提案里一并实现独立的诊断/doctor 命令。
- 改造 `usb` 或 `tcp-direct` 的连接模型。

## 决策

### 1. 将 runtime registry 中的 `origin` 定义为“来源/托管方式”

当前 registry 已有 `origin` 字段，但其值更像瞬时事件，例如 `created`、`reused`、`recovered`。本次改为把 `origin` 明确定义为 runtime 的来源与 cleanup 策略：

- `managed`: 该 runtime 由 `radb` 创建并托管
- `external`: 该 runtime 由 `radb` 发现并借用，但不托管外部 forward 生命周期

这意味着 `origin` 不再承担“上一次 acquire 发生了什么”的职责；如果未来需要事件追踪，应通过日志或单独字段表达，而不是继续重载 `origin`。

选择理由：

- cleanup 需要根据来源决定是否允许 `adb forward --remove`，这属于稳定的生命周期语义，不是瞬时事件。
- `origin=external` 可以作为后续 shell / REPL / alias 直接命令共用的单一真相源。

备选方案：

- 继续把 `origin` 混用为事件和来源：语义容易冲突，cleanup 逻辑会越来越难读。
- 新增 `last_event` 字段：更完整，但对首版提案来说超出必要复杂度。

### 2. 外部候选扫描只在 registry 不可复用时发生

激活 `tcp-forward` alias 的优先级保持为：

```text
registry runtime
   -> healthy: reuse
   -> offline/unavailable: recover or rebuild
   -> missing: scan external candidates
```

也就是说，只有当前 runtime key 下不存在可复用的 registry runtime，或 registry runtime 已无法恢复时，系统才进入 external candidate 扫描。

external candidate 的判定条件为：

- `adb forward --list` 中存在与当前 recipe 匹配的 `upstream_target + remote_port`
- `adb devices` 中存在对应 `127.0.0.1:<local>` target
- 该 target 当前不在当前 runtime key 的 registry 中

选择理由：

- registry 仍然是 `radb` 的主状态面，external 发现只是缺失时的补充接管路径。
- 避免每次激活都反复在 registry runtime 与外部候选之间摇摆。

备选方案：

- 每次都同时比较 registry 与 external live 视图：行为更“智能”，但优先级不透明，也更难调试。
- 完全跳过 external 扫描：无法解决“显示 online 但激活仍重复建链”的当前问题。

### 3. 发现健康 external runtime 时，必须先写 registry 再复用

当 external candidate 中存在一个或多个健康 target 时，系统必须选择一个确定性的健康候选，并立即为当前 runtime key 创建 registry 记录，写入：

- `origin=external`
- `local_port`
- `resolved_target`
- 当前 owner

随后再把该 runtime 作为当前 alias 的 resolved target。

实现上建议按稳定顺序选择候选，例如按 `local_port` 升序挑选第一个健康 target。这样可以让“状态显示在线”与“实际激活复用”使用相同的 recipe 语义，而不依赖外部创建顺序。

选择理由：

- 一旦 external target 被接管进 registry，后续 owner/release、cleanup、Windows REPL 和 alias 直接命令都可以继续复用统一路径。
- 把 external runtime 特判留在 acquire 前半段，而不是扩散到所有后续调用点。

备选方案：

- 直接把 external `127.0.0.1:<local>` 返回给 transport，不写 registry：当前 shell 可工作，但后续共享 owner/release 会失去状态锚点。
- 把 external target 当作 `tcp-direct` 处理：会丢失它本质上是 forward runtime 的语义，也无法正确表达 cleanup 边界。

### 4. external offline 候选走“disconnect 后自建 managed runtime”，不走原地恢复

当 registry 中不存在可复用 runtime，且 external candidate 只发现 `offline` localhost target 时，系统必须：

1. 对命中的 external offline target 执行单点 `adb disconnect 127.0.0.1:<local>`
2. 不为该 target 写入 `origin=external` registry
3. 重新分配本地端口，创建新的 managed runtime
4. 将新的 registry 记录写为 `origin=managed`

这里的 external offline target 不应被视作“待恢复的 shared runtime”，因为它并不受当前 registry 管理。首版应直接把它当作需要收敛的坏外部状态，而不是在同一 local port 上尝试接管恢复。

选择理由：

- 这正符合用户期望：先清掉坏的 localhost target，再让 `radb` 建立自己可管理的 runtime。
- 避免把一个来源不明、已经坏掉的 target 注册成 `origin=external` 后再继续补丁式修复。

备选方案：

- 对 external offline target 继续 `adb connect` 尝试原地恢复：会把“借用外部 runtime”和“恢复外部 runtime”混在一起，责任边界不清。
- 直接忽略 offline external target 并新建 managed runtime：能工作，但无法主动收敛坏连接。

### 5. release / cleanup 规则必须按 `origin` 分流

共享 runtime 的 owner/release 模型保持不变，但最后一个 owner 退出时的 teardown 必须取决于 `origin`：

- `origin=managed`
  - 允许执行 `adb disconnect 127.0.0.1:<local>`
  - 允许执行 `adb -s <upstream> forward --remove tcp:<local>`
  - 删除 registry
- `origin=external`
  - 只删除 `radb` 的 owner / registry 状态
  - 禁止执行 `adb disconnect 127.0.0.1:<local>`
  - 禁止执行 `adb -s <upstream> forward --remove tcp:<local>`

这条规则必须同时适用于 shell 切换、`deactivate`、Windows REPL 退出以及 alias 直接命令的 release。

选择理由：

- `origin=external` 的核心价值就是“明确它仍是 forward runtime，但生命周期不归 `radb` 托管”。
- 这样既能让 `radb` 内部把 external target 当成 forward runtime 使用，又不会越权清掉别的工具建立的链路。

备选方案：

- 对最后一个 owner 一律 teardown：会误删外部 forward。
- 对所有 runtime 一律不 teardown：会让 `managed` runtime 永远泄漏。

### 6. 旧 registry 值在读取时兼容为 `managed`

由于当前运行中的机器可能已经存在使用旧语义写入的 runtime registry，例如 `origin = "created"` 或 `origin = "recovered"`，新实现读取这些值时应统一按 `managed` 解释，并在下一次成功写回 registry 时规整为新值。

选择理由：

- 避免在升级当天因为旧 registry 值不符合新枚举而丢失复用能力。
- 运行时文件属于临时状态，平滑兼容比显式迁移更合适。

备选方案：

- 启动时强制删除旧 registry：实现简单，但会中断本来健康的共享 runtime。
- 对旧值报错：会把一次可恢复的升级变成用户可见故障。

## 风险 / 权衡

- external runtime 可能在被接管进 registry 后被外部工具提前销毁 → 下次 acquire 必须继续做健康检查，并允许退回 managed rebuild。
- 对 external offline target 执行 `adb disconnect` 可能影响人工调试会话 → 仅限命中当前 recipe 的 localhost target，不做广泛清扫。
- `origin` 语义切换会让旧测试和已有 registry 夹具失效 → 统一兼容旧值为 `managed`，并更新夹具。
- deterministic external adoption 会在多个 healthy external target 中选定一个 → 通过稳定排序降低不确定性，同时保持 cleanup 非破坏性。

## 迁移计划

- `radb.toml` 不变，无需配置迁移。
- 读取旧 registry 时，将任何非 `external` 的历史值视为 `managed`。
- 新开的 `radb` shell / REPL 在 acquire 时开始支持 external adoption；旧 shell 不做热迁移。
- 若 rollout 中发现 external adoption 逻辑不稳定，可回退为“仅 registry runtime 可复用”的旧策略，但会重新暴露重复建链问题。

## 待定问题

- 是否要在补全或 UI 中显式展示某个当前 runtime 是 `managed` 还是 `external`？
- 如果同一 recipe 同时存在多个 healthy external target，首版是否只做稳定排序选取，还是未来要增加更显式的诊断提示？
