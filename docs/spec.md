# Zenvio（静使）产品规格说明书 v2.0

> **让每个员工拥有自己的个人 Agent，终结嘈杂的人际群聊与内部邮件，只把真正需要人类判断的事项送进决策收件箱。**

---

## 1. Problem（问题定义）

企业内部沟通长期受困于**高噪音、低信噪比、强打断**的人际 IM 群聊与冗长内部邮件：

1. **大量低价值同步消耗注意力**：约日程、问进度、查数据等事务性沟通频繁打断深度工作。
2. **上下文碎片化**：同一事项分散在多个私聊、群聊与邮件往返中，结论与待办难以沉淀。
3. **组织边界与数据安全失控**：传统群聊与非结构化转发难以对敏感信息实施细粒度授权与可追溯审计。

---

## 2. Decision（核心产品决策）

**Zenvio（静使）** 是 AI 原生企业个人 Agent 通信与协作平台，核心范式如下：

1. **A2A Agent Envelope 取代聊天冒泡与长邮件**：
   - 通信基本单元不再是自由文本消息，而是强类型的结构化 **Agent Envelope（意图信封）**，包含目标（`goal`）、上下文摘要（`context_summary`）、截止时间（`deadline`）、期望动作（`expected_action`）、权限级别（`permission_level`）与结构化载荷（`payload`）。
2. **个人 Agent 代理 + 决策收件箱（Decision Inbox / Needs You）**：
   - 发送方只需将目标交给自己的个人 Agent；
   - 接收方的个人 Agent 依据三层权限策略，优先基于**内置日程**与**受权知识库**自动响应（**零人类打断**）；
   - 当涉及人类拍板、冲突协调、敏感信息共享或知识库缺失时，自动生成简洁的 **Decision Card（决策卡片）** 推送至接收方的 **Decision Inbox**；
   - 人类可在协作事项（**Matter**）中随时留下简短的 **Inline Note（行内补充说明）**，兼顾人机无缝协作。
3. **三层权限隔离与全链路审计**：
   - 严格区分 **Org（组织级）/ Department（部门级）/ Employee（员工个人与敏感级）** 三层访问边界；
   - 区分 `AutoReply`（受权自动回复）与 `NeedsHumanConfirmation`（需人类审批确认）策略；
   - 所有 A2A 协商、自动回复、审批决策与数据披露均写入不可篡改的 **Audit Log（审计日志）**。
4. **私有化/混合部署与统一模型网关**：
   - 支持私有化独立部署与客户端本地直连双模式；
   - 统一 OpenAI-compatible Model Gateway 抽象，内置 **零 API Key 的确定性本地推理回退器**，保障开箱即用与离线可测性。

---

## 3. Scope（MVP 范围）

### 3.1 两大端到端 MVP 核心场景

| 场景 | 触发方式 | A2A 自动化流程 | 升级至人类决策条件 | 最终沉淀 |
| :--- | :--- | :--- | :--- | :--- |
| **场景 1：会议与日程协调**<br>*(Meeting & Schedule Coordination)* | 员工向个人 Agent 下达会议目标、参与人与时长 | 跨同事个人 Agent 检查内置日历可用槽位，执行 A2A 时间槽协商，自动锁定公共空闲时段 | 存在时间冲突、跨部门高优先级占用、或参与人策略要求人工确认会议邀请 | 自动写入各方日程、归档 Matter 状态、生成会议纪要/行动项跟进 |
| **场景 2：跨部门查数与进度同步**<br>*(Cross-Department Data & Status Inquiry)* | 员工向个人 Agent 发起跨部门数据或进度问询 | 向目标同事的个人 Agent 投递 A2A 问询信封，优先检索其受权知识库（Public/Department）并自动汇总回复 | 知识库条目缺失，或命中 `Sensitive` / `Personal` 敏感条目，触发目标同事的 Decision Card | 审批通过后脱敏/原文披露并自动聚合全部答复，记录跟进状态与审计日志 |

### 3.2 MVP 交付边界（In-Scope vs Out-of-Scope）

- **In-Scope**：
  - 强类型 A2A 协议与 Matter 状态机（`zenvio-protocol`）
  - 多租户组织/部门/员工/个人 Agent 目录、三层权限隔离、内置日历、受权知识库、A2A 协商引擎、行内人工备注、审计日志与统一模型网关（`zenvio-core`）
  - 可私有化部署的 Rust HTTP/JSON 服务端与嵌入式持久化（`zenvio-server`）
  - 跨端 Tauri v2 应用（桌面优先、兼容移动端响应式布局，支持单机多员工视角切换体验完整 A2A 流程）（`apps/zenvio-app`）
- **Out-of-Scope（后续版本）**：
  - 外部企业微信/钉钉/Exchange/Google Calendar 双向实时同步适配器
  - 端到端加密跨组织联邦路由与 SSO/LDAP 生产认证集成
  - iOS / Android 应用商店打包签名与推送通道集成

---

## 4. Architecture Stack（技术架构栈）

| 层级 | 技术选型 | 设计考量 |
| :--- | :--- | :--- |
| **客户端框架** | **Tauri v2**（Rust Runtime + 响应式 Web UI） | 一套 Rust 核心同时覆盖桌面端（Windows / macOS / Linux）与移动端（iOS / Android `mobile_entry_point`），体积轻量、原生安全 |
| **核心语言与后端** | **Rust**（Cargo Workspace：`zenvio-protocol` / `zenvio-core` / `zenvio-server`） | 强类型协议状态机、内存安全、低资源占用、单二进制私有化交付 |
| **服务端框架与存储** | **Axum 0.8 + Tokio + 嵌入式持久化** | 轻量高性能异步 HTTP API，原子文件快照 + 审计日志持久层，零外部数据库依赖即可启动 |
| **模型网关** | **OpenAI-Compatible Gateway Trait** | 默认零 Key 确定性本地引擎，支持通过环境变量无缝切换至私有化 vLLM / Ollama / OpenAI 兼容端点 |
| **安全与合规** | **三层作用域隔离 + 全量 AuditEvent** | Org / Department / Employee 边界强制校验，每次 A2A 交互与决策审批可完整回溯 |
