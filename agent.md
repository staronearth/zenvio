# Zenvio (静使) — Agent 开发指南

## 项目概述

- **项目名称**：Zenvio（静使）
- **项目定位**：AI-native enterprise personal Agent communication and collaboration platform（AI 原生企业级个人 Agent 通信与协作平台）。
- **设计权威文档（Source of Truth）**：
  - 系统架构与领域模型：[docs/architecture.md](./docs/architecture.md)
  - v0.1 MVP 里程碑与非目标：[docs/mvp-plan.md](./docs/mvp-plan.md)
- **当前阶段**：已完成 **M0（工程初始化与架构定稿）**，基础前后端工程已联通并验证通过；后续功能按 `docs/mvp-plan.md` 中的 M1–M4 逐步落地。

## 技术栈（已定稿）

- **桌面端与后端**：**Rust + Tauri v2**（`src-tauri/`），采用 **Local-First（SQLite 本地优先 + 离线 Outbox）** 搭配轻量 Rust 中继同步服务（WebSocket 实时收发 + REST 单调 `seq` 增量同步）。
  - _规划中的 Cargo Workspace（M1 引入）_：根 `Cargo.toml` 统一管理 `src-tauri/`、`crates/zenvio-protocol`（共享协议/A2A/审批类型）与 `crates/zenvio-server`（轻量中继同步后端）。
- **前端工具链与框架**：**Vite+ (`vp`)**（VoidZero 统一前端工具链，覆盖 Vite/Rolldown、Vitest、Oxlint、Oxfmt 与 Vite Task）+ **React 19 + TypeScript**。
  - _规划中的 UI 层（M1 引入）_：**Tailwind CSS v4 + shadcn/ui**，构建三栏极简（“静”）企业 IM 工作台（左栏导航/会话/目录、中栏消息流与内嵌审批卡片、右栏静使上下文/待审批/MCP 工具状态）。
- **Agent 运行时与扩展（M2/M4 引入）**：Rust 原生对话循环 + `LlmProvider`（OpenAI-compatible 与直连 Anthropic）+ MCP 客户端（stdio / HTTP）+ A2A 协议抽象（v0.1 聚焦本地/工作区内多 Agent 协同，远端联邦延后至 Phase 2）。
- **安全与密钥（v0.1）**：轻量账号 / Workspace Token + TLS；API Keys 与敏感凭据统一存储在操作系统钥匙串（OS `keyring`）。

## 仓库目录结构

> 注意区分 **当前已存在（M0）** 与 **规划中（M1+）** 的路径，严禁假设规划中的目录或 crate 已经存在。

### 当前已初始化（M0）

```text
.
├── agent.md                 # AI Agent 开发与协作指南
├── README.md                # 项目简介
├── docs/
│   ├── architecture.md      # 系统架构、数据模型、同步与审批门禁设计
│   └── mvp-plan.md          # v0.1 MVP 里程碑计划与 Phase 2 Backlog
├── index.html               # 前端入口 HTML
├── package.json             # 前端依赖与脚本（npm + vite-plus + Tauri CLI）
├── package-lock.json        # npm 锁文件
├── tsconfig.json            # TypeScript 根配置
├── tsconfig.app.json        # 前端应用 TypeScript 配置（src/）
├── tsconfig.node.json       # Vite 配置 TypeScript 配置（vite.config.ts）
├── vite.config.ts           # Vite+ 统一配置（含 Tauri 1420 端口与 fmt/lint 规则）
├── public/                  # 静态资源（favicon.svg、icons.svg）
├── src/                     # React + TypeScript 前端源码
└── src-tauri/               # Rust + Tauri v2 桌面端后端（package: zenvio, lib: zenvio_lib）
    ├── Cargo.toml
    ├── Cargo.lock
    ├── build.rs
    ├── tauri.conf.json      # productName: Zenvio, identifier: com.staronearth.zenvio
    ├── capabilities/
    ├── icons/
    └── src/
        ├── main.rs
        └── lib.rs
```

### 规划新增（M1 起）

- 根目录 `Cargo.toml`（Cargo Workspace）
- `crates/zenvio-protocol/`（共享消息、双实体、审批、A2A 与同步协议）
- `crates/zenvio-server/`（轻量 Rust WebSocket + REST 中继同步服务）
- 前端 Tailwind CSS v4 与 shadcn/ui 配置及三栏工作台组件目录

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
- 运行测试（Vitest / `vp test`）：
  - `npx vp test --run --passWithNoTests`（已有测试文件后可直接运行 `npm run test` / `vp test`）

### Tauri 桌面端与 Rust 后端

- 检查 Rust 后端编译：
  - `cd src-tauri && cargo check`
- 启动 Tauri 桌面端开发模式（自动触发 `beforeDevCommand: "npm run dev"` 并连接 `http://localhost:1420`）：
  - `npm run tauri dev` 或 `npx vp run tauri dev`（若已安装全局 `vp`：`vp run tauri dev`）
- 构建 Tauri 桌面端发布包（自动触发 `beforeBuildCommand: "npm run build"` 并打包 `../dist`）：
  - `npm run tauri build` 或 `npx vp run tauri build`

## Agent 协作规范

1. **先读权威文档再动手**：开始功能开发前，先核对 `docs/architecture.md` 与 `docs/mvp-plan.md` 中的设计约束、协议字段和里程碑边界。
2. **遵循 Vite+ 统一配置**：前端构建、格式化（`fmt`）、检查（`lint`）与测试配置集中维护在 `vite.config.ts` 中（已对 `src-tauri/**` 配置忽略规则），避免散落额外 ESLint/Prettier 配置文件。
3. **保持改动最小且可验证**：每次改动聚焦当前任务；前端或文档改动后运行 `npm run check`（代码改动补充 `npm run build`），Rust 后端改动后在 `src-tauri/` 运行 `cargo check`（后续 Workspace 建立后运行 `cargo check --workspace` / `cargo test --workspace`）。
