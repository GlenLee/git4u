# Git4U

> 用 Rust + Tauri 2 + Vue 3 打造的跨平台桌面 Git 客户端：轻量、透明、有退路。

## 为什么是 Git4U

很多 Git 客户端都在做同一件事：把命令藏到按钮后面。但用久了会发现新的麻烦——为了提交几行代码要打开整个 IDE；大仓库里看历史先转圈；出错时只看到一段 `fatal: ...`；一次误操作就可能丢掉半天工作。

Git4U 想解决的就是这些日常小事故。它是一个独立的桌面 Git 客户端，Rust 负责后端，Tauri + 系统 WebView 负责界面；不重新实现 Git，而是把系统 git 的能力做成看得懂、可回退的操作。

**它适合这样的你**

- 只想提交、看历史、切分支，不想为一次操作启动 IDE。
- 受够了大仓库卡顿、含糊报错和「点了就回不去」的按钮。
- 愿意用图形界面，但仍想知道每个操作对应的 Git 命令。

**它现在能带来的不同**

- **轻量**：Rust + 系统 WebView，不背 Electron / JVM 的启动和常驻开销。
- **透明**：读写走系统 git CLI，行为与命令行一致；提交面板和错误详情给出等价命令。
- **出错说人话**：结构化错误、问题抽屉、原因链和建议动作；认证失败可以直接跳到对应凭证。
- **有退路**：Amend 自动留备份引用，commit / amend / undo 写 Journal；提交后可撤销，历史里也能撤销到未推送的提交，改动不会丢。
- **隐私优先的 AI**：默认关闭；只有你点击「AI 填写」时才把已暂存 diff 发到你配置的接口，支持 OpenAI 兼容 / OpenAI Responses / Anthropic / Gemini / 自定义。
- **凭证不落明文**：地址级账号 / Token 存系统钥匙串，单次注入，不写 `.gitconfig`。
- **顺手还能体检**：工具页检查大文件、忽略规则、行尾、对象、reflog、锁和疑似密钥，并能从备份或 reflog 直接建恢复分支。
- **看得舒服**：中文 / English、暗 / 亮 / 跟随系统；文件预览有语法高亮，图片和 SVG 差异可以直接看。

> 项目仍在早期阶段：功能可用，但尚未发布正式安装包；完整范围与已知缺口见下文。

## 当前状态

当前落地的是 **M0 垂直切片 + M1 增量 + 部分 M2 切片**：

> M0：打开仓库 → 工作区状态 → 差异 → 暂存 → 提交 → 历史 → 分支浏览 / 本地检出
> M1：设置、地址级凭证、URL 导入、Fetch / Pull / Push、问题抽屉、i18n、.gitignore 模板
> 已提前接入的 M2 / 超基线增量：工具页、AI 提交信息、图片 / SVG 差异、文件预览语法高亮、按提交撤销、操作日志

完整设计见 [`docs/`](./docs)，静态原型见 [`prototype/`](./prototype)。`docs/14` 的范围表尚未同步最近的 M2 切片；**功能是否存在以本 README 的「已实现」为准**，AI 等超基线增量需在下次重基线时补裁决。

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
docs/                  # 详细设计文档
prototype/             # 静态原型页面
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
cargo test --manifest-path rust/Cargo.toml --workspace   # 22 项通过，1 项钥匙串用例按需跳过
pnpm --dir app test              # 10 个测试文件 / 55 个前端测试
pnpm --dir app build             # vue-tsc + Vite 生产构建
pnpm --dir app tauri build --debug --no-bundle
```

## 已实现

### 仓库与工作区

- 打开 / 移除本地仓库，仓库列表持久化到应用数据目录（`repos.json`）；仪表盘展示分支、未提交 / 冲突数、体积、提交数、最近提交与失效路径
- 从 URL 导入仓库：`git clone`（HTTPS / SSH，按地址匹配凭证与代理），目标位置与文件夹名由用户指定，导入前展示最终路径确认；可设置默认工作目录作为预设位置
- 工作区：已暂存 / 未暂存（含未跟踪）/ 冲突三组，平铺 / 树形目录切换，未跟踪文件可展开到具体文件；支持整个文件与目录级暂存 / 取消暂存
- `.gitignore` 模板（语言 / IDE / OS）生成、追加或覆盖
- 状态自动刷新可配置为 3 / 5 / 10 秒或关闭（默认 5 秒），操作后仍会立即刷新

### 差异与文件预览

- 差异：并排 / 行内、未跟踪文件合成 diff、二进制识别、行号与增删统计
- 图片以 data URL 预览；SVG 差异提供修改前 / 修改后渲染对比
- 工具页与分支页的只读文件预览：512 KB 截断、二进制识别、路径越界拒绝、常用语言语法高亮
- 行级 / 块级暂存与 discard 未实现，差异目前只读

### 提交与历史

- 提交：空消息 / 无暂存拦截、hooks 开关、Amend（重写前有风险确认）、草稿持久化、Ctrl+Enter；提交面板可从顶栏滑出
- 提交前缀：内置 feat / fix / refa / doc / sty / test / chore / perf / build / release，可自定义类型、名称和前缀，并支持图标 / 文字切换
- AI 填写提交信息：按已暂存 diff 生成，支持自定义提示词、连通性测试；生成后自动套用匹配的提交前缀；不点击不发送
- 历史：提交图 lane 布局、消息 / hash / 作者搜索、提交详情（多行正文、父提交、作者、文件统计）、已推送 / 未推送 / 合并提交标记与图例、复制 hash 与 `git show` 命令
- 历史撤销：可撤销到当前分支祖先中尚未推送的提交；先预览将撤销的提交数，执行前自动建备份引用，改动保留在暂存区；已推送提交拒绝撤销

### 分支与标签

- 本地 / 远程 / 标签展示，upstream 与 ahead/behind；本地分支检出、基于 HEAD 新建分支；检出时脏工作区先确认
- 分支 / 标签可浏览该提交的文件树，并只读预览文件内容（常用语言语法高亮）
- 远程分支检出、删除、rename、merge / rebase 未实现；标签当前只读

### 工具页

- 顶栏「工具」（工作区之后）进入独立三栏页：左侧工作区文件树、中间只读文件预览、右侧维护工具
- 已提供仓库体检、大文件扫描、备份引用（可创建恢复分支、清理过期项）、`.gitignore` 编辑、忽略规则检查、行尾体检、对象 / fsck、reflog（可创建恢复分支）、锁与中间态、环境诊断、疑似密钥扫描（命中行可点击定位）
- 诊断默认只读；恢复分支只创建新分支，不影响提交与工作区；破坏性清理仍只给命令，规划见 [`docs/15`](./docs/15-工具页与维护工具规划.md)

### 同步、代理与凭证

- Fetch / Pull / Push；Pull 策略（merge / rebase / ff-only）、保护分支、推送前审计（落后远端 / 大文件 / 常见密钥模式）；支持自动 Fetch 间隔
- 默认单 remote；未开放 force push
- 网络代理：统一代理列表（http / https / socks5 / socks5h）、全局默认与仓库级直连 / 指定代理；通过环境变量注入，不写 `.gitconfig`
- 账户与凭证：地址级匹配（路径最长的优先）、账号密码 / Access Token、OS Keychain 存储、单次 askpass 注入、只读验证；克隆时也按地址匹配

### 设置、错误与体验

- 独立设置窗口（顶栏「设置」或 Ctrl+,），分区为 外观与语言 / 账户与凭证 / 代理 / 仓库默认行为 / 快捷键 / AI / 自动化 / 工作区 / 关于；支持搜索与分区恢复默认，修改即存，两个窗口同步
- 仓库级设置覆盖全局，保存到 `settings.json`；UI 偏好保存在 `localStorage["git4u.settings"]`
- 错误：`G4uError { kind, human, causeChain, suggestions, cliEquivalent }` 全链路结构化
- 问题处理：统一问题抽屉（状态栏 🛟 / toast「查看处理」/ 中间态横幅进入），展示结构化错误、技术细节与等价命令；`repo.refresh` / `repo.pick` / `app.retry` 建议可直接执行；中间态给出继续 / 中止 / 进度命令；认证失败可直达对应凭证的编辑框并标记「需更新」
- 操作日志：顶栏「日志」位于「设置」之前；按用户操作记录功能与实际执行的 git 命令、耗时和结果，自动轮询 / 自动 Fetch / 操作后的自动刷新不记录；支持搜索、只看失败、复制命令和清空日志
- 主题：`styles/tokens.ts` 单一来源，同时生成 CSS 变量与 Naive UI `themeOverrides`（暗 / 亮 / 跟随系统）

### 安全网

- commit / amend 写入 `journal.jsonl`（pre/post oid、op、备份引用）；Amend 前自动创建 `refs/git4u/backup/*`
- 提交后 toast 可撤销（soft reset，验 HEAD、暂存区保留、undo 前再备份）；历史可撤销到未推送的提交
- 备份引用有保留期，可在工具页查看、创建恢复分支或清理过期项；历史已排除备份引用
- reset / rebase / 删分支 / stash / force push 等破坏性操作尚未开放，统一 Precheck 尚未接入

## 明确边界

| 项 | 状态 | 说明 |
|---|---|---|
| Git 引擎 | 仅系统 git CLI | 读 / 写都在 `GitRead` / `GitWrite` 后；gitoxide 读路径、git2 写路径按设计后续评估 |
| 实时刷新 | 轮询 + 操作后刷新 | 可配置 3 / 5 / 10 秒或关闭，默认 5 秒；`notify` watcher（300ms 防抖）未接 |
| Journal / 备份引用 / Undo | 部分（commit / amend / undo） | Amend 前与 undo 前创建备份 ref；commit / amend / undo 写 JSONL Journal；提交后可 soft undo；reset / 删分支 / stash / push 等仍未接 Precheck 与 Journal |
| 行级 / 块级暂存 | 未实现（P1） | 需补丁引擎（`git apply --cached --unidiff-zero`）与 hunk / 行级操作；Discard 也未开放 |
| 远程分支检出 / 分支删除 | 未实现 | 当前只支持本地分支检出与新建；删除、rename、merge / rebase 未开放 |
| Tag CRUD | 未实现（P1） | 标签当前只读展示，无创建 / 删除 / 推送 |
| Stash / 冲突向导 | 未实现（P2） | Stash 与一次一处的合并向导均未接入；冲突目前只显示文件列表 |
| Fetch / Pull / Push | 基础实现 | 默认单 remote；无 force push；推送审计覆盖保护分支 / 落后远端 / 大文件 / 常见密钥模式；支持代理 |
| AI | 基础实现（可选） | 提交信息生成，支持 OpenAI 兼容 / Responses / Anthropic / Gemini / 自定义；仅用户点击时发送已暂存 diff；配置（含 API Key）目前保存在本机 `localStorage`，尚未迁入 Keychain，也未扩展到其他 AI 场景 |
| 网络代理 | 基础实现 | 统一代理列表 + 仓库级直连 / 指定代理；通过环境变量注入，不写 `.gitconfig` |
| 账户与凭证 | 基础实现 | 地址级 HTTPS 匹配 + Keychain + askpass 单次注入；仓库显式绑定、OAuth、失败来源联动待接 |
| 工具页 | 只读诊断 + 安全恢复 | 目录树 + 预览 + 体检 / 大文件 / 备份 / ignore / EOL / 对象 / fsck / reflog / 锁 / 环境 / 密钥扫描；恢复分支已接；移动分支、锁删除、gc、未跟踪清理需 P0 安全层 |
| 国际化 | 简体中文 / English 界面切换 | 前端文案已覆盖；后端错误文案仍为中文 |
| 问题处理 | 统一问题抽屉 + 凭证直达（P0 + P2 部分） | 中间态命令指引、错误建议动作、认证失败直达凭证编辑框；继续 / 中止、401/403 细分、冲突与来源联动待接入 |
| CI / CSP | 未接 / 开发期关闭 | 无 CI、无差分测试；CSP 为 `null`，生产前必须收紧 |
| 发行 | 脚本发布 | `node scripts/release.mjs x.y.z` 改版本、构建安装包、打标签、推送并（装有 gh 时）建 GitHub Release；自动更新与代码签名未接 |

## 后续关键路径

1. **P0**：接入统一 Precheck（脏工作区 / 中间态 / 保护分支）；把备份引用、Journal 与 Undo 扩展到 reset / 删分支 / stash / push；CI + 黄金仓库差分测试 + IPC 契约测试；CSP 与进程清理。
2. **P1**：hunk / 行级暂存、Discard、完整提交前检查、远程分支检出、安全删分支、基本 Tag、Diff 可用性、后端错误 i18n。
3. **P2**：合并 / 冲突向导、Stash、中间态 continue/abort、急救中心 S01–S08/S13、分叉拉取与 force push 门禁、凭证失败向导、轻量任务条。
4. **AI 收敛**：把 API Key 迁入系统钥匙串或等价的安全存储；继续坚持默认关闭、点击才发送，并明确展示发送范围；其他 AI 场景在安全基线完成前不扩展。

已交付的设置、凭证、同步、i18n、问题抽屉、`.gitignore` 模板、工具页、AI 提交信息、图片 / SVG 差异、语法高亮、按提交撤销与操作日志不重做；后续只在同一安全模型内收敛。完整裁决见 [`docs/14`](./docs/14-实现范围与风险基线.md)。

## 新增功能时的边界

- 所有写操作只加在 `g4u-ops`；不要在 `g4u-server` 或前端拼 git 命令。
- 新错误必须补齐四件套，并在前端展示可执行建议。
- 前端颜色只引用语义 token，不写裸色值；大数组状态用 `shallowRef` 整段替换。
- AI 只能发送用户显式触发的数据；API Key / Token 不得进入日志、URL 或命令预览。
- Rust 命令统一在 `rust/` 下执行；Tauri 命令统一在 `app/` 下执行。
