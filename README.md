# Zenvio（静使）

**AI 原生企业个人 Agent 通信与协作平台**  
*AI-native enterprise personal Agent communication & collaboration platform — built with Rust + Tauri v2.*

Zenvio（静使）用结构化的 **A2A Agent Envelope（意图信封）**、**个人 Agent 代理协商** 与 **决策收件箱（Decision Inbox / Needs You）** 取代嘈杂的人际群聊和冗长的内部邮件。事务性同步由员工各自的个人 Agent 在授权边界内静默完成，只有需要人类判断、审批或敏感数据披露的事项才会进入决策收件箱。

---

## 核心特性（MVP）

- **A2A 协议与状态机 (`zenvio-protocol`)**：强类型 `Envelope`、`IntentKind`、`PermissionLevel`、`Matter`、`MatterStatus`、`DecisionCard`、`AuthorizationPolicy`、`AuditEvent` 及严格状态迁移校验。
- **场景 1 · 会议与日程协调**：跨员工内置日历空闲时段检索、A2A 时间槽协商、策略命中时自动转入决策收件箱确认、确认后自动预订日程并沉淀跟进项。
- **场景 2 · 跨部门查数与进度同步**：向多位跨部门同事的个人 Agent 并行发起问询；受权知识库内信息零打断自动回复，敏感或缺失信息自动升级为决策卡片，审批后自动聚合汇总。
- **三层权限隔离与全链路审计**：Org / Department / Employee 隔离边界，区分 `AutoReply` 与 `NeedsHumanConfirmation`，所有协商、自动答复、审批与行内说明均记录审计事件。
- **统一模型网关（开箱即用）**：支持 OpenAI-compatible HTTP 模型接口（通过环境变量配置），并内置**零 API Key 确定性本地引擎**，无需联网或密钥即可完整运行演示与测试。
- **单机多视角体验**：预置模拟企业（产品、研发、运营、财务多位员工、日程与分层知识库），可在 Tauri v2 客户端或 Web 界面中一键切换员工视角，完整体验 A2A 静默协商与决策审批。

---

## 仓库架构

```text
zenvio/
├── Cargo.toml                      # Rust Workspace 根配置
├── docs/
│   └── spec.md                     # Zenvio（静使）产品规格说明书 v2.0
├── crates/
│   ├── zenvio-protocol/            # A2A 协议模型、策略与 Matter 状态机
│   ├── zenvio-core/                # 核心协作引擎、权限隔离、日历、受权知识库、模型网关与预置数据
│   └── zenvio-server/              # Axum 私有化部署服务端 + 嵌入式持久化 + REST API
└── apps/
    └── zenvio-app/                 # Tauri v2 跨端客户端（桌面优先、兼容移动端布局）
        ├── ui/                     # 响应式前端界面（支持 Tauri IPC 与 HTTP 双模式）
        └── src-tauri/              # Tauri v2 Rust 宿主（直连 zenvio-core，支持切换远程 server）
```

---

## 快速开始

### 环境要求

- **Rust**（稳定版 `rustc` / `cargo`，Windows 推荐使用 MSVC Build Tools 或 `stable-x86_64-pc-windows-gnu` 工具链）
- **Tauri v2 桌面运行前置依赖**：Windows 需 WebView2 Runtime（Win10/11 通常已内置）
- **Node.js**（可选，用于前端静态检查或本地静态开发服务）

### 1. 运行完整单元测试与集成测试

```bash
cargo test --workspace
```

> 若 Windows 未安装 Visual Studio C++ Build Tools，可使用 `stable-x86_64-pc-windows-gnullvm` 工具链（配合 `LLVM-MinGW` 便携包）：
> ```bash
> cargo +stable-x86_64-pc-windows-gnullvm test --workspace
> ```

### 2. 编译检查整个 Workspace（含 Tauri v2 客户端）

```bash
cargo check --workspace
```

### 3. 启动私有化服务端 (`zenvio-server`)

```bash
cargo run -p zenvio-server
```

默认监听 `http://127.0.0.1:3721`，可通过环境变量自定义：

- `ZENVIO_BIND`：监听地址（默认 `127.0.0.1:3721`）
- `ZENVIO_DATA_DIR`：嵌入式持久化目录（默认 `./data`）
- `ZENVIO_LLM_BASE_URL` / `ZENVIO_LLM_API_KEY` / `ZENVIO_LLM_MODEL`：可选，接入 OpenAI-compatible 私有/云端模型；未配置时自动使用内置确定性本地推理引擎。

启动后：
- REST API 位于 `http://127.0.0.1:3721/api/...`（健康检查 `GET /api/health`）
- 也可直接访问 `http://127.0.0.1:3721/` 在浏览器中体验完整界面。

### 4. 运行 Tauri v2 桌面客户端 (`apps/zenvio-app`)

```bash
cargo run --manifest-path apps/zenvio-app/src-tauri/Cargo.toml
```

或配合 Tauri CLI：

```bash
cd apps/zenvio-app
cargo tauri dev
```

客户端默认以 **本地嵌入式模式** 直接调用 Rust `zenvio-core`，也可在顶部设置栏切换连接至远程 `zenvio-server` 地址。

---

## 相关文档

- 产品规格说明书 v2.0：[docs/spec.md](docs/spec.md)
