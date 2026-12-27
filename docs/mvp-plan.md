# Zenvio (静使) — v0.1 MVP 实施计划

> **关联文档**：架构与协议细节以 [docs/architecture.md](./architecture.md) 为准。  
> **实施原则**：Local-First 优先、审批门禁内置而非事后补丁、每个里程碑均有明确的可验证出口标准。

---

## 里程碑总览

| 里程碑 | 主题                                                          | 状态       | 核心产出                                                                                                                   |
| ------ | ------------------------------------------------------------- | ---------- | -------------------------------------------------------------------------------------------------------------------------- |
| **M0** | 工程初始化与架构定稿                                          | **已完成** | Tauri v2 + Vite+ (`vp`) + React 19 + TS 脚手架、`agent.md`、架构与 MVP 文档                                                |
| **M1** | Cargo Workspace + SQLite 本地存储 + 三栏 UI 骨架              | **已完成** | 单仓 Cargo Workspace、`zenvio-protocol`、`zenvio-server` 骨架、SQLite 迁移与仓储层、Tailwind CSS v4 + shadcn/ui 三栏工作台 |
| **M2** | 个人 Agent 对话闭环 + LLM Provider + OS Keyring               | **已完成** | `LlmProvider`（OpenAI-compatible / Anthropic SSE 流式）、OS Keyring `SecretStore`、个人静使流式对话与模型设置弹窗          |
| **M3** | 轻量中继同步服务 + WebSocket/REST 同步 + 联系人与群组         | **已完成** | `zenvio-server`（SQLite + Token 鉴权 + WS 扇出 + REST）、桌面端 `SyncEngine` + Outbox 重放、新建单聊/群聊与同步设置 UI     |
| **M4** | 多 Agent 协同 + 审批门禁/规则委托 + MCP 工具接入 + 端到端验证 | **已完成** | Approval Gate + 委托规则引擎、双向同步审批卡片与执行结果、MCP（stdio / HTTP）桥接、A2A 本地协同与 E2E 验收                 |

---

## 详细里程碑拆解

### M0：工程初始化与设计定稿（已完成）

- **已完成内容**：
  - 使用 Vite+ (`vp`) + React 19 + TypeScript 初始化前端工程（`src/`、`vite.config.ts`、`package.json`）。
  - 初始化 Tauri v2 桌面端后端（`src-tauri/`，`productName: Zenvio`，`identifier: com.staronearth.zenvio`，与 Vite+ `1420` 端口联调）。
  - 完成架构设计文档（`docs/architecture.md`）、MVP 实施计划（`docs/mvp-plan.md`）并更新 `agent.md`。
- **已通过验证**：
  - `npm run check`（`vp check`）通过
  - `npm run build`（`tsc -b && vp build`）通过
  - `cd src-tauri && cargo check` 通过（`rustc 1.101.0`）

---

### M1：Cargo Workspace + SQLite 本地存储 + 三栏 UI 骨架（已完成）

- **目标**：建立单仓多 crate 结构、本地优先数据层与“静”风格三栏桌面工作台骨架，打通 Tauri IPC。
- **核心范围**：
  1. 在仓库根目录创建 Cargo Workspace `Cargo.toml`，纳入 `src-tauri`、`crates/zenvio-protocol`（及 `crates/zenvio-server` 初始骨架）。
  2. 在 `crates/zenvio-protocol` 中定义基础领域与协议类型：`Principal`（Human / Personal Agent）、`Conversation`、`Message`、`ApprovalRequest`、`DelegationRule`、`SyncEvent`、`A2aTask`。
  3. 在 `src-tauri/` 接入 SQLite（WAL 模式 + 嵌入式 Schema 迁移），实现 `principals`、`conversations`、`conversation_members`、`messages`、`outbox`、`sync_cursors`、`approval_requests`、`delegation_rules`、`agent_configs`、`mcp_servers` 的基础 CRUD 仓储层。
  4. 前端接入 **Tailwind CSS v4** 与 **shadcn/ui**，搭建三栏工作台壳（左栏导航/会话/目录、中栏消息流与输入框、右栏静使上下文/待审批/工具面板），并通过 Tauri IPC 从本地 SQLite 加载与创建本地会话。
- **关键文件 / Crate**：
  - `Cargo.toml`（Workspace root）
  - `crates/zenvio-protocol/src/*`
  - `crates/zenvio-server/src/*`（WebSocket / REST 同步骨架）
  - `src-tauri/src/db/mod.rs`、`src-tauri/src/commands.rs`
  - `src/components/workbench/*`、`src/components/ui/*`、`src/lib/{protocol.ts,tauri.ts}`
- **出口标准与验证命令**：
  - `cargo check --workspace` 与 `cargo test --workspace` 通过（覆盖 SQLite 迁移与 CRUD 单元测试）。
  - `npm run check` 与 `npm run build` 通过。
  - 本地启动 `npm run tauri dev` 可展示三栏工作台，刷新/重启后本地会话数据持久化不丢失。

---

### M2：个人 Agent 对话闭环 + LLM Provider + OS Keyring（已完成）

- **目标**：让每位用户在本地即可与自己的个人 Agent（静使）完成流式对话，并安全管理模型 API 密钥。
- **核心范围**：
  1. 接入 OS Keyring（`keyring` crate），封装 `SecretStore`（存取/删除 API Key 与 Token）；保证 `agent_configs` 表中只存 `api_key_ref`，绝不落盘明文密钥。
  2. 实现 `LlmProvider` trait 及两个 v0.1 Provider：
     - **OpenAI-compatible Provider**（支持自定义 `base_url`、模型名与流式输出）
     - **Anthropic Direct Provider**（原生 Messages API 流式输出）
  3. 实现内置 Personal Agent 对话循环（上下文窗口组装、流式 token 通过 Tauri Event 推送至前端、支持中断生成、持久化回复消息）。
  4. 前端完成「我的静使」置顶对话流、Markdown 渲染、流式打字展示与模型设置弹窗（Provider 选择、API Key 写入 Keyring、连通性测试）。
- **关键文件 / Crate**：
  - `src-tauri/src/secrets/mod.rs`
  - `src-tauri/src/agent/runtime.rs`、`src-tauri/src/agent/providers/{mod.rs,openai.rs,anthropic.rs}`
  - `src/components/workbench/{CenterStream.tsx,ModelSettingsDialog.tsx,RightPanel.tsx}`、`src/lib/{protocol.ts,tauri.ts,workbench.test.ts}`
- **出口标准与验证命令**：
  - `cargo test --workspace`（含 Provider 请求构造/SSE 解析与 mock 流式响应测试、Keyring 抽象单元测试）通过。
  - `npm run check`、`npx vp test --run`、`npm run build` 通过。
  - 配置任一有效 API Key 后，与「我的静使」完成多轮流式对话，重启应用后历史完整保留且 SQLite 与日志中无明文 API Key。

---

### M3：轻量中继同步服务 + WebSocket/REST 同步 + 联系人与群组（已完成）

- **目标**：实现多用户、多设备之间的实时通信与离线可靠同步，跑通联系人与群组协作。
- **核心范围**：
  1. 实现 `crates/zenvio-server`（Rust 轻量异步服务）：
     - 轻量账号 / Workspace Token 鉴权（HTTPS/WSS TLS 部署兼容）。
     - 联系人目录、双实体查询、私聊与群组创建/成员管理 REST API。
     - WebSocket 网关：实时消息路由、按 `(sender_principal_id, client_msg_id)` 幂等去重、分配全局单调递增 `server_seq` 并返回 `message.ack`。
     - REST 增量同步端点 `GET /api/v1/sync?after_seq=<seq>`。
  2. 桌面端实现同步引擎与本地 Outbox Worker：
     - 断网/离线发送先写入 `messages` + `outbox`，重连后自动先执行 REST 增量追赶再重放未确认的 `outbox` 条目。
     - 前端展示联系人/Agent 目录、创建私聊与群组、展示消息发送状态与连接同步状态。
- **关键文件 / Crate**：
  - `crates/zenvio-server/src/{main.rs,lib.rs,store.rs}`
  - `crates/zenvio-protocol/src/{sync.rs,workbench.rs}`
  - `src-tauri/src/sync/mod.rs`、`src-tauri/src/db/mod.rs`、`src-tauri/src/commands.rs`
  - `src/components/workbench/{NewConversationDialog.tsx,ModelSettingsDialog.tsx,LeftSidebar.tsx,CenterStream.tsx}`
- **出口标准与验证命令**：
  - `cargo test --workspace`（覆盖幂等去重、单调 `seq` 增量拉取、断线重连 Outbox 重放集成测试）通过。
  - `npm run check`、`npx vp test --run`、`npm run build` 通过。
  - 启动本地 `zenvio-server` 与两个客户端账号，验证私聊/群聊实时收发、离线发消息后重连自动送达且不重复。

---

### M4：多 Agent 协同 + 审批门禁/规则委托 + MCP 工具接入 + 端到端验证（已完成）

- **目标**：交付 Zenvio 差异化核心能力——可控的多 Agent 协同、内嵌与右栏联动的结构化审批体验、MCP 工具扩展，完成 v0.1 端到端验收。
- **核心范围**：
  1. **Approval Gate 与委托规则引擎**：
     - 拦截所有外发消息、敏感 MCP 工具调用及 A2A 委派请求，按 `delegation_rules` 执行自动放行/拒绝或生成 `pending` 审批。
     - 支持四种交互动作：`Approve`、`Edit-and-send`、`Reject`、`Approve + Remember this rule`。
     - 提供委托规则管理界面（查看命中次数、启停、删除）。
  2. **双向同步审批卡片 UI**：
     - 中栏消息流内嵌渲染结构化待审批卡片（目标对象、草稿内容或工具参数、Agent 理由与操作按钮）。
     - 右栏「待审批」面板实时聚合所有待决审批，任一端操作后双端即时同步。
  3. **MCP 工具集成（stdio / HTTP）**：
     - 实现 MCP 客户端管理器，支持添加/启停 stdio 与 HTTP MCP Server、发现工具列表、将工具暴露给个人 Agent 并在调用前经过 Approval Gate。
     - 右栏「工具」标签展示已连接 MCP Server 及健康状态。
  4. **A2A 抽象与本地/工作区内多 Agent 协同**：
     - 基于 `zenvio-protocol` 的 A2A 任务抽象，实现“主人委托静使 -> 静使起草/协同同事或其静使 -> 经过审批门禁确认发送 -> 汇总结果回传主人”的完整闭环。
- **关键文件 / Crate**：
  - `src-tauri/src/approval/mod.rs`、`src-tauri/src/db/mod.rs`
  - `src-tauri/src/mcp/mod.rs`
  - `src-tauri/src/agent/a2a.rs`
  - `src/components/workbench/{ApprovalCard.tsx,RightPanel.tsx,CenterStream.tsx,ModelSettingsDialog.tsx}`
- **v0.1 MVP 验收结论**：M0–M4 全部里程碑均已交付并通过零警告全量自动化验证（Rust 工作区 24/24 测试 + 前端 Vitest 9/9 测试 + `vp check` + `vp build`），覆盖双实体模型、Local-First SQLite + Outbox、WS/REST 增量同步、OS Keyring 密钥隔离、OpenAI/Anthropic 流式对话、Approval Gate 规则放权/撤销、MCP stdio/HTTP 与本地 A2A 协同闭环。
- **出口标准与验证命令**：
  - `cargo test --workspace`（含审批状态机、规则匹配优先级、MCP 工具调用拦截与 A2A 任务流转测试）通过。
  - `npm run check`、`npx vp test --run`、`npm run build` 通过。
  - `npm run tauri build`（或本机目标打包验证）成功。
  - 端到端走查完整核心闭环：
    1. 个人 Agent 正常对话与摘要；
    2. Agent 提议发送外发消息或调用 MCP 工具 -> 触发中栏 + 右栏审批卡片；
    3. 验证「批准」「编辑后发送」「拒绝」与「记住此类规则」二次自动放行；
    4. 验证群组/跨人多 Agent 协同消息通过 `zenvio-server` 正确同步。

---

## v0.1 非目标与 Phase 2 Backlog

以下能力明确推迟至 **Phase 2**，v0.1 阶段仅保留协议与架构扩展点，不做过度实现：

1. **企业级身份认证（OIDC / SSO）**：对接企业 IdP（Okta、Entra ID、飞书/企微 SSO）与组织架构同步。
2. **端到端加密（E2EE）**：会话级加密、设备密钥协商、密钥备份与恢复机制。
3. **远端 A2A 联邦与跨组织协同**：基于远端 A2A Agent Card 自动发现、跨域信任链、跨企业 Agent 委派与计费/限流。
4. **移动端与多端体验**：iOS / Android 客户端及移动端推送通知。
5. **高级企业治理**：DLP 内容审计、细粒度组织级策略下发、全量审计日志导出与 MCP 工具容器化沙箱。
