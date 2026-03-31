## 为什么

当前 `radb` 的 shell 工作流只支持两种状态切换：进入空环境时执行 `radb`，进入某个 alias 环境时执行 `radb <alias>` 或在子 shell 中执行 `chdev <alias>`。一旦用户已经处于 alias 环境，就缺少一个“回到 `radb` 初始空环境但不退出当前 shell”的明确入口，导致 `adb devices` 仍会被限制在当前 target，无法方便地重新查看所有设备。

与此同时，alias 目前只能作为 `radb <alias>` 的参数使用，不能直接成为命令入口。对于频繁操作固定设备的场景，用户希望像 `8676_android shell` 这样直接把 alias 当作“已绑定 target 的 adb 命令”来使用，这会让 alias 的命名规则与“可作为命令名”的约束需要被明确下来。

## 变更内容

- 为当前 shim shell 增加一个“回到空环境”的入口，让用户无需退出 shell，就能从 alias 环境恢复到 `radb` 初始环境，并重新看到完整的 `adb devices` 列表。
- 明确 `chdev` 是否承担该重置能力；若复用，则需要定义无参数或显式标志的语义；若不复用，则需要引入单独的 reset 命令并规定其与 `deactivate` 的区别。
- 新增 alias 直接作为命令入口的能力，让配置中的 alias 可以作为 `adb` 的前置命令运行，例如 `8676_android shell` 等价于对该 alias 解析出的 target 执行 adb 命令。
- 明确 alias 作为命令入口时的命名与冲突规则，至少需要覆盖空格、特殊字符、保留命令名以及配置变更后的 shim 同步策略。
- 更新 README、帮助信息和 completion 说明，避免用户混淆“进入 radb shell”“切换 alias”“回到空环境”“退出 shell”与“直接执行 alias 命令”这几类入口。

## 功能 (Capabilities)

### 新增功能
- `alias-cli-entrypoints`: 为每个可用 alias 提供可直接调用的命令入口，并定义它们如何解析为对应 target 上的 adb 命令。

### 修改功能
- `device-shell-contexts`: 扩展 shim shell 中的设备上下文切换语义，支持在不退出当前 shell 的情况下从 alias 环境恢复到 `radb` 空环境。
- `device-profiles`: 明确 alias 的命名与唯一性规则必须满足可作为命令入口的约束，而不仅仅是配置 key 可用。
- `transport-resolution`: 扩展 alias transport 的激活/释放入口，使 alias 直接命令在一次命令执行周期内也能复用同一套解析与 cleanup 语义。

## 影响

- `src/main.rs` 中的 CLI/argv0 解析与命令分发逻辑。
- `src/shell.rs` 中 shell 初始化脚本、`chdev`/reset 命令注入、completion 与 prompt 更新行为。
- `src/transport.rs` 中 alias transport 的 acquire/release 触发时机，尤其是一次性 alias 命令与 `tcp-forward` cleanup 的配合。
- alias 校验、配置导入/编辑逻辑与相关文档，尤其是“alias 可否作为命令名”的约束说明。
- 安装/运行时 shim 管理策略，以及 README 和用户帮助信息。
