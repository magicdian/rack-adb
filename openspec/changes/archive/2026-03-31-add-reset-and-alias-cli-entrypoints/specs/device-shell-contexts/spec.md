## 新增需求

### 需求:系统必须支持在当前 shim shell 中恢复到 radb 空环境
系统必须允许用户在不退出当前 `radb` shim shell 的前提下，从当前 alias 环境恢复到 `(radb)` 空环境；当前版本必须通过 `chdev --clear` 提供该能力。

#### 场景:从 alias 环境清空上下文
- **当** 用户当前 shell prompt 为 `(radb:test_dev_1)`
- **当** 用户执行 `chdev --clear`
- **那么** 系统必须释放当前 alias 持有的运行时资源
- **那么** 系统必须清空当前 shell 的活动 alias 与 target 环境变量
- **那么** shell prompt 必须恢复为 `(radb)`

#### 场景:清空后查看 devices 列表
- **当** 用户刚刚执行过 `chdev --clear`
- **当** 用户随后执行 `adb devices`
- **那么** 系统不得再按旧 alias 过滤输出
- **那么** 输出必须重新展示 adb server 当前可见的完整 devices 列表

#### 场景:在空环境中重复执行清空
- **当** 用户当前 shell prompt 已经是 `(radb)`
- **当** 用户执行 `chdev --clear`
- **那么** 系统必须保持当前 shell 处于空环境
- **那么** 该操作不得因为“当前没有活动 alias”而失败

## 修改需求
<!-- 无 -->

## 移除需求
<!-- 无 -->
