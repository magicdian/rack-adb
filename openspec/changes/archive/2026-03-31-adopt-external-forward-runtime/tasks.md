## 1. Runtime 元数据与候选识别

- [x] 1.1 将 shared runtime registry 的 `origin` 语义切换为 `managed | external`，并兼容读取历史 `created / reused / recovered` 值为 `managed`
- [x] 1.2 为 `tcp-forward` 增加 external candidate 识别能力，基于 `adb devices` 与 `adb forward --list` 按 `via + remote_port` 找到匹配的 localhost target

## 2. Acquire / Release 语义扩展

- [x] 2.1 更新 `tcp-forward` acquire 流程，在 registry 缺失或不可复用时接管健康 external target，并写入 `origin=external` 的 runtime registry
- [x] 2.2 更新 `tcp-forward` acquire 流程，在发现 matching external target 为 `offline` 时先执行单点 `adb disconnect`，再创建新的 `origin=managed` runtime
- [x] 2.3 按 `origin` 分流 cleanup：`managed` 保持 `disconnect + forward --remove`，`external` 只释放 owner 并清理 registry

## 3. 验证与说明

- [x] 3.1 为 external healthy adoption、external offline rebuild、历史 origin 兼容和 external last-owner cleanup 补充自动化测试
- [x] 3.2 更新 README 与相关用户说明，明确 external forward runtime 的接管规则、offline 收敛规则和 cleanup 边界
