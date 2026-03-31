## 上下文

当前 `radb` 的 shim shell 在启动时会创建一个临时 `bin/` 目录，并只向其中写入 `adb` shim；随后通过修改 `PATH`、注入 `chdev` / `deactivate` 函数和 prompt 前缀来表达“空环境”与“alias 环境”。这套模型已经能覆盖：

- `radb` 进入空环境
- `radb <alias>` 进入绑定 alias 的环境
- `chdev <alias>` 在当前 shell 中切换 alias
- `deactivate` 退出当前 shell 并 cleanup

但它仍有两个明显缺口：

- 一旦当前 shell 已经处于 alias 环境，就没有一个“留在当前 shell、但回到 `(radb)` 空环境”的显式入口。
- alias 还只是配置键，而不是可直接执行的命令入口；用户无法在 `radb` shell 中直接写出 `8676_android shell` 这种命令。

另外，当前 alias 校验只保证“可作为配置 key 保存”，并没有覆盖“可作为命令名写入 shim 目录”的限制；这意味着空格、保留命令名和潜在的文件名冲突都需要被正式纳入行为约束。

## 目标 / 非目标

**目标：**

- 让用户可以在当前 `radb` shell 中显式清空 alias 上下文，恢复到 `(radb)` 空环境，同时重新看到完整的 `adb devices` 列表。
- 让 `radb` shell 为每个 alias 生成可直接调用的命令入口，使 `8676_android shell` 这类写法可用。
- 让 alias 直接命令复用现有的 transport 解析、`adb devices` 过滤和 `tcp-forward` cleanup 语义，而不是引入第二套连接模型。
- 明确 alias 命名规则，使“能否成为命令名”在配置保存、导入和运行前就能被稳定判断。

**非目标：**

- 在系统全局 shell 中自动安装永久 alias 命令，或修改用户外部 shell 的 `PATH`。
- 支持包含空格、任意 Unicode 或 shell 特殊字符的 alias 名称。
- 改动 `usb`、`tcp-direct`、`tcp-forward` 的 profile 数据结构，或引入新的配置版本。
- 引入后台 daemon、全局注册表或额外的常驻进程来管理 alias 命令。

## 决策

### 1. 复用 `chdev`，通过显式 `--clear` 回到空环境

当前 shell 中的“设备上下文切换”已经集中在 `chdev` 这个动词上，因此本次不新增新的 shell 命令，而是在其上增加显式的 `--clear` 模式：

- `chdev <alias>` 继续表示切换到某个 alias。
- `chdev --clear` 表示释放当前 alias 的运行时持有、清空 `RADB_ACTIVE_*` 环境变量，并把 prompt 恢复为 `(radb)`。
- `deactivate` 仍只负责“退出当前 shell”，不承担“留在 shell 内回空环境”的职责。

选择理由：

- 保持“上下文切换都走 `chdev`”这一心智模型，不额外引入一个近义命令。
- 显式 flag 比“`chdev` 无参数即清空”更安全，避免手误或补全失败时误清空当前上下文。

备选方案：

- 新增 `resetdev` / `cleardev`：可读性尚可，但会把同一类行为拆到两个命令。
- 让 `chdev` 无参数时清空：输入更短，但与当前“无参数报 usage”行为差异大，也更容易误触发。

### 2. alias 命令入口仅在 `radb` 管理的 shim shell 内提供

本次 alias 命令入口的作用域限定在 `radb` 打开的 shim shell 中。实现上，shell 启动时会在当前临时 `bin/` 目录下生成：

- 现有的 `adb` shim
- 每个 alias 对应的可执行 shim，例如 `8676_android`

然后继续把该目录 prepend 到当前 shell 的 `PATH`。

选择理由：

- 这与现有 `adb` shim 模型一致，改动范围最小。
- 可执行 shim 支持以数字开头的命令名，兼容 `8676_android` 这类 alias；如果改用 shell function，跨 `bash`/`zsh` 的命名兼容性会更差。
- 不需要写入用户的全局 bin 目录，也不需要额外的安装/卸载步骤。

备选方案：

- 在全局 `PATH` 下安装永久 shim：体验更“像真正命令”，但需要额外的安装路径、权限和同步策略。
- 用 shell function 动态注入 alias：实现看似简单，但对函数名兼容性限制更多，也不如可执行文件稳定。

### 3. alias 命令被定义为“一次性 adb 入口”，而不是新的交互式 shell

alias shim 的语义定义为：

```text
<alias> <adb-args...>
```

等价于“按该 alias 解析 transport 后，对解析出的 target 执行一次 adb 命令”。这意味着：

- `8676_android shell` 等价于对该 alias 的 resolved target 执行 `adb shell`。
- `8676_android devices` 必须沿用现有 alias 语义，只显示该 alias 当前解析出的 target。
- 直接执行 `8676_android`（无 adb 参数）时，不进入新的 `radb` 子 shell，而是输出 usage 并提示用户使用 `8676_android <adb-args...>` 或 `radb 8676_android`。

选择理由：

- 与用户示例 `8676_android shell` 对齐，也更接近“给 adb 预绑定 target”的模型。
- 避免把“alias 作为命令”和“进入 `radb <alias>` 交互式 shell”混成一个动作。

备选方案：

- `8676_android` 无参数直接进入 `radb 8676_android`：更省输入，但会让同一个命令在“有参数”和“无参数”时切换两套模式。
- 让 alias shim 永远打开一个新的子 shell：不符合用户示例，也会与一次性命令场景冲突。

### 4. alias 一次性命令复用现有 transport acquire/release 逻辑

新增一条内部执行路径，例如 `radb __internal-alias-adb <alias> -- <args...>`。该路径需要：

1. 加载配置并校验 alias。
2. 调用现有 `resolve_alias_transport` 获取 `ResolvedTransport`。
3. 复用现有 adb 参数改写规则：
   - 无显式 target 时注入 `-s <resolved_target>`
   - `devices` / `devices -l` 走过滤输出逻辑
   - 保留 stdin/stdout/stderr 透传，支持交互式 `shell`
4. 命令退出后，对 `tcp-forward` transport 执行 release/cleanup。

这样一来，alias 一次性命令和当前 alias 环境会共用同一套 transport 解析与 cleanup 语义，而不是各自维护一套特殊逻辑。

选择理由：

- 减少行为分叉，避免“`radb <alias>` 正常但 `<alias> shell` 行为不同”的问题。
- 对 `tcp-forward` 而言，一次性命令也能自动遵守共享 runtime 的 owner/release 模型。

备选方案：

- alias shim 直接拼接并执行 `adb -s <target>`：实现更短，但会绕过 `devices` 过滤与 forward cleanup。
- 让 alias shim 先激活 shell 环境再跑命令：开销更大，也会引入不必要的 shell 生命周期。

### 5. alias 命名规则升级为“命令安全”

为了保证 alias 可以稳定生成 shim，本次将 alias 规则明确为“命令安全名称”：

- 继续只允许 ASCII 字母、数字、`-`、`_`
- 继续禁止空字符串和空白字符
- 新增保留名限制，至少禁止与 `adb`、`radb`、`chdev`、`deactivate` 及内部保留 shim 名冲突
- 新增命令层唯一性检查，避免在常见大小写不敏感文件系统上生成冲突的 shim 名

这些检查应在配置加载、保存、Discovery 导入和编辑保存时统一生效，而不是等到 shell 启动写 shim 时才失败。

选择理由：

- 让用户尽早看到可操作的错误，而不是进入 shell 之后才发现某些 alias 没法成为命令。
- 把“alias 能不能当命令”变成稳定的产品行为，而不是某次 shell 启动的偶发结果。

备选方案：

- 维持旧规则，只在 shim 生成时跳过冲突 alias：实现简单，但行为隐蔽，用户很难知道为什么某个 alias 没有命令入口。

### 6. alias shim 只在 shell 启动时按配置快照生成

本次不做 alias shim 的热刷新。打开 `radb` shell 时，系统读取当前配置并生成一组 shim；在该 shell 生命周期内，这组 shim 视为配置快照。

这意味着：

- 已打开的 shell 不会自动感知外部对 `radb.toml` 的改动。
- 用户在另一个终端修改 alias 后，需要重新打开 `radb` shell 才能看到新的命令入口。
- `chdev --clear` 只清空当前上下文，不刷新 shim 列表。

选择理由：

- 与当前临时 workspace 生命周期一致，实现成本低且易于解释。
- 避免在每次命令执行前重新扫描配置、重写文件或处理并发刷新。

备选方案：

- 每次执行 alias 命令前动态创建 shim：复杂度高，收益有限。
- 提供热刷新命令：可做，但不属于当前最小可用范围。

## 风险 / 权衡

- alias 命令只在 `radb` shell 内可用 → 在 README 和帮助文本中明确这一作用域，并保留 `radb <alias>` 作为通用入口。
- 新的命名限制可能让少量现有配置失效 → 在校验错误中给出明确原因与重命名建议，而不是仅报告“alias 无效”。
- `tcp-forward` 的一次性命令会触发 acquire/release 开销 → 复用共享 runtime 逻辑，尽量把成本压缩到 owner 记账而非重复建链。
- 打开的 shell 不会自动刷新 alias shim → 文档中明确“修改配置后重新打开 `radb` shell”这一使用方式。

## 迁移计划

- 不修改 `radb.toml` schema，也不引入配置版本升级。
- 在配置加载、setup 保存和 Discovery 导入路径中应用新的 alias 校验规则；对不兼容的旧 alias 提示用户在 setup 中重命名。
- 新功能 rollout 后，只有新打开的 `radb` shell 会生成 alias 命令和新的 `chdev --clear` 行为；已打开 shell 保持当前快照直至退出。
- 若需要回滚，可移除 alias shim 生成与 `chdev --clear` 解析逻辑，而不会影响已有 profile 数据结构。

## Open Questions

- 当前提案不包含 shell 内 alias shim 的热刷新；若后续用户频繁在多个终端并行修改配置，再单独提出 refresh 能力。
