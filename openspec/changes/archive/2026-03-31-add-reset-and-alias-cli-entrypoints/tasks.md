## 1. Shell 上下文与 alias 校验

- [x] 1.1 扩展 shim shell 初始化脚本与 `chdev` 解析，支持 `chdev --clear` 在当前 shell 中恢复到 `(radb)` 空环境。
- [x] 1.2 在配置校验、setup 编辑保存和 Discovery 导入路径中统一执行命令安全 alias 校验，覆盖空格、保留名和命令层冲突名称。

## 2. Alias 直接命令入口

- [x] 2.1 扩展 shim 生成逻辑，在当前 `radb` shell 的临时 `bin/` 目录中为每个 alias 生成同名可执行入口。
- [x] 2.2 新增内部 alias 命令分发路径，按 alias 解析 transport、改写 adb 参数、过滤 `devices` 输出，并保持交互式 stdio 透传。
- [x] 2.3 为 alias 一次性命令接入 forward runtime 的 acquire/release 清理，确保命令结束后不遗留错误 owner 持有，也不改写当前 shell 上下文。

## 3. 验证与说明

- [x] 3.1 为 `chdev --clear`、alias 命名校验、alias 直接命令和 forward cleanup 补充自动化测试。
- [x] 3.2 更新 README 和帮助文本，说明 `chdev --clear`、`<alias> <adb-args...>` 的用法、alias 命名限制，以及“alias shim 仅在新打开的 radb shell 中刷新”的行为。
