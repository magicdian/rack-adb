## 上下文

当前 `radb` 的核心价值仍然是“把零散的 adb transport 细节包装成稳定的设备上下文”。在 macOS/Linux 上，这个目标通过 shim shell 已经成立：`radb` 借用真实 `bash`/`zsh` 的语义，只负责注入 prompt、`adb` shim、`chdev` 与 alias 命令入口。

Windows 的情况不同。即便继续坚持“借宿主 shell”的方向，也会在 PowerShell、CMD、Git Bash/MSYS 之间面临完全不同的 prompt、completion、脚本、PATH 注入与退出清理模型。如果强行把 Unix shim 方案平移到 Windows，最终很可能会演变成多套适配器和大量平台分支，却仍然无法提供一致体验。

因此，这次设计不推翻现有 Unix 方案，而是把交互层抽象成“interactive host”：

```text
                         ┌──────────────────────────┐
                         │  shared session core     │
                         │  - active alias/target   │
                         │  - transport lifecycle   │
                         │  - prompt/session state  │
                         └─────────────┬────────────┘
                                       │
                   ┌───────────────────┴───────────────────┐
                   ▼                                       ▼
         ┌────────────────────┐                 ┌────────────────────┐
         │ UnixShimHost       │                 │ WindowsReplHost    │
         │ bash/zsh child     │                 │ radb-owned REPL    │
         │ PATH + temp shims  │                 │ parser + executor  │
         └─────────┬──────────┘                 └─────────┬──────────┘
                   │                                      │
                   ▼                                      ▼
          real shell semantics                 builtins + external procs
```

约束：

- Unix 平台已有 shim 工作流必须保持稳定，不因为 Windows 方案而退化为自研 shell。
- Windows 方案必须不依赖用户额外安装 Git Bash、WSL 或预置的 Unix 工具集才能获得核心能力。
- `usb`、`tcp-direct`、`tcp-forward` 的 profile 模型与 transport 语义必须保持一致。
- `tcp-forward` 的 owner/release cleanup 必须继续跨会话工作，不能退化为“只有 Unix shell trap 才能清理”。
- REPL 的能力边界必须收敛，目标是支持日志抓取和过滤，而不是实现完整 POSIX shell。

## 目标 / 非目标

**目标：**

- 保留 macOS/Linux 的 shim shell 方案，并把它纳入统一的 interactive host 抽象。
- 为 Windows 提供由 `radb` 自身管理的 REPL 工作空间，覆盖空环境、alias 环境、上下文切换、退出和 alias 直接命令。
- 让 Windows REPL 至少支持 `|`、`&&` 以及 `ls`、`cat`、`grep`、`pwd`、`echo`、`clear` 这一组面向日志处理的常用命令。
- 让 `adb` 默认 target 注入、`adb devices` 过滤、`chdev --clear`、alias 一次性命令和 `tcp-forward` cleanup 在两类宿主上保持一致语义。
- 把“会话所有者”和“进程存活探测”从 Unix-only 实现升级为跨平台抽象。

**非目标：**

- 用 REPL 替换 Unix 上现有的 shim shell。
- 实现完整的 POSIX / PowerShell / CMD 语法兼容，包括 subshell、job control、glob、变量展开、复杂重定向和脚本执行。
- 要求 Windows 版本必须嵌入 PowerShell 或 CMD 才能工作。
- 引入后台 daemon、常驻服务或新的配置版本迁移。
- 一次性支持所有 Unix 命令；本次只覆盖日志抓取的最小闭环。

## 决策

### 1. 采用混合交互架构：Unix 继续 shim，Windows 新增 REPL

选择：

- macOS/Linux：继续使用现有 `bash`/`zsh` 子 shell + 注入脚本 + 临时 shim 目录。
- Windows：进入 `radb` 自身控制的 REPL，而不是依赖 PowerShell/CMD 注入。

选择理由：

- Unix 现有方案已经天然复用真实 shell 的管道、重定向、历史记录和外部命令能力，没有必要为平台统一而回退。
- Windows 如果继续“借宿主 shell”，需要处理多种脚本语言和 prompt/completion 机制，复杂度比引入单一 REPL 更高。
- 混合策略允许我们在保留 Unix 优势的同时，把 Windows 的复杂性限定在单一交互宿主内。

备选方案：

- 全平台统一改成 REPL：一致性更高，但会破坏 Unix 现有自然 shell 体验，收益不抵代价。
- Windows 继续做 shim 并强依赖 Git Bash：短期实现更像 Unix，但把核心能力绑定到第三方环境，不符合“默认可用”的目标。
- 仅支持 PowerShell：实现可行，但会把用户体验绑定到 PowerShell 命令语言，无法自然满足 Unix 风格日志处理诉求。

### 2. 交互层下沉为共享 session core，而不是把状态继续散落在 shell 脚本里

引入一个共享的会话核心，负责：

- 当前 alias / target / kind / forward metadata
- `activate_alias` / `clear_context` / `deactivate`
- `run_adb_command` / `run_alias_command`
- prompt label 计算
- transport acquire / release / cleanup

host 只负责各自的 UI 与输入输出集成：

- `UnixShimHost`: 生成 init 脚本、shim 文件、completion，并把共享行为包装成 shell 函数。
- `WindowsReplHost`: 持有 REPL 循环、渲染 prompt、做命令解析和执行。

选择理由：

- 现有 Unix 实现里，状态一部分在 Rust，一部分在 shell 注入脚本，一部分在环境变量中；如果直接在此基础上叠加 Windows REPL，会让语义分叉越来越多。
- 共享 session core 能把“平台差异”收敛在 host 适配层，把 transport 和上下文行为维持为单一真相源。

备选方案：

- 继续让 Unix shell 脚本主导上下文，同时单独给 Windows 写一套 REPL 状态机：实现更快，但两边行为会逐步漂移。
- 把全部交互行为都收进 `main.rs`：文件会迅速膨胀，也不利于后续增加 host。

### 3. Windows REPL 使用“受限命令语言”，而不是嵌入现有 shell

Windows REPL 采用一套受限但明确的命令模型：

```text
input line
   │
   ▼
tokenizer / parser
   │   支持: words, quotes, |, &&
   ▼
sequence plan
   │
   ├── command 1
   ├── command 2
   └── ...
   ▼
executor
```

MVP 语法：

- 单条命令
- 管道 `|`
- 顺序短路执行 `&&`
- 基础引用与转义

MVP 不包含：

- subshell / command substitution
- 环境变量展开
- `;`、`||`、复杂重定向
- 脚本文件解释执行

选择理由：

- 用户要的是“方便抓日志和过滤”的工作空间，不是完整 shell。
- 明确、受限的语法能避免把 REPL 推向不可控的兼容工作。
- 相比嵌入 PowerShell/CMD，这种模型的行为更可预测，也更容易测试。

备选方案：

- 嵌入 PowerShell 解析器：生态强，但命令语言和 Unix 语义差异太大。
- 实现完整 shell 解析器：理论上统一，实际会把项目范围放大到错误级别。
- 只支持单条命令，不支持 `|`/`&&`：实现简单，但失去 REPL 方案的核心价值。

### 4. 命令解析顺序沿用当前 shim 心智，优先保证 alias 行为一致

Windows REPL 中第一段命令名的解析顺序定义为：

1. `radb` 内建命令：`chdev`、`deactivate`、`help`
2. alias 直接命令：如 `8676_android`
3. `adb`
4. REPL 内建 Unix 风格命令：`ls`、`cat`、`grep`、`pwd`、`echo`、`clear`
5. 其余 PATH 外部命令

选择理由：

- Unix shim 当前通过 prepend 临时 `bin/` 的方式，让 alias 命令优先于外部命令；Windows REPL 需要保留这一心智模型。
- `chdev` 和 `deactivate` 属于上下文控制命令，必须高于 alias 和外部命令。
- 内建 Unix 风格命令放在 alias 与 `adb` 之后，可以尽量减少对现有 alias 语义的破坏。

备选方案：

- 外部命令优先于 alias：更贴近传统 shell，但会让 Windows REPL 和当前 Unix shim 行为不一致。
- 所有内建命令优先于 alias：会让合法 alias 名意外失效。

### 5. 管道执行和交互式 passthrough 分双路径处理

REPL 中的命令执行分为两条路径：

- **交互式直通路径**：当用户执行单条、未参与管道的交互式命令，例如 `adb shell` 或 `box_debug shell`，系统直接把当前控制台接到子进程 stdin/stdout/stderr。
- **管道路径**：当命令参与 `|` 或 `&&` 计划时，系统以可组合的 reader/writer 模型执行，每一段命令把输出交给下一段。

选择理由：

- `adb shell` 这类命令如果被强行纳入文本缓冲管道，会破坏交互体验。
- `adb logcat | grep foo` 这类命令又必须能参与流式过滤，因此不能只有直通模式。

备选方案：

- 全部命令都走缓冲执行：会破坏交互式命令。
- 全部命令都走 console 直通：则无法支持 `grep`/管道。

### 6. 常用 Unix 风格命令以 REPL 内建方式提供，只覆盖日志处理闭环

Windows REPL 内建命令的首批范围为：

- `ls`
- `cat`
- `grep`
- `pwd`
- `echo`
- `clear`

这些命令的目标不是完全复刻 GNU 版本，而是提供足够稳定的最小子集：

- `ls`: 目录列出
- `cat`: 输出文件或 stdin
- `grep`: 对 stdin 或文件做文本/正则过滤
- `pwd`: 显示当前目录
- `echo`: 输出参数
- `clear`: 清屏

选择理由：

- 这是用户在抓 `adb logcat`、查看输出文件和做快速过滤时最常用的一组能力。
- 当前项目已经依赖 `regex`，`grep` 的最小实现可以在现有基础上推进。
- 内建命令可以避免把核心体验绑定到第三方 Unix 环境。

备选方案：

- 强依赖系统已有 Unix 工具：不可控。
- 一次性支持大量命令与 flag：测试面过大，MVP 风险高。

### 7. transport owner 从“shell owner”抽象为“interactive session owner”

当前 forward runtime 的 owner 清理语义里，owner 基本等价于“一个 shell 进程”。引入 Windows REPL 后，owner 必须抽象为：

- `session_id`
- `owner_pid`
- host 类型（Unix shell / Windows REPL）

同时，存活探测需要从当前的 `ps` 调用升级为跨平台进程探测抽象。实现上优先选择跨平台库，例如 `sysinfo`，由 Rust 侧统一判断 owner 是否仍存活，而不是继续 shell out 到 `ps` 或 `tasklist`。

选择理由：

- 现有 `ps` 探测在 Windows 上不可用。
- REPL 的生命周期由 `radb` 进程自己控制，正适合直接把“host session”作为 owner 来管理。
- 统一的进程探测接口也能让 Unix 上的实现从 shell 命令依赖转向原生 Rust 查询。

备选方案：

- Unix 用 `ps`、Windows 用 `tasklist`：可行，但平台分支更多，测试也更脆弱。
- 不做 stale owner 探测：会让共享 runtime 更容易积累死连接。

### 8. 保持当前配置 schema 不变，Windows 默认进入 REPL

这次提案不修改 `radb.toml` schema，也不引入新的交互模式配置字段。

- `default_shell` 继续只影响 macOS/Linux 的 shim host 选择。
- Windows 上忽略 `default_shell`，默认进入 `radb` REPL。
- setup/TUI 只需要在 Windows 上把帮助文案调整为“默认交互模式为 REPL”，而不是要求用户选 `bash`/`zsh`。

选择理由：

- 这次变更的重点是交互宿主，不是 profile 配置模型。
- 避免为了一个已经有合理平台默认值的问题引入新的 schema 迁移。

备选方案：

- 新增 `interactive_host` 配置：未来可能有价值，但当前不是必要复杂度。
- 让 Windows 用户也配置 PowerShell/CMD/Git Bash：会把产品决策重新交回给宿主 shell。

## 风险 / 权衡

- REPL 不是完整 shell → 明确把支持范围限定为 `|`、`&&` 与少量内建命令；不承诺完整 POSIX 兼容。
- 两类 interactive host 并存 → 通过共享 session core 固化上下文和 transport 行为，避免平台分叉。
- 内建 `grep`/`ls` 等行为可能与 GNU 版本有差异 → 在帮助文档中声明“最小兼容子集”，并为每个命令建立场景测试。
- 交互式 passthrough 与管道执行切换复杂 → 以“单命令直通、参与组合时走 executor”为明确规则，避免隐式猜测。
- alias 名可能与 REPL 内建命令冲突 → 保持 alias 优先于内建命令的解析顺序，与当前 Unix shim 的 PATH 阴影行为一致。
- 新增 `rustyline` / `sysinfo` 一类依赖会扩大构建面 → 限定它们仅服务于 REPL 与进程探测，不引入更重的 shell/terminal 框架。

## 迁移计划

- 不升级 `radb.toml` 版本；现有 profile、transport 和 alias 数据保持不变。
- macOS/Linux 路径保持当前行为，优先作为回归基线验证不被 Windows 方案影响。
- Windows 首次 rollout 时，`radb` 和 `radb <alias>` 自动进入 REPL host；若 REPL 初始化失败，回退为明确错误信息，而不是静默尝试不完整的 shell 适配。
- transport runtime 的 owner 结构在运行时文件中平滑升级为“interactive session owner”；读取旧记录时继续兼容仅包含 pid/session_id 的格式。
- 若需要回滚，保留 Unix shim 路径并在 Windows 上恢复为“暂不支持”提示即可，不影响已有配置数据。

## 待定问题

- 是否把简单输出重定向 `>` / `>>` 一并纳入 Windows REPL MVP，还是作为后续增量能力单独提案。
- REPL history 是否需要持久化到用户目录，以及是否要按 alias / 工作目录隔离历史文件。
- Windows REPL 是否在 MVP 就支持与 Unix shim 等价的 alias 状态补全展示，还是先提供纯 alias 名补全。
