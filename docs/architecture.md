# Zenvio (静使) — 系统架构设计文档

> **文档状态**：v0.1 定稿（基于三轮设计评审确认）  
> **适用范围**：Zenvio v0.1 MVP 架构设计与 Phase 2 演进边界

---

## 1. 产品愿景与双实体领域模型

### 1.1 产品定位

**Zenvio（静使）** 是一个 **AI 原生企业级个人 Agent 通信与协作平台**（AI-native enterprise personal Agent communication and collaboration platform）。其核心体验强调“**静**”——安静、克制、可控：由每位员工专属的个人 Agent 在后台承担信息接收、摘要、草拟与跨人协调工作，只在需要决策或授权时以结构化卡片温和打断人类。

### 1.2 双实体模型（Human + Personal Agent）

Zenvio 采用 **人类（Human）+ 个人 Agent（静使）双实体身份与权限模型**：

- **Principal（主体）**：系统中的参与者分为两类一等公民——`human`（员工本人）与 `personal_agent`（归属某员工的专属静使），每个 `personal_agent` 强制绑定唯一 `owner_human_id`。
- **能力边界**：
  - **自主只读 / 内部整理（默认允许）**：接收并归类消息、生成会话摘要、检索上下文、起草回复、整理待办、向主人汇报协同草案。
  - **外发与敏感操作（默认需审批）**：代表主人向他人或群组发送消息、向外部 Agent 发起委派、调用具有副作用的 MCP 工具（写文件、发请求、改外部状态等），默认必须经过 **Approval Gate（审批门禁）**。
- **规则委托（Rule-Based Delegation）**：主人在审批时可勾选“记住此类规则”，将特定白名单条件（例如“仅向某人/某群发送日程确认类消息”或“自动允许调用只读类 MCP 工具”）持久化为 `delegation_rules`，实现渐进式授权与随时撤销。

```mermaid
flowchart LR
    H["Human (员工主人)"] <-->|对话 / 审批 / 规则配置| A["Personal Agent (静使)"]
    A -->|只读整理 / 摘要 / 草拟| Local["本地上下文 & SQLite"]
    A -->|外发消息 / 敏感 MCP 工具| Gate{"Approval Gate 审批门禁"}
    Gate -->|命中白名单规则| Auto["自动执行并记录审计"]
    Gate -->|默认拦截| Card["Pending Approval Card (会话流内嵌 + 右侧面板)"]
    Card -->|批准 / 编辑后发送| Exec["投递 Outbox 或执行工具"]
    Card -->|拒绝| Cancel["取消并反馈 Agent"]
    Card -->|批准 + 记住此类规则| Rule["写入 delegation_rules"]
```

---

## 2. 系统总体架构与仓库拓扑

### 2.1 总体架构：Local-First 桌面端 + 轻量中继同步服务

Zenvio 采用 **Local-First（本地优先）桌面客户端 + 轻量 Rust 中继同步后端** 架构：

- **桌面端（Tauri v2 + Rust + Vite+/React）**：
  - 所有消息历史、会话元数据、个人 Agent 配置、审批记录、委托规则与离线发件箱（`outbox`）均持久化在本地 **SQLite** 数据库中，离线可读、可起草、可排队发送。
  - Agent Runtime、LLM Provider 调用、MCP 客户端与审批门禁均运行在桌面端本地 Rust 进程内，确保密钥与本地上下文留在用户设备。
- **中继同步服务端（`zenvio-server`，轻量 Rust 服务）**：
  - 负责用户/工作区身份鉴权、WebSocket 实时事件转发、单调递增 `seq` 分配与 REST 增量拉取（catch-up sync）、在线状态与联系人/群组成员路由。

```mermaid
flowchart TB
    subgraph Desktop["桌面客户端 (Tauri v2)"]
        UI["Web 前端: Vite+ / React 19 / TS / Tailwind v4 / shadcn/ui"]
        IPC["Tauri IPC Commands & Events"]
        Core["Rust 本地核心"]
        DB[("SQLite (本地存储 + Outbox + Sync Cursors)")]
        Keyring["OS Keyring (API Keys / Session Token)"]
        Runtime["Personal Agent Runtime (LLM + MCP + A2A + Approval Gate)"]
        UI <--> IPC <--> Core
        Core <--> DB
        Core <--> Keyring
        Core <--> Runtime
    end

    subgraph Server["轻量中继同步服务 (crates/zenvio-server)"]
        WS["WebSocket Gateway (实时收发)"]
        REST["REST Sync & Directory API (增量拉取 / 认证 / 群组)"]
        SDB[("服务端消息与事件存储")]
        WS <--> SDB
        REST <--> SDB
    end

    subgraph External["外部模型与工具"]
        LLM["LLM Providers (OpenAI-compatible / Anthropic)"]
        MCP["MCP Servers (stdio / HTTP)"]
    end

    Core <-->|WSS 实时帧| WS
    Core <-->|HTTPS 增量同步| REST
    Runtime <-->|HTTPS| LLM
    Runtime <-->|stdio / HTTP| MCP
```

### 2.2 仓库结构：已实现的 Cargo Workspace（M0–M4）

| 路径 / 模块                                        | 当前状态            | 职责说明                                                                        |
| -------------------------------------------------- | ------------------- | ------------------------------------------------------------------------------- |
| `src/`、`public/`、`index.html`                    | **已实现（M0–M4）** | Vite+ (`vp`) + React 19 + TypeScript + Tailwind CSS v4 + shadcn/ui 三栏工作台   |
| `vite.config.ts`、`package.json`、`tsconfig*.json` | **已实现（M0–M4）** | Vite+ 统一构建/格式化/Lint/测试配置与 Tauri 1420 端口联调                       |
| 根目录 `Cargo.toml`（Cargo Workspace）             | **已实现（M1–M4）** | 统一管理 `src-tauri` 与 `crates/*` 的单仓多 crate 工作区                        |
| `crates/zenvio-protocol/`                          | **已实现（M1–M4）** | 共享协议 crate：消息信封、双实体类型、审批模型、A2A 抽象、同步游标              |
| `crates/zenvio-server/`                            | **已实现（M1–M4）** | 轻量 Rust 中继与增量同步后端服务（WebSocket + REST + 主体绑定鉴权）             |
| `src-tauri/`                                       | **已实现（M0–M4）** | Tauri v2 桌面端 Rust 核心（SQLite、OS Keyring、LLM 流式、SyncEngine、MCP、A2A） |
| `agent.md`、`README.md`、`docs/`                   | **已实现（M0–M4）** | Agent 协作规范、项目简介、架构与 MVP 计划文档                                   |

---

## 3. 核心数据模型与本地 SQLite Schema

客户端本地使用单一 SQLite 数据库（开启 WAL 模式、`PRAGMA busy_timeout = 5000`、`PRAGMA synchronous = NORMAL` 与外键约束，迁移在显式事务中执行），所有业务主键推荐使用有序 UUID（UUIDv7）。核心表设计如下：

### 3.1 实体与会话表

| 表名                   | 核心字段（概要）                                                                                                                                                                                                                                                                                                                                                    | 说明                                                                                                          |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| `principals`           | `id`, `kind` (`human` \| `personal_agent`), `owner_human_id`, `display_name`, `handle`, `avatar_url`, `workspace_id`, `status`, `created_at`, `updated_at`                                                                                                                                                                                                          | 双实体统一身份表；每个 `personal_agent` 通过 `owner_human_id` 关联主人                                        |
| `conversations`        | `id`, `kind` (`agent_dm` \| `human_dm` \| `group`), `title`, `created_by`, `last_message_id`, `last_activity_at`, `created_at`                                                                                                                                                                                                                                      | 支持与自己静使对话（`agent_dm`，仅本地不外发中继）、私聊（`human_dm`）与多主体群聊（`group`）                 |
| `conversation_members` | `conversation_id`, `principal_id`, `role` (`owner` \| `admin` \| `member` \| `agent`), `joined_at`, `muted`                                                                                                                                                                                                                                                         | 会话成员表，允许同一群组同时包含人类成员与其个人 Agent                                                        |
| `messages`             | `id`, `client_msg_id`, `conversation_id`, `sender_principal_id`, `on_behalf_of_human_id`, `reply_to_message_id`, `msg_type` (`text` \| `markdown` \| `approval_card` \| `a2a_task` \| `system`), `content_json`, `server_seq`, `delivery_state` (`local_pending` \| `sent` \| `delivered` \| `failed`), `created_at`, `UNIQUE (sender_principal_id, client_msg_id)` | 统一消息流；按 `(sender_principal_id, client_msg_id)` 保证跨发送者不冲突的幂等去重，`server_seq` 支撑增量同步 |

### 3.2 离线可靠投递、配置与增量同步表

| 表名            | 核心字段（概要）                                                                                                                                                                                       | 说明                                                                                               |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------- |
| `outbox`        | `id`, `client_msg_id` (UNIQUE), `conversation_id`, `payload_json`, `status` (`queued` \| `in_flight` \| `acked` \| `failed`), `retry_count`, `next_retry_at`, `last_error`, `created_at`, `updated_at` | 本地离线发件箱（仅针对 `human_dm`/`group`）；支持指数退避、重试上限死信隔离与启动 `in_flight` 恢复 |
| `sync_cursors`  | `scope` (PK, 如 `workspace:ws_zenvio`), `last_seq`, `updated_at`                                                                                                                                       | 记录客户端已连续确认消费的单调递增 `server_seq` 游标                                               |
| `relay_configs` | `id`, `server_url`, `token_ref`（仅存 OS Keyring 槽位名）, `auto_connect`, `updated_at`                                                                                                                | 中继服务地址与自动重连配置（Bearer Token 严格隔离在 OS Keyring）                                   |
| `app_settings`  | `key`, `value`, `updated_at`                                                                                                                                                                           | 本地桌面端配置项（如当前活跃本地身份 `active_human_id`）                                           |

### 3.3 审批门禁与规则委托表

| 表名                | 核心字段（概要）                                                                                                                                                                                                                                                                                                                                                                                      | 说明                                                                                                               |
| ------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| `approval_requests` | `id`, `conversation_id`, `message_id`, `agent_principal_id`, `action_type` (`send_message` \| `mcp_tool_call` \| `a2a_delegate`), `target_summary`, `payload_json`, `edited_payload_json`, `result_json`, `rationale`, `status` (`pending` \| `approved` \| `edited_approved` \| `rejected` \| `auto_approved` \| `expired` \| `executed` \| `failed`), `matched_rule_id`, `decided_at`, `created_at` | 结构化审批请求记录；更新使用 `WHERE id = ? AND status = 'pending'` 原子 CAS 防重放，`result_json` 记录脱敏执行结果 |
| `delegation_rules`  | `id`, `owner_human_id`, `name`, `action_type`, `scope_json`（按不可变 ID `targetConversationId` 或 `serverId`+`tool` 与严格 AND 语义匹配）, `decision` (`allow` \| `deny`), `enabled`, `hit_count`, `created_at`, `updated_at`                                                                                                                                                                        | 规则委托白名单/拒绝规则（Deny 优先）；支持随时启停与删除                                                           |

### 3.4 Agent 运行时、A2A 与外部工具表

| 表名            | 核心字段（概要）                                                                                                                                                                                                                      | 说明                                                                |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| `agent_configs` | `id`, `principal_id`, `provider_kind` (`openai_compatible` \| `anthropic`), `base_url`, `model_name`, `api_key_ref`（仅存 Keyring 槽位名，**绝不存明文密钥**）, `system_prompt`, `temperature`, `is_default`, `updated_at`            | 个人 Agent 模型与行为配置                                           |
| `mcp_servers`   | `id`, `name`, `transport` (`stdio` \| `http`), `command_or_url`, `args_json`, `env_key_refs_json`（敏感凭据仅存 Keyring 引用）, `default_tool_policy` (`require_approval` \| `read_only_auto`), `enabled`, `created_at`, `updated_at` | MCP 服务器连接配置与默认审批策略（stdio 禁用通用 Shell 且受限 env） |
| `a2a_tasks`     | `id`, `initiator_principal_id`, `target_agent_id`, `conversation_id`, `title`, `status`, `summary`, `approval_request_id`, `created_at`, `updated_at`                                                                                 | 工作区内本地 A2A 多 Agent 协同任务状态跟踪与审批联动                |

---

## 4. 实时通信与增量同步协议

所有协议类型统一定义在规划中的 `crates/zenvio-protocol` 中，客户端与 `crates/zenvio-server` 共享序列化结构（`serde` + JSON）。

### 4.1 协议分层

1. **WebSocket 持久连接（实时收发）**：
   - 客户端携带 workspace/account token 建立 WSS 连接后，通过心跳（`ping`/`pong`）维持活性。
   - **上行帧**：`message.send`（携带 `client_msg_id`）、`typing.update`、`ack.seq`。
   - **下行帧**：`message.ack`（返回服务端分配的 `server_seq` 与 `server_msg_id`）、`message.received`、`conversation.updated`、`presence.changed`。
2. **REST 增量追赶同步（Incremental Catch-Up）**：
   - 客户端冷启动、休眠唤醒或 WebSocket 断线重连后，首先调用 `GET /api/v1/sync?after_seq=<last_seq>&limit=200` 按单调递增 `seq` 拉取遗漏事件，直到 `has_more = false` 再切回/合并实时流。
   - 联系人、群组目录、成员变更同样通过 REST API（`/api/v1/contacts`、`/api/v1/conversations`）与增量事件协同更新。
3. **本地 Outbox 幂等重放**：
   - 用户发送消息或审批通过外发消息时，Rust 本地事务原子写入 `messages`（`local_pending`）与 `outbox`（`queued`）。
   - 网络可用时 Outbox Worker 按 FIFO + 指数退避发送携带 `client_msg_id` 的请求；服务端按 `(sender_principal_id, client_msg_id)` 做幂等去重，重复提交返回同一 `server_seq`，客户端收到 `message.ack` 后将 `outbox` 标记为 `acked` 并更新本地消息状态。

```mermaid
sequenceDiagram
    participant UI as 前端工作台
    participant Local as Rust Local Core + SQLite
    participant Server as zenvio-server (WS + REST)

    UI->>Local: send_message(conv_id, content)
    Local->>Local: 事务写入 messages(local_pending) + outbox(queued, client_msg_id)
    Local-->>UI: 乐观渲染本地消息
    alt WebSocket 在线
        Local->>Server: WS message.send(client_msg_id, payload)
        Server->>Server: 幂等校验并分配单调 server_seq
        Server-->>Local: WS message.ack(client_msg_id, server_seq)
        Local->>Local: 更新 outbox=acked, message=sent, sync_cursor
        Local-->>UI: 推送投递成功事件
    else 断线 / 重连恢复
        Local->>Server: GET /api/v1/sync?after_seq=last_seq
        Server-->>Local: 增量事件批次(含缺失消息与已确认回执)
        Local->>Local: 合并事件并重放未 ack 的 outbox 项
        Local-->>UI: 刷新会话与同步状态
    end
```

---

## 5. Personal Agent 运行时、扩展协议与审批门禁

### 5.1 混合运行时架构（Built-in Loop + External Extensibility）

个人 Agent 运行时运行在桌面端 Rust 侧，由四层组成：

1. **内置对话与编排循环（Built-in Conversation Loop）**：
   - 管理上下文组装（近期会话消息、群成员双实体信息、可用工具清单）、流式输出（通过 Tauri Event 推送增量 token）、工具调用循环与错误恢复。
2. **LLM Provider Trait 抽象（v0.1 内置两类 Provider）**：
   - 定义统一 `LlmProvider` async trait（支持 `chat_stream`、tool calling、usage 统计与取消令牌）。
   - **OpenAI-compatible Provider**：支持 OpenAI 及任意兼容 `/v1/chat/completions` 的企业私有/云端模型端点（自定义 `base_url` + `model`）。
   - **Anthropic Direct Provider**：原生支持 Anthropic Messages API（含 system prompt、流式 SSE 与 tool use）。
3. **MCP 工具桥接（v0.1）**：
   - 支持 **stdio**（本地子进程）与 **HTTP**（Streamable HTTP / SSE）两种 MCP 传输。
   - 负责工具发现（`tools/list`）、Schema 映射、生命周期健康监控与超时控制；工具调用前统一进入审批门禁判定。
4. **A2A 协议抽象与多 Agent 协同**：
   - 在 `zenvio-protocol` 中定义 **A2A（Agent-to-Agent）任务与消息抽象**（`A2aTask`、`A2aMessage`、`AgentCapabilityCard`）。
   - **v0.1 范围**：支持同一工作区内/本地多 Agent 协同（例如主人 A 的静使向同事 B 的静使发起日程协调或资料确认请求，经各自审批策略流转）。
   - **Phase 2 范围**：远端 A2A Agent Card 自动发现、跨企业/跨组织联邦委派与签名验证。

### 5.2 Approval Gate（审批门禁）与规则委托状态机

凡属外发消息（`send_message`）、敏感 MCP 工具调用（`mcp_tool_call`）或跨 Agent 委派（`a2a_delegate`），Agent Runtime 均生成 `ActionProposal` 交由 **Approval Gate** 处理：

1. **规则匹配**：查询 `delegation_rules`（按显式 `deny` 优先，再匹配启用中的 `allow` 规则）。
   - 命中 `allow` 规则：自动置为 `auto_approved` 并执行，同时在时间线留痕。
   - 命中 `deny` 规则：直接拒绝并将原因回传给 Agent。
2. **默认人工审批**：未命中规则时创建 `pending` 状态的 `approval_requests`，同时：
   - 在当前会话流中插入一条结构化 `approval_card` 消息；
   - 在右侧栏「待审批」面板同步高亮展示（含目标对象、草稿正文或工具调用参数、Agent 理由）。
3. **主人决策**：
   - **Approve（批准）**：执行原定动作；若同时勾选「记住此类规则」，生成并持久化对应 `delegation_rules`。
   - **Edit-and-send（编辑后发送）**：保存修改后的内容至 `edited_payload_json` 并执行修改后的动作。
   - **Reject（拒绝）**：终止动作并将拒绝反馈注入 Agent 上下文，由 Agent 调整方案。

```mermaid
stateDiagram-v2
    [*] --> Proposed: Agent 提出外发/工具动作
    Proposed --> AutoApproved: 命中 allow 委托规则
    Proposed --> Rejected: 命中 deny 规则
    Proposed --> Pending: 默认拦截并渲染审批卡片

    Pending --> Approved: 主人点击 Approve
    Pending --> EditedApproved: 主人点击 Edit-and-send
    Pending --> Rejected: 主人点击 Reject
    Pending --> Expired: 超时或会话取消

    AutoApproved --> Executed: 投递 Outbox / 执行 MCP
    Approved --> Executed: 投递 Outbox / 执行 MCP (可选写入委托规则)
    EditedApproved --> Executed: 使用编辑后载荷执行
    Executed --> [*]
    AutoApproved --> Failed: 执行失败
    Approved --> Failed: 执行失败
    EditedApproved --> Failed: 执行失败
    Failed --> [*]
    Rejected --> [*]
    Expired --> [*]
```

---

## 6. 安全、认证与密钥边界

| 维度               | v0.1（MVP）                                                                                                                                                                                         | Phase 2（企业增强）                                       |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------- |
| **用户认证**       | 轻量账号 / Workspace Token 鉴权                                                                                                                                                                     | 企业级 OIDC / SSO（Okta、Entra ID、飞书/企微 IdP 等）     |
| **传输安全**       | 全链路 HTTPS / WSS（TLS）                                                                                                                                                                           | TLS + 端到端加密（E2EE，密钥协商与设备验证）              |
| **密钥存储**       | LLM API Keys、Workspace Token、MCP 敏感凭据统一存储在操作系统钥匙串（Rust `keyring` crate：macOS Keychain / Windows Credential Manager / Linux Secret Service）；SQLite 仅存 `api_key_ref` 引用标识 | 延续 OS Keyring + 企业密钥轮换与硬件安全模块/设备绑定策略 |
| **防泄漏不变量**   | 严禁在 SQLite、日志文件、前端 `localStorage`、审批卡片或错误堆栈中落盘或回显明文密钥                                                                                                                | 增加审计导出脱敏与 DLP 策略检查                           |
| **工具与权限隔离** | 默认所有外发和写操作工具均需人工审批；MCP `stdio` 子进程显式配置与白名单可控                                                                                                                        | 沙箱化工具执行与细粒度企业 RBAC 策略下发                  |

---

## 7. 前端架构与三栏工作台设计

### 7.1 技术选型与分层

- **核心底座**：Vite+ (`vp`) + React 19 + TypeScript（M0 已初始化）。
- **样式与组件（M1 引入）**：**Tailwind CSS v4** + **shadcn/ui**，构建低噪、克制、高信息密度的“静”风格企业 IM 桌面界面。
- **状态与通信边界**：
  - 业务真相源（Source of Truth）位于 Rust 侧 SQLite；前端仅维护轻量视图状态、草稿与流式渲染缓冲。
  - **Tauri IPC 约定**：
    - `invoke("domain_action", payload)`：命令式请求（如 `conversation_list`、`message_send`、`approval_decide`、`agent_config_save`、`mcp_server_list`），统一返回强类型 DTO 与结构化错误码。
    - `listen("zenvio://domain/event", handler)`：服务端/本地核心向前端推送实时事件（如 `zenvio://message/received`、`zenvio://agent/token`、`zenvio://approval/updated`、`zenvio://sync/status`）。

### 7.2 三栏极简（“静”）企业 IM 工作台布局

```text
+--------------------+---------------------------------------+----------------------------+
| 左栏：导航与目录    | 中栏：对话与多 Agent 协同流            | 右栏：静使上下文与审批中心  |
+--------------------+---------------------------------------+----------------------------+
| • 我的静使 (置顶)   | [会话标题 / 成员双实体徽标 / 同步状态] | [Tab: 待审批 | 上下文 | 工具]|
| • 会话列表          |                                       |                            |
|   - 私聊 / 群聊     |  [消息流：人类消息 / 静使消息 / 摘要]  | • 待审批队列（同步中栏卡片）|
| • 联系人与 Agent    |  ┌─────────────────────────────────┐  |   - 目标 / 载荷 / 理由     |
|   目录              |  │ Pending Approval Card (内嵌)     │  |   - Approve / Edit / Reject|
| • 规则与设置入口    |  │ 目标: @张敏 / 群组                │  |   - [ ] 记住此类规则       |
|                    |  │ 内容/工具参数: ...                │  | • 进行中的 Agent 任务      |
|                    |  │ 理由: 整理会议结论后同步确认       │  | • 已连接 MCP 服务与状态    |
|                    |  │ [批准] [编辑后发送] [拒绝]         │  |                            |
|                    |  │ [ ] 记住此类规则                   │  |                            |
|                    |  └─────────────────────────────────┘  |                            |
|                    | [底部输入框：发消息 / @静使 / 快捷指令] |                            |
+--------------------+---------------------------------------+----------------------------+
```

- **双向同步审批体验**：同一条待审批动作同时呈现在中栏消息流（保留上下文语境）与右栏审批面板（方便跨会话集中处理），在任意一处完成批准、编辑后发送或拒绝，另一处立即通过 Tauri Event 同步状态更新。
