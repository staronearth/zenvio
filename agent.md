# Zenvio (静使) — Agent 开发指南

## 项目概述

- **项目名称**：Zenvio（静使）
- **项目定位**：AI-native enterprise personal Agent communication and collaboration platform（AI 原生企业级个人 Agent 通信与协作平台）。
- **设计权威文档（Source of Truth）**：
  - 系统架构与领域模型：[docs/architecture.md](./docs/architecture.md)
  - v0.1 MVP 里程碑与非目标：[docs/mvp-plan.md](./docs/mvp-plan.md)
- **当前阶段**：**v0.1 MVP 全部里程碑（M0–M4）已完成**，包含工程底座、Cargo Workspace + SQLite、OS Keyring + OpenAI/Anthropic 流式对话、轻量中继同步服务 + WS/REST + Outbox、Approval Gate + 规则委托、MCP（stdio/HTTP）工具桥接与本地 A2A 多 Agent 协同；Phase 2 规划（OIDC/SSO、E2EE、远端 A2A 联邦、移动端）详见 `docs/mvp-plan.md`。

## 技术栈（已定稿）

- **桌面端与后端**：**Rust Cargo Workspace + Tauri v2**（根 `Cargo.toml` 统一管理 `crates/zenvio-protocol`、`crates/zenvio-server` 与 `src-tauri/`），采用 **Local-First（bundled SQLite + 离线 Outbox）** 搭配轻量 Rust 中继同步服务（Axum + Tokio WebSocket 实时收发 + REST 单调 `seq` 增量同步）。
- **前端工具链与框架**：**Vite+ (`vp`)**（VoidZero 统一前端工具链，覆盖 Vite/Rolldown、Vitest、Oxlint、Oxfmt 与 Vite Task）+ **React 19 + TypeScript** + **Tailwind CSS v4 + shadcn/ui**，构建三栏极简（“静”）企业 IM 工作台（左栏导航/会话/目录、中栏消息流与内嵌审批卡片、右栏静使上下文/待审批/MCP 工具状态）。
- **Agent 运行时与扩展**：已完整实现 Rust 原生流式对话循环 + `LlmProvider`（OpenAI-compatible 与直连 Anthropic SSE 流式）+ OS Keyring（`SecretStore`）+ **Approval Gate 与委托规则引擎** + **MCP JSON-RPC 2.0 客户端（stdio / HTTP）** + **本地 A2A Agent Card 与多 Agent 协同任务生命周期**（远端联邦延后至 Phase 2）。
- **安全与密钥（v0.1）**：轻量账号 / Workspace Token + TLS；API Keys 与敏感凭据统一存储在操作系统钥匙串（OS `keyring`）。

## 仓库目录结构

```text
.
├── Cargo.toml                         # Rust Cargo Workspace 根配置
├── Cargo.lock                         # Workspace 共享依赖锁文件
├── agent.md                           # AI Agent 开发与协作指南
├── README.md                          # 项目简介
├── docs/
│   ├── architecture.md                # 系统架构、数据模型、同步与审批门禁设计
│   └── mvp-plan.md                    # v0.1 MVP 里程碑计划与 Phase 2 Backlog
├── crates/
│   ├── zenvio-protocol/               # 共享领域、同步、审批、A2A 与工作台协议类型
│   └── zenvio-server/                 # 轻量 Rust 中继与增量同步后端（Axum + SQLite + Token 鉴权 + WS 扇出 + REST）
├── src-tauri/                         # Tauri v2 桌面端后端（package: zenvio, lib: zenvio_lib）
│   ├── Cargo.toml
│   ├── build.rs
│   ├── tauri.conf.json                # productName: Zenvio, identifier: com.staronearth.zenvio
│   ├── capabilities/
│   ├── icons/
│   └── src/
│       ├── main.rs                    # 桌面端入口
│       ├── lib.rs                     # Tauri 启动、SQLite/Keyring/SyncEngine/McpManager 初始化与 IPC 注册
│       ├── commands.rs                # Tauri IPC 命令（工作台、会话、模型/中继/MCP 配置、密钥、审批、规则委托、A2A、同步与流式对话）
│       ├── db/mod.rs                  # bundled SQLite 迁移（含 relay_configs/a2a_tasks）、规则匹配、Outbox 与增量同步仓储
│       ├── approval/mod.rs            # ApprovalGateEngine（规则白名单放权/拦截 + 外发/MCP 执行 + A2A 状态联动）
│       ├── mcp/mod.rs                 # MCP JSON-RPC 2.0 客户端（stdio 子进程 + HTTP Bearer/Session）与工具缓存
│       ├── secrets/mod.rs             # SecretStore 抽象（OS Keyring 生产实现 + 测试内存实现）
│       ├── sync/mod.rs                # 桌面端 SyncEngine（WS 实时重连 + REST cursor 追赶 + 幂等 Outbox 刷新）
│       └── agent/
│           ├── a2a.rs                 # 本地 A2A Agent Card 注册与多 Agent 协同任务运行时
│           ├── runtime.rs             # 个人静使流式对话循环（注入已发现 MCP 工具摘要）、取消管理与本地 mock 测试
│           └── providers/             # LlmProvider trait（openai.rs / anthropic.rs SSE 流式）
├── index.html                         # 前端入口 HTML
├── package.json                       # 前端依赖与脚本（npm + vite-plus + Tailwind v4 + Tauri CLI）
├── package-lock.json                  # npm 锁文件
├── tsconfig.json                      # TypeScript 根配置
├── tsconfig.app.json                  # 前端应用 TypeScript 配置（含 @/* 路径别名）
├── tsconfig.node.json                 # Vite 配置 TypeScript 配置
├── vite.config.ts                     # Vite+ 统一配置（Tailwind v4、Tauri 1420 端口、fmt/lint 规则）
├── public/                            # 静态资源
└── src/                               # React 19 + TypeScript + Tailwind v4 前端源码
    ├── main.tsx
    ├── index.css                      # Tailwind CSS v4 入口与极简色板变量
    ├── App.tsx                        # 三栏工作台容器与 Tauri IPC 状态同步
    ├── lib/
    │   ├── protocol.ts                # 与 zenvio-protocol 对齐的 TS 协议类型
    │   ├── tauri.ts                   # Tauri IPC 封装与非 Webview 内存回退层
    │   ├── utils.ts                   # cn() 样式合并工具
    │   └── workbench.test.ts          # 工作台核心交互与回退逻辑单元测试
    └── components/
        ├── ui/                        # shadcn/ui 基础组件（Button/Badge/Card/Input/Textarea/Separator）
        └── workbench/                 # 三栏工作台组件（LeftSidebar/CenterStream/RightPanel/ApprovalCard/ModelSettingsDialog/NewConversationDialog）
```

## 核心架构不变量（必须遵守）

1. **双实体与默认审批门禁（Approval Gate Mandatory by Default）**：
   - 系统采用「人类 + 个人 Agent（静使）」双实体模型。
   - Agent 的外发消息、跨 Agent 委派与敏感 MCP 工具调用**默认必须经过审批门禁**，不得绕过；仅当显式命中用户确认保存的 `delegation_rules` 白名单时方可自动放行。
   - 待审批动作须以结构化卡片同时呈现在会话流与右栏审批面板，并支持 Approve、Edit-and-send、Reject 及“记住此类规则”。
2. **密钥永不明文落盘或泄漏**：
   - LLM API Keys、Workspace Token 与 MCP 敏感环境变量只能存储在 OS Keyring（`keyring`），SQLite 中仅保存引用标识（如 `api_key_ref`）。
   - 严禁将任何明文密钥写入 SQLite、日志文件、`localStorage`、错误堆栈或提交至 Git 仓库。
3. **Local-First 与幂等 Outbox 投递**：
   - 本地 SQLite 是客户端的真相源；所有外发消息必须先原子写入本地 `messages` 与 `outbox`（携带唯一 `client_msg_id`），通过 WebSocket 实时发送并在断线重连后结合 REST 单调 `seq` 增量同步幂等重放。
4. **保持实现与文档一致**：
   - 严禁在代码或文档中虚构尚未创建的目录、crate、表结构或脚本；若实际架构演进偏离 `docs/architecture.md` 或 `docs/mvp-plan.md`，须同步更新文档。

## 常用命令（已验证）

> 说明：若本机已全局安装 `vp`，可直接运行 `vp ...`；若未全局安装，可通过 `npm run <script>` 或 `npx vp ...` 调用项目内安装的 `vite-plus`。

### Rust Workspace 与后端

- 全工作区编译检查（`zenvio-protocol`、`zenvio-server`、`src-tauri`）：
  - `cargo check --workspace`
- 全工作区单元测试与集成测试：
  - `cargo test --workspace`
- 启动本地中继同步服务（默认监听 `127.0.0.1:8787`，可通过 `ZENVIO_BIND_ADDR` / `ZENVIO_WORKSPACE_TOKEN` / `ZENVIO_SERVER_DB` 配置）：
  - `ZENVIO_WORKSPACE_TOKEN=zenvio-dev-token cargo run -p zenvio-server`

### 前端开发与检查

- 启动前端开发服务器（监听 `http://localhost:1420`，`strictPort: true`）：
  - `npm run dev`（等价于 `vp dev` / `npx vp dev`）
- 统一格式化、Lint 与类型检查（Oxfmt + Oxlint + type-check）：
  - `npm run check`（等价于 `vp check` / `npx vp check`）
- 单独运行 Lint / 格式化：
  - `npm run lint`（`vp lint`）
  - `npm run fmt`（`vp fmt`）
- 生产构建（先执行 `tsc -b`，再执行 `vp build` 输出至 `dist/`）：
  - `npm run build`
- 运行前端单元测试（Vitest / `vp test`）：
  - `npx vp test --run`

### Tauri 桌面端

- 启动 Tauri 桌面端开发模式（自动触发 `beforeDevCommand: "npm run dev"` 并连接 `http://localhost:1420`）：
  - `npm run tauri dev` 或 `npx vp run tauri dev`（若已安装全局 `vp`：`vp run tauri dev`）
- 构建 Tauri 桌面端发布包（自动触发 `beforeBuildCommand: "npm run build"` 并打包 `../dist`）：
  - `npm run tauri build` 或 `npx vp run tauri build`

## Agent 协作规范

1. **先读权威文档再动手**：开始功能开发前，先核对 `docs/architecture.md` 与 `docs/mvp-plan.md` 中的设计约束、协议字段和里程碑边界。
2. **遵循 Vite+ 统一配置**：前端构建、格式化（`fmt`）、检查（`lint`）与测试配置集中维护在 `vite.config.ts` 中（已对 `src-tauri/**`、`crates/**`、`target/**` 配置忽略规则），避免散落额外 ESLint/Prettier 配置文件。
3. **保持改动最小且可验证**：每次改动聚焦当前任务；改动后运行 `cargo check --workspace`、`cargo test --workspace`、`npm run check`、`npx vp test --run` 与 `npm run build` 验证。
