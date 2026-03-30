## 上下文

`radb` 的产品目标不是替代 `adb`，而是把零散的 transport 细节包装成稳定的“设备上下文”。本次设计聚焦 macOS/Linux 的 interactive shell 体验，暂不覆盖 Windows，也不构建独立 REPL。

当前仓库仍处于起步阶段，因此这份设计需要同时定义产品边界、配置模型、shell 集成方式和 transport 生命周期。

```text
┌─────────────┐     ┌──────────────────────┐
│ radb setup  │ --> │ radb.toml + TUI      │
└─────────────┘     └──────────┬───────────┘
                               │
                 ┌─────────────┼─────────────┐
                 ▼             ▼             ▼
             usb recipe   tcp-direct    tcp-forward
                                             │
                                             ▼
                                  typed upstream reference
                                             │
┌──────────────┐    inject prompt/PATH    ┌──┴──────────────┐
│ radb <alias> │ -----------------------> │ shim shell      │
└──────────────┘                          │ (zsh/bash)      │
                                          └──┬──────────────┘
                                             ▼
                                       adb shim wrapper
                                             ▼
                                          real adb
```

约束：

- 不能要求用户长期修改 shell 配置文件才能使用核心能力。
- profile 需要同时描述 USB、直连 TCP 和 forward TCP。
- forward 产生的 localhost target 是运行时结果，不应作为持久化身份。
- 用户需要明确的环境标识，避免在错误设备上执行调试命令。

## 目标 / 非目标

**目标：**

- 提供 `radb setup` 首次引导，创建可版本化的 `radb.toml` 并直接进入配置 TUI。
- 以统一的数据模型描述 `usb`、`tcp-direct`、`tcp-forward` 三类 profile。
- 提供 shim shell 体验：进入 alias 后可直接使用 `adb shell`、`adb install` 等命令，无需手工补 `-s`。
- 在 shell prompt 中显示当前环境前缀，例如 `(radb:test_dev_1)`。
- 仅在激活 forward profile 时建立 `adb forward` 和 `adb connect 127.0.0.1:<local>`，并在切换或退出时执行 best-effort cleanup。
- 为 `chdev` 提供 alias 切换能力，并让 completion 能展示当前设备状态信息。

**非目标：**

- Windows、PowerShell、CMD 支持。
- 独立 REPL、Unix 命令模拟、或跨平台统一命令语言。
- 后台 daemon、常驻服务或远程同步。
- 对用户现有 shell 配置做永久性侵入式修改。

## 决策

### 1. 采用 shim shell，而不是 REPL

选择理由：

- 用户仍然运行真实 shell，因此保留原生的管道、重定向、历史记录、alias 和外部命令能力。
- `radb` 只负责注入设备上下文，不需要重新实现 shell 语法。
- 当前提案明确先不做 Windows，POSIX shell 集成带来的回报高于自建 REPL。

备选方案：

- REPL：跨平台一致性更强，但会快速演变成自造 shell，超出本次提案范围。
- 仅提供 `radb exec <alias> -- <cmd>`：适合非交互场景，但无法满足“像 conda 一样进入环境”的体验目标。

### 2. 使用 typed transport recipe，而不是 alias 引用

配置中的 profile 使用稳定 transport 描述，而不是互相引用 alias。

建议模型：

```toml
version = 1
adb_path = "/opt/homebrew/bin/adb"

[profiles.test_dev_1]
alias = "test_dev_1"
kind = "usb"
serial = "R3CT30XXXX"

[profiles.lab_wifi]
alias = "lab_wifi"
kind = "tcp-direct"
host = "192.168.10.23"
port = 5555

[profiles.box_debug]
alias = "box_debug"
kind = "tcp-forward"
via = { kind = "usb", serial = "R3CT30XXXX" }
remote_port = 5555
```

选择理由：

- alias 可被重命名，不适合作为 forward 上游的稳定身份。
- `via` 需要同时支持 USB 上游和直连 TCP 上游，typed reference 能明确区分 `serial` 与 `host:port`。
- forward 建立后的 `127.0.0.1:<local>` 是运行时产物，只存在于 session，不写回配置。

备选方案：

- alias 引用：人类可读，但重命名和重定义会导致漂移。
- 单字符串引用：实现简单，但无法可靠区分 USB identity 与 TCP endpoint。

### 3. 配置与运行时状态分离

持久化配置放在系统标准用户配置目录：

- macOS: `~/Library/Application Support/radb/radb.toml`
- Linux: `${XDG_CONFIG_HOME:-~/.config}/radb/radb.toml`

运行时状态通过环境变量和临时 shell 注入保存，例如：

- `RADB_ACTIVE_ALIAS`
- `RADB_ACTIVE_TARGET`
- `RADB_ACTIVE_KIND`
- `RADB_REAL_ADB`
- `RADB_FORWARD_LOCAL_PORT`
- `RADB_FORWARD_UPSTREAM`

选择理由：

- 避免把一次会话里的随机 localhost 端口污染到配置文件。
- 环境变量天然适合让 `adb` shim、prompt 和 `chdev` 共享上下文。
- shell 退出时可以通过 trap 做 best-effort cleanup，而无需引入守护进程。

备选方案：

- 把 runtime port 写回 `radb.toml`：会造成 stale state，且难以区分当前会话与历史会话。
- 引入数据库或常驻状态服务：复杂度与当前需求不匹配。

### 4. `radb setup` 使用 `ratatui + crossterm`

TUI 划分为三个主视图：

- `General`: 配置 `adb_path`、默认 shell、发现策略
- `Profiles`: profile 列表、详情编辑、增删改查
- `Discovery`: 扫描当前连接，导入为 profile

选择理由：

- `ratatui` 足以支撑列表、表单、状态栏、modal 和周期刷新。
- `crossterm` 适合 macOS/Linux 终端后端。
- 与将来测试 TUI 状态机的需求兼容。

备选方案：

- `dialoguer`：适合轻量向导，但不适合后续 profile 管理界面。
- GUI 桌面应用：超出 CLI 产品定位。

### 5. shell 适配采用“子 shell + 注入脚本”模型

`radb` 启动 alias 环境时：

1. 解析用户 shell 类型，初期支持 `zsh` 与 `bash`
2. 生成一次性 init 脚本
3. 启动交互式子 shell，并在保留用户原有 rc 行为的前提下注入：
   - `PATH` 前置，优先命中 `adb` shim
   - `chdev` 函数
   - `deactivate` / cleanup trap
   - prompt 前缀逻辑

prompt 规则：

- 空环境：`(radb)` + 原 prompt
- alias 环境：`(radb:<alias>)` + 原 prompt

选择理由：

- 能保留用户原有 shell 体验，同时提供清晰的环境标识。
- 不要求用户手动在 rc 文件里加初始化代码才能使用核心路径。
- `chdev` 可在同一 shell 内切换 alias，而不必层层嵌套子 shell。

备选方案：

- 让用户自行 `eval "$(radb hook zsh)"`：长期更优雅，但首次上手成本更高，可以后续补充。
- 每次 `chdev` 都 `exec radb <alias>`：实现简单，但会丢失部分当前 shell 上下文。

### 6. `adb` shim 只在必要时自动注入 target

shim 行为：

- 空环境：透明透传到真实 `adb`
- alias 环境：
  - `adb devices` / `adb devices -l` 输出仅保留当前 alias 对应的真实 target
  - 对未显式指定 target 的命令，自动插入 `-s <resolved_target>`
  - 显式指定 `-s` / `-d` / `-e` / `-t` 的命令保持原样透传

效果示例：

```text
chdev test_dev_1
adb shell
=> real adb -s R3CT30XXXX shell
```

选择理由：

- 满足“像 conda 一样进入设备环境”的核心体验。
- 保留 power user 手工指定 target 的逃生口。
- 对 `adb devices` 做过滤，能让环境语义更自洽。

备选方案：

- 强制拒绝显式 target 参数：环境更严格，但会降低排障灵活性。
- 只包装 `adb shell`：过于局部，无法覆盖 install、logcat、pull 等常见命令。

### 7. forward profile 采用 lazy activation + best-effort cleanup

激活 `tcp-forward` profile 时：

1. 解析 `via`
2. 若 `via` 是 `tcp-direct` 且当前未连接，则先 `adb connect <host>:<port>`
3. 在本地分配一个随机可用端口
4. 执行 `adb -s <upstream_target> forward tcp:<local> tcp:<remote_port>`
5. 执行 `adb connect 127.0.0.1:<local>`
6. 将 `127.0.0.1:<local>` 作为当前 alias 的 resolved target

离开该 alias 时：

1. `adb disconnect 127.0.0.1:<local>`
2. `adb -s <upstream_target> forward --remove tcp:<local>`

选择理由：

- 只有在真正进入 alias 时才创建转发链路，更贴近用户心智。
- 随机本地端口避免多个 forward profile 或并发 shell 之间的冲突。
- cleanup 聚焦当前会话，不要求 `radb` 常驻。

备选方案：

- 在配置里固定 `local_port`：可读性更高，但端口冲突和 stale state 风险更大。
- 启动时预建所有 forward：资源浪费，也会放大故障面。

### 8. 自动发现以 live adb 状态为准

导入逻辑基于以下数据源：

- `adb devices -l`
- `adb forward --list`

导入策略：

- USB target 导入为 `usb` profile，记录 serial 和 alias
- 直连 `ip:port` target 导入为 `tcp-direct` profile
- 若发现 `127.0.0.1:<local>` target 且 `adb forward --list` 中存在对应 local 映射，则导入为 `tcp-forward` profile，并记录 upstream 与 `remote_port`，而不是把 localhost target 当成长期身份

选择理由：

- 导入结果更接近用户真正要复用的连接方式，而不是一次性 session 结果。
- 对 forward 的识别依赖 live adb 视图，可避免把临时 localhost 误建模为直连 TCP。

备选方案：

- 只导入 `adb devices -l`：会丢失 forward 语义。
- 手工创建所有 profile：上手慢，不利于首次 adoption。

## 风险 / 权衡

- shell 适配差异较大 -> 通过 shell adapter 抽象隔离 `zsh`/`bash` 注入逻辑，先聚焦 POSIX shell。
- 复杂 prompt 框架可能冲突 -> 仅做前缀追加，保留用户原 prompt 主体，不重建整个 prompt。
- `adb devices` 与 `adb forward --list` 输出存在边界情况 -> 建立解析测试夹具，并把未知条目标记为“无法自动导入”而不是静默猜测。
- 本地随机端口存在分配竞争窗口 -> 采用“探测可用端口 + `adb forward` 重试”的策略。
- shell 异常退出可能留下 stale forward -> 使用 shell trap 做正常路径 cleanup，并在后续版本补充 `radb doctor` 作为回收工具。

## 迁移计划

- 首次发布无存量用户迁移成本，用户通过 `radb setup` 创建 `version = 1` 的配置文件。
- `radb` 在未检测到配置文件时停止进入 shell，并提示运行 `radb setup`。
- 未来若配置结构升级，通过 `version` 字段执行显式迁移；未迁移成功时回退为只读提示，不静默改写配置。

## 待定问题

- `bash` 的 completion 注释能力弱于 `zsh`，MVP 是否允许 `zsh` 展示“alias + 状态”，而 `bash` 只做纯 alias completion。
