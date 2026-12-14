[English](./README.md) | 简体中文

# Git4U (Git tool built for you 为您而做的Git管理工具)

> 用 Rust + Tauri 2 + Vue 3 构建的跨平台桌面 Git 客户端。

Git4U 的目标很明确：**比 SourceTree、IDEA 内置 Git、GitHub Desktop 等主流工具更好用。**

这里的“更好用”指四件具体的事：

- **快**：Rust 后端 + 系统 WebView，不背 Electron / JVM 的启动和常驻开销；打开仓库、看状态、翻历史不用先等转圈。
- **顺手**：提交、看历史、切分支不必启动 IDE，常用操作一到两步完成。
- **明白**：错误给出原因链、建议动作和等价 git 命令，不把 `fatal:` 原文直接甩给用户。
- **能退**：提交写入操作日志；amend、撤销、合并和冲突处理前自动留下备份引用。

Git4U 不重新实现 Git：读写都交给系统 git CLI，界面只负责把结果讲清楚。适合愿意用图形界面、但希望每一步都与命令行一致的人，也适合被大仓库卡顿、含糊报错和“点了就回不去”折腾过的用户。

目前可以日常使用，尚未发布正式版本。本文的功能清单按代码实际状态维护；设计文档保留在本地 `docs/`，未纳入版本库。

## 目录

```text
rust/                  # Rust 工作区（Cargo.toml / Cargo.lock / target 都在这里）
  crates/
    g4u-model/         # 领域模型 + IPC 契约（serde camelCase，无 IO）
    g4u-core/          # GitRead / GitWrite trait + 系统 git CLI 引擎
    g4u-cred/          # 地址级凭证元数据 + OS Keychain + askpass 注入
    g4u-ops/           # 仓库会话池、版本号、写互斥、用例编排
    g4u-server/        # Tauri command 薄壳（commands 子模块）
app/                   # Tauri 官方同构根目录
  src/                 # Vue 3 + TypeScript + Naive UI（Vite）
    lib/               # i18n、AI 请求、提交前缀、提交图布局、问题映射
  src-tauri/           # Tauri 2 壳（窗口、能力、图标）
docs/                  # 设计文档（本地保留）
```

依赖方向：`server → ops → core → model`。前端只经 `app/src/ipc/` 访问后端，不含 Git 语义。
`app/src-tauri` 通过 `package.workspace = "../../rust"` 加入工作区，构建产物统一在 `rust/target`。

## 运行

前置：Node 22+、pnpm 11+、Rust stable、系统 git ≥ 2.34、WebView2（Windows 自带）。

```bash
pnpm --dir app install
pnpm --dir app tauri dev         # 启动 Vite + Tauri 窗口
```

只做视觉预览（使用内存演示数据，不读磁盘仓库）：

```bash
pnpm --dir app dev               # http://localhost:1420
```

## 已验证

```bash
cargo test --manifest-path rust/Cargo.toml --workspace   # 31 项通过，1 项钥匙串用例按需跳过
pnpm --dir app test              # 10 个测试文件 / 56 个前端测试
pnpm --dir app build             # vue-tsc + Vite 生产构建
pnpm --dir app tauri build --debug --no-bundle
```

## 已实现

### 仓库与工作区

- 打开 / 移除本地仓库，列表持久化到应用数据目录（`repos.json`）；仪表盘展示分支、未提交与冲突数、仓库体积、提交数、最近提交和失效路径。
- 从 URL 导入仓库：`git clone`（HTTPS / SSH，按地址匹配凭证与代理），目标位置和文件夹名由用户指定，导入前确认最终路径；可设置默认工作目录。
- 工作区按已暂存 / 未暂存（含未跟踪）/ 冲突分组，支持平铺与树形目录、未跟踪文件展开到具体文件，以及文件级和目录级暂存 / 取消暂存。
- `.gitignore` 模板（语言 / IDE / OS）生成、追加或覆盖。
- 状态自动刷新可设为 3 / 5 / 10 秒或关闭（默认 5 秒），操作后立即刷新。

### 差异与文件预览

- 差异支持并排 / 行内、未跟踪文件合成 diff、二进制识别、行号与增删统计。
- 图片以 data URL 预览；SVG 提供修改前 / 修改后的渲染对比。
- 工具页和分支页可只读预览文件：512 KB 截断、二进制识别、路径越界拒绝、常用语言语法高亮。
- 行级 / 块级暂存和 discard 尚未实现，差异目前只读。

### 提交与历史

- 提交：空消息 / 无暂存拦截、hooks 开关、Amend（重写前风险确认）、草稿持久化、Ctrl+Enter；提交面板可从顶栏滑出。
- 提交前缀：内置 feat / fix / refa / doc / sty / test / chore / perf / build / release，可自定义类型、名称和前缀，支持图标 / 文字切换。
- AI 填写提交信息：按已暂存 diff 生成，支持自定义提示词和连通性测试；生成后自动套用匹配的提交前缀，不点击不发送。
- 历史：提交图 lane 布局、消息 / hash / 作者搜索、提交详情（多行正文、父提交、作者、文件统计）、已推送 / 未推送 / 合并提交标记与图例、复制 hash 与 `git show` 命令。
- 历史撤销：可撤销到当前分支祖先中尚未推送的提交；先预览将撤销的提交数，执行前自动建备份引用，改动保留在暂存区；已推送提交拒绝撤销。

### 分支与标签

- 展示本地 / 远程 / 标签，以及 upstream 与 ahead/behind；支持本地分支检出、基于 HEAD 新建分支，检出时工作区有改动会先确认。
- 分支和标签可浏览对应提交的文件树，并只读预览文件内容。
- 附注标签展示 tagger、时间、说明，以及所指提交的信息和文件统计。
- 手动合并分支的后端命令已具备，界面入口尚未开放；远程分支检出、删除、rename 和独立 rebase 未实现（Pull 可选 rebase 策略）；标签只读。

### 冲突处理

- 仓库处于 merge / rebase / cherry-pick / revert 中间态时，可从工作区冲突分组、中间态横幅或问题抽屉进入冲突向导；拉取产生冲突后也会自动弹出。关闭向导不会丢失现场。
- 向导分五步：诊断 → 总览 → 逐文件解决 → 安全检查 → 收尾。逐文件可选择保留我的 / 保留对方 / 两者都要，二进制、一方删除另一方修改等形态有对应选项，确认前给出结果预览。
- 收尾前检查残留合并标记、未解决文件和行尾一致性；合并场景填写提交信息并完成提交，rebase 等场景继续原流程；放弃需要输入确认词。
- 进入向导时创建备份引用，逐文件解决、收尾和放弃都写入操作日志。
- 当前只提供傻瓜模式，逐块引导和直接编辑合并结果未开放；bisect 不支持在向导中收尾。

### 同步、代理与凭证

- Fetch / Pull / Push；Pull 策略支持 merge / rebase / ff-only，可设置保护分支、推送前审计（落后远端 / 大文件 / 常见密钥模式）和自动 Fetch 间隔。
- 默认单 remote；未开放 force push。
- 网络代理：统一代理列表（http / https / socks5 / socks5h），全局默认与仓库级直连 / 指定代理；通过环境变量注入，不写 `.gitconfig`。
- 账户与凭证：地址级匹配（路径最长的优先）、账号密码 / Access Token、OS Keychain 存储、askpass 单次注入；克隆时也按地址匹配。
- 凭证验证通过仓库中匹配的远端地址执行只读 `ls-remote`，预置 Basic 认证头，公共仓库也能真正校验 Token；只有发生真实认证失败才标记「需更新」。
- 设置页提供 GitHub / GitLab / Gitee / Bitbucket 的凭证申请入口，点击后用系统浏览器打开；地址为空时自动填入对应域名。

### 工具页

- 顶栏「工具」进入独立三栏页：左侧工作区文件树、中间只读文件预览、右侧维护工具。
- 提供仓库体检、大文件扫描、备份引用（可创建恢复分支、清理过期项）、`.gitignore` 编辑、忽略规则检查、行尾体检、对象统计 / fsck、reflog（可创建恢复分支）、锁与中间态、环境诊断、疑似密钥扫描（命中行可点击定位）。
- 诊断默认只读；恢复分支只创建新分支，不影响提交与工作区；破坏性清理仍只给命令。

### 设置、错误与日志

- 独立设置窗口（顶栏「设置」或 Ctrl+,），分为外观与语言 / 账户与凭证 / 代理 / 仓库默认行为 / 快捷键 / AI / 自动化 / 工作区 / 关于；支持搜索和分区恢复默认，修改即存，两个窗口同步。
- 仓库级设置覆盖全局，保存到 `settings.json`；UI 偏好保存在 `localStorage["git4u.settings"]`。
- 错误统一为 `G4uError { kind, human, causeChain, suggestions, cliEquivalent }`，从 core 到前端保持结构。
- 问题抽屉汇总结构化错误、技术细节和等价命令；`repo.refresh` / `repo.pick` / `app.retry` 等建议可直接执行，认证失败可直达对应凭证编辑框，冲突问题可打开冲突向导。
- 操作日志位于顶栏「设置」之前，按用户操作记录功能、实际执行的 git 命令、耗时和结果；自动轮询、自动 Fetch、操作后的自动刷新不记录，支持搜索、只看失败、复制命令和清空。
- 主题由 `styles/tokens.ts` 单一来源生成 CSS 变量和 Naive UI `themeOverrides`，支持暗 / 亮 / 跟随系统。

### 安全网

- commit / amend / undo / 合并 / 冲突解决写入 `journal.jsonl`（pre/post oid、op、备份引用）；amend、undo、合并和冲突向导前创建 `refs/git4u/backup/*`。
- 提交后 toast 可撤销（soft reset，保留暂存区，撤销前再备份）；历史可撤销到未推送的提交。
- 备份引用有保留期，可在工具页查看、创建恢复分支或清理过期项；历史已排除备份引用。
- reset / 独立 rebase / 删分支 / stash / force push 等破坏性操作尚未开放，统一 Precheck 尚未接入。

## 明确边界

| 项 | 状态 | 说明 |
|---|---|---|
| Git 引擎 | 仅系统 git CLI | 读 / 写都在 `GitRead` / `GitWrite` 之后；gitoxide 读路径、git2 写路径留待后续评估 |
| 实时刷新 | 轮询 + 操作后刷新 | 可配置 3 / 5 / 10 秒或关闭，默认 5 秒；`notify` watcher（300ms 防抖）未接 |
| Journal / 备份引用 / Undo | 部分覆盖 | commit / amend / undo / 合并 / 冲突已接入；reset、删分支、stash、push 等仍未接 Precheck 与 Journal |
| 行级 / 块级暂存 | 未实现 | 需补丁引擎（`git apply --cached --unidiff-zero`）与 hunk / 行级操作；Discard 也未开放 |
| 冲突向导 | 基础实现 | 覆盖 merge / rebase / cherry-pick / revert 冲突；目前只有傻瓜模式，逐块引导、直接编辑和 bisect 收尾未开放 |
| 远程分支检出 / 分支删除 | 未实现 | 当前支持本地分支检出与新建；删除、rename、独立 rebase 未开放，手动合并只有后端命令 |
| Tag CRUD | 未实现 | 标签当前只读展示，无创建 / 删除 / 推送 |
| Stash | 未实现 | Stash 尚未接入；冲突处理走冲突向导 |
| Fetch / Pull / Push | 基础实现 | 默认单 remote；无 force push；推送审计覆盖保护分支、落后远端、大文件和常见密钥模式；支持代理 |
| AI | 基础实现（可选） | 提交信息生成，支持 OpenAI 兼容 / OpenAI Responses / Anthropic / Gemini / 自定义；仅用户点击时发送已暂存 diff；配置（含 API Key）保存在本机 `localStorage`，尚未迁入 Keychain，也未扩展到其他场景 |
| 网络代理 | 基础实现 | 统一代理列表 + 仓库级直连 / 指定代理；通过环境变量注入，不写 `.gitconfig` |
| 账户与凭证 | 基础实现 | 地址级 HTTPS 匹配 + Keychain + askpass 单次注入；认证失败可直达凭证，仓库显式绑定与 OAuth 未接 |
| 工具页 | 只读诊断 + 安全恢复 | 体检、大文件、备份、ignore、EOL、对象、fsck、reflog、锁、环境、密钥扫描均已接入；移动分支、锁删除、gc、未跟踪清理需要安全层支持 |
| 国际化 | 简体中文 / English | 界面、错误标题与建议已覆盖；后端原始错误详情和部分数据仍为中文 |
| 问题处理 | 统一问题抽屉 | 中间态命令指引、错误建议动作、认证失败直达凭证、冲突向导入口已接；冲突与错误来源的进一步联动待补 |
| CI / CSP | 未接 / 开发期关闭 | 无 CI、无差分测试；CSP 为 `null`，生产前必须收紧 |
| 发行 | 脚本发布 | `node scripts/release.mjs x.y.z` 改版本、构建安装包、打标签、推送并（装有 gh 时）创建 GitHub Release；自动更新和代码签名未接 |

## 后续

- **安全层**：接入统一 Precheck（脏工作区 / 中间态 / 保护分支），把备份引用、Journal 和 Undo 扩展到 reset、删分支、stash、push；补齐 CI、黄金仓库差分测试、IPC 契约测试，收紧 CSP 并清理进程。
- **日常操作**：hunk / 行级暂存、Discard、完整提交前检查、远程分支检出、安全删分支、手动合并入口、基本 Tag 和后端原始错误详情 i18n。
- **冲突与中间态**：冲突向导的逐块引导与直接编辑、bisect 收尾，以及更多冲突来源的前置分流。
- **AI 收敛**：把 API Key 迁入系统钥匙串或等价的安全存储；继续坚持默认关闭、点击才发送，并明确展示发送范围。

## 开发约定

- 所有写操作只加在 `g4u-ops`；不要在 `g4u-server` 或前端拼 git 命令。
- 新错误必须补齐 `kind` / `human` / `causeChain` / `suggestions` / `cliEquivalent`，并在前端展示可执行建议。
- 前端颜色只引用语义 token，不写裸色值；大数组状态用 `shallowRef` 整段替换。
- AI 只能发送用户显式触发的数据；API Key / Token 不得进入日志、URL 或命令预览。
- Rust 命令统一在 `rust/` 下执行；Tauri 命令统一在 `app/` 下执行。
