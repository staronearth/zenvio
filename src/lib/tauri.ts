import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
  A2aDelegateInput,
  A2aDelegateOutput,
  A2aTask,
  AgentChatInput,
  AgentChatStartOutput,
  AgentConfigSummary,
  AgentStreamEvent,
  ApprovalDecisionInput,
  ApprovalDecisionOutput,
  ApprovalRequest,
  Conversation,
  CreateConversationInput,
  DelegationRule,
  DeleteApiKeyInput,
  DeleteDelegationRuleInput,
  DeleteMcpServerInput,
  DeleteMcpTokenInput,
  McpServerSummary,
  McpToolCallInput,
  MessageEnvelope,
  OutboxItem,
  ProposalOutcome,
  RelayConfigSummary,
  SaveAgentConfigInput,
  SaveMcpServerInput,
  SaveRelayConfigInput,
  SendMessageInput,
  SendMessageOutput,
  SetApiKeyInput,
  SetMcpTokenInput,
  SetRelayTokenInput,
  SyncEvent,
  SyncStatusSnapshot,
  ToggleDelegationRuleInput,
  WorkbenchSnapshot,
} from "./protocol";

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" && ("__TAURI_INTERNALS__" in window || "__TAURI__" in window)
  );
}

const BLOCKED_STDIO_SHELLS = new Set([
  "sh",
  "bash",
  "zsh",
  "fish",
  "dash",
  "ash",
  "csh",
  "tcsh",
  "ksh",
  "cmd",
  "cmd.exe",
  "powershell",
  "powershell.exe",
  "pwsh",
  "pwsh.exe",
  "wsl",
  "wsl.exe",
]);

/** Shell-like quoted argument tokenizer supporting spaces inside single/double quotes. */
export function parseCommandArgs(raw: string): string[] {
  const args: string[] = [];
  let current = "";
  let inSingle = false;
  let inDouble = false;
  let escaped = false;
  let hasToken = false;

  for (const ch of raw) {
    if (escaped) {
      current += ch;
      escaped = false;
      hasToken = true;
      continue;
    }
    if (ch === "\\" && !inSingle) {
      escaped = true;
      hasToken = true;
      continue;
    }
    if (ch === "'" && !inDouble) {
      inSingle = !inSingle;
      hasToken = true;
      continue;
    }
    if (ch === '"' && !inSingle) {
      inDouble = !inDouble;
      hasToken = true;
      continue;
    }
    if (/\s/.test(ch) && !inSingle && !inDouble) {
      if (hasToken) {
        args.push(current);
        current = "";
        hasToken = false;
      }
      continue;
    }
    current += ch;
    hasToken = true;
  }

  if (hasToken) {
    args.push(current);
  }
  return args;
}

export function createFallbackWorkbenchSnapshot(): WorkbenchSnapshot {
  const t0 = "2026-12-27T09:00:00Z";
  const t1 = "2026-12-27T09:12:00Z";
  const t2 = "2026-12-27T09:18:00Z";
  const t3 = "2026-12-27T09:24:00Z";
  const t4 = "2026-12-27T09:29:00Z";

  const currentHuman = {
    id: "human_lin",
    kind: "human" as const,
    ownerHumanId: null,
    displayName: "林岚",
    handle: "@linlan",
    avatarUrl: null,
    workspaceId: "ws_zenvio",
    status: "online" as const,
    createdAt: t0,
    updatedAt: t0,
  };

  const personalAgent = {
    id: "agent_lin",
    kind: "personal_agent" as const,
    ownerHumanId: "human_lin",
    displayName: "静使 · 林岚",
    handle: "@agent.linlan",
    avatarUrl: null,
    workspaceId: "ws_zenvio",
    status: "online" as const,
    createdAt: t0,
    updatedAt: t0,
  };

  const principals = [
    currentHuman,
    personalAgent,
    {
      id: "human_chen",
      kind: "human" as const,
      ownerHumanId: null,
      displayName: "陈序",
      handle: "@chenxu",
      avatarUrl: null,
      workspaceId: "ws_zenvio",
      status: "online" as const,
      createdAt: t0,
      updatedAt: t0,
    },
    {
      id: "agent_chen",
      kind: "personal_agent" as const,
      ownerHumanId: "human_chen",
      displayName: "静使 · 陈序",
      handle: "@agent.chenxu",
      avatarUrl: null,
      workspaceId: "ws_zenvio",
      status: "online" as const,
      createdAt: t0,
      updatedAt: t0,
    },
    {
      id: "human_shen",
      kind: "human" as const,
      ownerHumanId: null,
      displayName: "沈微",
      handle: "@shenwei",
      avatarUrl: null,
      workspaceId: "ws_zenvio",
      status: "idle" as const,
      createdAt: t0,
      updatedAt: t0,
    },
    {
      id: "agent_shen",
      kind: "personal_agent" as const,
      ownerHumanId: "human_shen",
      displayName: "静使 · 沈微",
      handle: "@agent.shenwei",
      avatarUrl: null,
      workspaceId: "ws_zenvio",
      status: "online" as const,
      createdAt: t0,
      updatedAt: t0,
    },
  ];

  return {
    workspaceName: "Zenvio 静使",
    currentHuman,
    personalAgent,
    principals,
    conversations: [
      {
        id: "conv_agent_dm",
        kind: "agent_dm",
        title: "我的静使",
        createdBy: "human_lin",
        lastMessageId: "msg_seed_2",
        lastActivityAt: t3,
        createdAt: t0,
        memberIds: ["human_lin", "agent_lin"],
      },
      {
        id: "conv_group_rnd",
        kind: "group",
        title: "产品研发协同群",
        createdBy: "human_lin",
        lastMessageId: "msg_seed_5",
        lastActivityAt: t4,
        createdAt: t0,
        memberIds: [
          "human_lin",
          "agent_lin",
          "human_chen",
          "agent_chen",
          "human_shen",
          "agent_shen",
        ],
      },
      {
        id: "conv_dm_chen",
        kind: "human_dm",
        title: "陈序",
        createdBy: "human_lin",
        lastMessageId: "msg_seed_6",
        lastActivityAt: t2,
        createdAt: t0,
        memberIds: ["human_lin", "human_chen"],
      },
    ],
    messagesByConversation: {
      conv_agent_dm: [
        {
          id: "msg_seed_1",
          clientMsgId: "cmsg_seed_1",
          conversationId: "conv_agent_dm",
          senderPrincipalId: "agent_lin",
          onBehalfOfHumanId: "human_lin",
          replyToMessageId: null,
          msgType: "markdown",
          content: {
            text: "早上好，林岚。已为你静默整理今日 3 条跨群同步：\n1. 陈序确认 M1 协议层与 SQLite 迁移方案已定稿。\n2. 沈微建议将周三架构评审提前至 15:00。\n3. 我已起草一条群同步回复，等待你的审批确认。",
          },
          serverSeq: 1,
          deliveryState: "delivered",
          createdAt: t1,
        },
        {
          id: "msg_seed_2",
          clientMsgId: "cmsg_seed_2",
          conversationId: "conv_agent_dm",
          senderPrincipalId: "agent_lin",
          onBehalfOfHumanId: "human_lin",
          replyToMessageId: null,
          msgType: "approval_card",
          content: {
            approvalId: "appr_seed_send_recap",
            text: "建议向「产品研发协同群」发送 M1 评审时间与交付确认草稿。",
          },
          serverSeq: 2,
          deliveryState: "delivered",
          createdAt: t3,
        },
      ],
      conv_group_rnd: [
        {
          id: "msg_seed_3",
          clientMsgId: "cmsg_seed_3",
          conversationId: "conv_group_rnd",
          senderPrincipalId: "human_chen",
          onBehalfOfHumanId: null,
          replyToMessageId: null,
          msgType: "text",
          content: {
            text: "各位，zenvio-protocol 的消息信封和 SQLite Schema 已经按架构文档对齐，周三下午评审前需要确认桌面三栏审批卡片的交互细节。",
          },
          serverSeq: 3,
          deliveryState: "delivered",
          createdAt: t1,
        },
        {
          id: "msg_seed_4",
          clientMsgId: "cmsg_seed_4",
          conversationId: "conv_group_rnd",
          senderPrincipalId: "agent_chen",
          onBehalfOfHumanId: "human_chen",
          replyToMessageId: null,
          msgType: "text",
          content: {
            text: "已同步整理本群近 24 小时待确认事项：1) 三栏审批卡片双向状态同步；2) MCP stdio 写入类工具默认拦截策略。",
          },
          serverSeq: 4,
          deliveryState: "delivered",
          createdAt: t2,
        },
        {
          id: "msg_seed_5",
          clientMsgId: "cmsg_seed_5",
          conversationId: "conv_group_rnd",
          senderPrincipalId: "agent_lin",
          onBehalfOfHumanId: "human_lin",
          replyToMessageId: null,
          msgType: "approval_card",
          content: {
            approvalId: "appr_seed_mcp_doc",
            text: "建议调用 enterprise-docs-mcp 创建周三评审议程文档。",
          },
          serverSeq: 5,
          deliveryState: "delivered",
          createdAt: t4,
        },
      ],
      conv_dm_chen: [
        {
          id: "msg_seed_6",
          clientMsgId: "cmsg_seed_6",
          conversationId: "conv_dm_chen",
          senderPrincipalId: "human_chen",
          onBehalfOfHumanId: null,
          replyToMessageId: null,
          msgType: "text",
          content: {
            text: "本地优先的 outbox 幂等重放测试跑通了，稍后我们可以直接接上 zenvio-server 的 WebSocket 网关。",
          },
          serverSeq: 6,
          deliveryState: "delivered",
          createdAt: t2,
        },
      ],
    },
    approvals: [
      {
        id: "appr_seed_send_recap",
        conversationId: "conv_agent_dm",
        messageId: "msg_seed_2",
        agentPrincipalId: "agent_lin",
        actionType: "send_message",
        targetSummary: "产品研发协同群 (@channel)",
        payload: {
          targetConversationId: "conv_group_rnd",
          text: "收到，周三 15:00 评审 M1 桌面工作台与 Approval Gate 交互；我这边会提前把 SQLite 与三栏审批卡片的验收清单放到群里。",
        },
        editedPayload: null,
        executionResult: null,
        rationale: "代表你向「产品研发协同群」外发消息，依据默认安全策略需你确认后投递 Outbox。",
        status: "pending",
        matchedRuleId: null,
        decidedAt: null,
        createdAt: t3,
      },
      {
        id: "appr_seed_mcp_doc",
        conversationId: "conv_group_rnd",
        messageId: "msg_seed_5",
        agentPrincipalId: "agent_lin",
        actionType: "mcp_tool_call",
        targetSummary: "enterprise-docs-mcp / docs.create_note",
        payload: {
          serverId: "mcp_docs",
          server: "enterprise-docs-mcp",
          tool: "docs.create_note",
          arguments: {
            space: "Zenvio-RND",
            title: "M1 架构与审批流评审议程",
            visibility: "team",
          },
        },
        editedPayload: null,
        executionResult: null,
        rationale:
          "该 MCP 工具会在企业文档库写入新页面，属于有副作用的外部工具调用，默认需要主人审批。",
        status: "pending",
        matchedRuleId: null,
        decidedAt: null,
        createdAt: t4,
      },
    ],
    delegationRules: [
      {
        id: "rule_readonly_calendar",
        ownerHumanId: "human_lin",
        name: "允许只读查询日历空闲时段",
        actionType: "mcp_tool_call",
        scope: { server: "calendar-mcp", mode: "read_only" },
        decision: "allow",
        enabled: true,
        hitCount: 3,
        createdAt: t0,
        updatedAt: t0,
      },
    ],
    agentConfig: {
      id: "cfg_default",
      principalId: "agent_lin",
      providerKind: "openai_compatible",
      baseUrl: "https://api.openai.com/v1",
      modelName: "gpt-4.1-mini",
      apiKeyRef: "zenvio:keyring:llm:default",
      hasApiKey: false,
      systemPrompt:
        "你是林岚的个人静使（Personal Agent）。保持安静、克制、清晰，所有外发消息和写操作工具必须先经审批门禁。",
      temperature: 0.3,
      isDefault: true,
      updatedAt: t0,
    },
    mcpServers: [
      {
        id: "mcp_calendar",
        name: "calendar-mcp",
        transport: "stdio",
        commandOrUrl: "npx",
        args: ["-y", "@zenvio/mcp-calendar"],
        defaultToolPolicy: "read_only_auto",
        enabled: true,
        status: "configured",
        tokenRef: null,
        hasAuthToken: false,
        tools: [
          {
            name: "calendar.free_slots",
            description: "查询成员日历空闲时段（只读）",
            inputSchema: { type: "object" },
          },
        ],
        lastError: null,
      },
      {
        id: "mcp_docs",
        name: "enterprise-docs-mcp",
        transport: "http",
        commandOrUrl: "https://mcp.internal.zenvio.local/docs",
        args: [],
        defaultToolPolicy: "require_approval",
        enabled: true,
        status: "configured",
        tokenRef: "zenvio:keyring:mcp:mcp_docs",
        hasAuthToken: false,
        tools: [
          {
            name: "docs.create_note",
            description: "在企业文档库创建协同页面（写操作，需审批）",
            inputSchema: { type: "object" },
          },
        ],
        lastError: null,
      },
    ],
    syncCursor: {
      scope: "workspace:ws_zenvio",
      lastSeq: 0,
      updatedAt: t4,
    },
    outboxPendingCount: 0,
    relayConfig: {
      serverUrl: "http://127.0.0.1:8787",
      tokenRef: "zenvio:keyring:relay:workspace_token",
      hasToken: false,
      autoConnect: false,
      updatedAt: t0,
    },
    syncStatus: {
      state: "offline",
      serverUrl: "http://127.0.0.1:8787",
      lastSeq: 0,
      outboxPendingCount: 0,
      lastSyncedAt: null,
      lastError: null,
    },
    activeTasks: [
      {
        id: "a2a_sync_review",
        initiatorPrincipalId: "agent_lin",
        targetAgentId: "agent_chen",
        conversationId: "conv_group_rnd",
        title: "与 静使 · 陈序 协调周三 M1 评审议程",
        status: "waiting_approval",
        summary: "已起草群同步回复，等待主人确认发送。",
        approvalRequestId: "appr_seed_send_recap",
        createdAt: "2026-12-27T09:20:00Z",
        updatedAt: t3,
      },
      {
        id: "a2a_digest_daily",
        initiatorPrincipalId: "agent_lin",
        targetAgentId: "agent_shen",
        conversationId: "conv_agent_dm",
        title: "汇总跨群未读上下文并静默归档",
        status: "working",
        summary: "持续静默整理跨群上下文，不打扰主人。",
        approvalRequestId: null,
        createdAt: "2026-12-27T09:05:00Z",
        updatedAt: t1,
      },
    ],
    agentCards: [
      {
        agentId: "agent_lin",
        name: "静使 · 林岚",
        description: "企业工作区内本地个人静使，支持静默摘要、草拟与审批门禁协同",
        capabilities: ["summarize", "draft_reply", "mcp_tools", "local_a2a_coordinate"],
        protocolVersion: "0.1",
        localOnly: true,
      },
      {
        agentId: "agent_chen",
        name: "静使 · 陈序",
        description: "企业工作区内本地个人静使，支持静默摘要、草拟与审批门禁协同",
        capabilities: ["schedule_coordinate", "context_digest", "local_a2a_delegate"],
        protocolVersion: "0.1",
        localOnly: true,
      },
      {
        agentId: "agent_shen",
        name: "静使 · 沈微",
        description: "企业工作区内本地个人静使，支持静默摘要、草拟与审批门禁协同",
        capabilities: ["schedule_coordinate", "context_digest", "local_a2a_delegate"],
        protocolVersion: "0.1",
        localOnly: true,
      },
    ],
  };
}

export class InMemoryWorkbenchBackend {
  private snapshot: WorkbenchSnapshot;
  private secrets = new Map<string, string>();
  private streamListeners = new Set<(event: AgentStreamEvent) => void>();
  private syncStatusListeners = new Set<(status: SyncStatusSnapshot) => void>();
  private cancelledTurns = new Set<string>();
  private counter = 1;
  private streamDelayMs: number;

  constructor(initial?: WorkbenchSnapshot, options?: { streamDelayMs?: number }) {
    this.snapshot = initial ?? createFallbackWorkbenchSnapshot();
    this.streamDelayMs = options?.streamDelayMs ?? 120;
  }

  onStream(listener: (event: AgentStreamEvent) => void): () => void {
    this.streamListeners.add(listener);
    return () => {
      this.streamListeners.delete(listener);
    };
  }

  onSyncStatus(listener: (status: SyncStatusSnapshot) => void): () => void {
    this.syncStatusListeners.add(listener);
    return () => {
      this.syncStatusListeners.delete(listener);
    };
  }

  private emitSyncStatus() {
    this.snapshot.syncStatus.lastSeq = this.snapshot.syncCursor.lastSeq;
    this.snapshot.syncStatus.outboxPendingCount = this.snapshot.outboxPendingCount;
    this.snapshot.syncStatus.serverUrl = this.snapshot.relayConfig.serverUrl;
    const copy = structuredClone(this.snapshot.syncStatus);
    for (const listener of this.syncStatusListeners) {
      listener(copy);
    }
  }

  private emitStream(event: AgentStreamEvent) {
    for (const listener of this.streamListeners) {
      listener(structuredClone(event));
    }
  }

  bootstrap(): WorkbenchSnapshot {
    return structuredClone(this.snapshot);
  }

  getAgentConfig(): AgentConfigSummary | null {
    return this.snapshot.agentConfig ? structuredClone(this.snapshot.agentConfig) : null;
  }

  saveAgentConfig(input: SaveAgentConfigInput): AgentConfigSummary {
    const modelName = input.modelName.trim();
    if (!modelName) {
      throw new Error("model name cannot be empty");
    }
    const now = new Date().toISOString();
    const apiKeyRef = this.snapshot.agentConfig?.apiKeyRef ?? "zenvio:keyring:llm:default";
    const next: AgentConfigSummary = {
      id: this.snapshot.agentConfig?.id ?? "cfg_default",
      principalId: input.principalId,
      providerKind: input.providerKind,
      baseUrl: input.baseUrl?.trim() ? input.baseUrl.trim() : null,
      modelName,
      apiKeyRef,
      hasApiKey: this.secrets.has(apiKeyRef),
      systemPrompt: input.systemPrompt.trim(),
      temperature: Math.min(2, Math.max(0, input.temperature)),
      isDefault: true,
      updatedAt: now,
    };
    this.snapshot.agentConfig = next;
    return structuredClone(next);
  }

  setApiKey(input: SetApiKeyInput): AgentConfigSummary {
    const cfg = this.snapshot.agentConfig;
    if (!cfg) {
      throw new Error(`agent config not found for ${input.principalId}`);
    }
    const trimmed = input.apiKey.trim();
    if (trimmed) {
      this.secrets.set(cfg.apiKeyRef, trimmed);
      cfg.hasApiKey = true;
    } else {
      this.secrets.delete(cfg.apiKeyRef);
      cfg.hasApiKey = false;
    }
    cfg.updatedAt = new Date().toISOString();
    return structuredClone(cfg);
  }

  deleteApiKey(input: DeleteApiKeyInput): AgentConfigSummary {
    const cfg = this.snapshot.agentConfig;
    if (!cfg) {
      throw new Error(`agent config not found for ${input.principalId}`);
    }
    this.secrets.delete(cfg.apiKeyRef);
    cfg.hasApiKey = false;
    cfg.updatedAt = new Date().toISOString();
    return structuredClone(cfg);
  }

  saveRelayConfig(input: SaveRelayConfigInput): RelayConfigSummary {
    const serverUrl = input.serverUrl.trim().replace(/\/+$/, "");
    if (!serverUrl || (!serverUrl.startsWith("http://") && !serverUrl.startsWith("https://"))) {
      throw new Error("serverUrl must start with http:// or https://");
    }
    this.snapshot.relayConfig = {
      ...this.snapshot.relayConfig,
      serverUrl,
      autoConnect: input.autoConnect,
      updatedAt: new Date().toISOString(),
    };
    this.emitSyncStatus();
    return structuredClone(this.snapshot.relayConfig);
  }

  setRelayToken(input: SetRelayTokenInput): RelayConfigSummary {
    const trimmed = input.token.trim();
    const tokenRef = this.snapshot.relayConfig.tokenRef;
    if (trimmed) {
      this.secrets.set(tokenRef, trimmed);
      this.snapshot.relayConfig.hasToken = true;
    } else {
      this.secrets.delete(tokenRef);
      this.snapshot.relayConfig.hasToken = false;
    }
    this.snapshot.relayConfig.updatedAt = new Date().toISOString();
    return structuredClone(this.snapshot.relayConfig);
  }

  deleteRelayToken(): RelayConfigSummary {
    this.secrets.delete(this.snapshot.relayConfig.tokenRef);
    this.snapshot.relayConfig.hasToken = false;
    this.snapshot.relayConfig.updatedAt = new Date().toISOString();
    return structuredClone(this.snapshot.relayConfig);
  }

  connectSync(): SyncStatusSnapshot {
    if (!this.snapshot.relayConfig.hasToken) {
      this.snapshot.syncStatus.state = "auth_failed";
      this.snapshot.syncStatus.lastError = "尚未配置工作区 Token，请先在中继设置中保存至系统钥匙串";
      this.emitSyncStatus();
      throw new Error(this.snapshot.syncStatus.lastError);
    }
    this.snapshot.syncStatus.state = "connected";
    this.snapshot.syncStatus.lastError = null;
    return this.triggerSync();
  }

  disconnectSync(): SyncStatusSnapshot {
    this.snapshot.syncStatus.state = "offline";
    this.snapshot.syncStatus.lastError = null;
    this.emitSyncStatus();
    return structuredClone(this.snapshot.syncStatus);
  }

  triggerSync(): SyncStatusSnapshot {
    if (!this.snapshot.relayConfig.hasToken) {
      this.snapshot.syncStatus.state = "auth_failed";
      this.snapshot.syncStatus.lastError = "尚未配置工作区 Token，请先在中继设置中保存至系统钥匙串";
      this.emitSyncStatus();
      throw new Error(this.snapshot.syncStatus.lastError);
    }
    const now = new Date().toISOString();
    for (const msgs of Object.values(this.snapshot.messagesByConversation)) {
      for (const msg of msgs) {
        if (msg.deliveryState === "local_pending") {
          this.snapshot.syncCursor.lastSeq += 1;
          msg.serverSeq = this.snapshot.syncCursor.lastSeq;
          msg.deliveryState = "sent";
        }
      }
    }
    this.snapshot.outboxPendingCount = 0;
    this.snapshot.syncCursor.updatedAt = now;
    this.snapshot.syncStatus.lastSyncedAt = now;
    this.snapshot.syncStatus.lastError = null;
    this.emitSyncStatus();
    return structuredClone(this.snapshot.syncStatus);
  }

  createConversation(input: CreateConversationInput): Conversation {
    const title = input.title.trim();
    if (!title) {
      throw new Error("conversation title cannot be empty");
    }
    const now = new Date().toISOString();
    const convId = input.id?.trim() || `conv_local_${this.counter++}`;
    const memberIds = Array.from(new Set([input.createdBy, ...input.memberIds].filter(Boolean)));
    const conv: Conversation = {
      id: convId,
      kind: input.kind,
      title,
      createdBy: input.createdBy,
      lastMessageId: null,
      lastActivityAt: now,
      createdAt: now,
      memberIds,
    };
    this.snapshot.conversations = [
      ...this.snapshot.conversations.filter((c) => c.kind === "agent_dm"),
      conv,
      ...this.snapshot.conversations.filter((c) => c.kind !== "agent_dm"),
    ];
    this.snapshot.messagesByConversation[conv.id] = [];
    if (this.snapshot.syncStatus.state !== "connected") {
      this.snapshot.outboxPendingCount += 1;
    } else {
      this.snapshot.syncCursor.lastSeq += 1;
    }
    this.emitSyncStatus();
    return structuredClone(conv);
  }

  sendMessage(input: SendMessageInput): SendMessageOutput {
    return this.insertMessageInternal(input, false);
  }

  private insertMessageInternal(
    input: SendMessageInput,
    allowAgentSender: boolean,
  ): SendMessageOutput {
    const trimmed = input.text.trim();
    if (!trimmed) {
      throw new Error("message text cannot be empty");
    }

    const sender = this.snapshot.principals.find((p) => p.id === input.senderPrincipalId);
    if (!allowAgentSender && sender?.kind === "personal_agent") {
      throw new Error(
        "个人静使外发消息必须经过 Approval Gate 审批门禁，禁止直接通过 sendMessage 发送",
      );
    }

    const conv = this.snapshot.conversations.find((c) => c.id === input.conversationId);
    const isPrivateAgentDm = conv?.kind === "agent_dm";

    const now = new Date().toISOString();
    const seqId = this.counter++;
    const msgId = `msg_local_${seqId}`;
    const clientMsgId = `cmsg_local_${seqId}`;

    const message: MessageEnvelope = {
      id: msgId,
      clientMsgId,
      conversationId: input.conversationId,
      senderPrincipalId: input.senderPrincipalId,
      onBehalfOfHumanId: sender?.ownerHumanId ?? null,
      replyToMessageId: input.replyToMessageId,
      msgType: "text",
      content: { text: trimmed },
      serverSeq: null,
      deliveryState: isPrivateAgentDm ? "delivered" : "local_pending",
      createdAt: now,
    };

    const outboxItem: OutboxItem | null = isPrivateAgentDm
      ? null
      : {
          id: `out_local_${seqId}`,
          clientMsgId,
          conversationId: input.conversationId,
          payload: {
            messageId: msgId,
            clientMsgId,
            conversationId: input.conversationId,
            senderPrincipalId: input.senderPrincipalId,
            onBehalfOfHumanId: sender?.ownerHumanId ?? null,
            replyToMessageId: input.replyToMessageId,
            msgType: "text",
            content: message.content,
          },
          status: "queued",
          retryCount: 0,
          nextRetryAt: null,
          lastError: null,
          createdAt: now,
          updatedAt: now,
        };

    const list = this.snapshot.messagesByConversation[input.conversationId] ?? [];
    this.snapshot.messagesByConversation[input.conversationId] = [...list, message];
    if (outboxItem) {
      this.snapshot.outboxPendingCount += 1;
    }

    if (conv) {
      conv.lastMessageId = msgId;
      conv.lastActivityAt = now;
    }

    return {
      message: structuredClone(message),
      outboxItem: outboxItem ? structuredClone(outboxItem) : null,
    };
  }

  sendAgentChat(input: AgentChatInput): AgentChatStartOutput {
    const sent = this.sendMessage({
      conversationId: input.conversationId,
      senderPrincipalId: this.snapshot.currentHuman.id,
      text: input.text,
      replyToMessageId: null,
    });

    const turnId = `turn_local_${this.counter++}`;
    const cfg = this.snapshot.agentConfig;
    const hasKey = cfg ? this.secrets.has(cfg.apiKeyRef) : false;

    queueMicrotask(() => {
      if (!cfg || !hasKey) {
        this.emitStream({
          turnId,
          conversationId: input.conversationId,
          kind: "error",
          delta: null,
          message: null,
          error: "尚未配置模型 API Key，请先在模型设置中保存至系统钥匙串",
          errorCode: "missing_api_key",
        });
        return;
      }

      this.emitStream({
        turnId,
        conversationId: input.conversationId,
        kind: "started",
        delta: null,
        message: null,
        error: null,
        errorCode: null,
      });

      const chunks = [
        `已收到你的指令（「${input.text.trim()}」）。`,
        `当前使用 ${cfg.providerKind === "anthropic" ? "Anthropic" : "OpenAI 兼容"} · ${cfg.modelName}（浏览器预览模式模拟流式回复），`,
        "若涉及外发消息或写入工具，仍会先经审批门禁由你确认。",
      ];

      let index = 0;
      const emitNext = () => {
        if (this.cancelledTurns.has(turnId)) {
          this.cancelledTurns.delete(turnId);
          this.emitStream({
            turnId,
            conversationId: input.conversationId,
            kind: "error",
            delta: null,
            message: null,
            error: "已取消本次生成",
            errorCode: "cancelled",
          });
          return;
        }

        if (index < chunks.length) {
          const delta = chunks[index++] ?? "";
          this.emitStream({
            turnId,
            conversationId: input.conversationId,
            kind: "delta",
            delta,
            message: null,
            error: null,
            errorCode: null,
          });
          if (this.streamDelayMs <= 0) {
            queueMicrotask(emitNext);
          } else {
            setTimeout(emitNext, this.streamDelayMs);
          }
          return;
        }

        const now = new Date().toISOString();
        const seqId = this.counter++;
        const agentMsg: MessageEnvelope = {
          id: `msg_agent_${seqId}`,
          clientMsgId: `cmsg_agent_${seqId}`,
          conversationId: input.conversationId,
          senderPrincipalId: this.snapshot.personalAgent.id,
          onBehalfOfHumanId: this.snapshot.currentHuman.id,
          replyToMessageId: null,
          msgType: "markdown",
          content: { text: chunks.join("") },
          serverSeq: null,
          deliveryState: "delivered",
          createdAt: now,
        };
        const existing = this.snapshot.messagesByConversation[input.conversationId] ?? [];
        this.snapshot.messagesByConversation[input.conversationId] = [...existing, agentMsg];
        const conv = this.snapshot.conversations.find((c) => c.id === input.conversationId);
        if (conv) {
          conv.lastMessageId = agentMsg.id;
          conv.lastActivityAt = now;
        }

        this.emitStream({
          turnId,
          conversationId: input.conversationId,
          kind: "completed",
          delta: null,
          message: agentMsg,
          error: null,
          errorCode: null,
        });
      };

      if (this.streamDelayMs <= 0) {
        queueMicrotask(emitNext);
      } else {
        setTimeout(emitNext, this.streamDelayMs);
      }
    });

    return {
      turnId,
      userMessage: sent.message,
    };
  }

  cancelAgentChat(turnId: string): boolean {
    this.cancelledTurns.add(turnId);
    return true;
  }

  decideApproval(input: ApprovalDecisionInput): ApprovalDecisionOutput {
    const existing = this.snapshot.approvals.find((a) => a.id === input.approvalId);
    if (!existing) {
      throw new Error(`approval ${input.approvalId} not found`);
    }
    // P0-3: guard against concurrent/duplicate decisions
    if (existing.status !== "pending") {
      throw new Error(
        `approval ${input.approvalId} already decided with status ${existing.status}`,
      );
    }

    const editedPayload =
      input.decision === "edit_and_send" ? structuredClone(input.editedPayload) : null;
    if (input.decision === "edit_and_send" && !editedPayload) {
      throw new Error("EditAndSend 必须提供编辑后的内容或参数");
    }

    const effectivePayload = editedPayload ?? existing.payload;

    // P1-5: validate payload before mutating status or persisting delegation rules
    if (input.decision === "approve" || input.decision === "edit_and_send") {
      if (existing.actionType === "send_message" || existing.actionType === "a2a_delegate") {
        const text = typeof effectivePayload.text === "string" ? effectivePayload.text.trim() : "";
        if (!text) {
          throw new Error("审批发送的消息内容不能为空");
        }
      } else if (existing.actionType === "mcp_tool_call") {
        const server =
          typeof effectivePayload.serverId === "string"
            ? effectivePayload.serverId.trim()
            : typeof effectivePayload.server === "string"
              ? effectivePayload.server.trim()
              : "";
        const tool =
          typeof effectivePayload.tool === "string"
            ? effectivePayload.tool.trim()
            : typeof effectivePayload.toolName === "string"
              ? effectivePayload.toolName.trim()
              : "";
        if (!server || !tool) {
          throw new Error("MCP 工具审批参数缺少有效的 serverId/server 或 tool 字段");
        }
      }
    }

    const now = new Date().toISOString();
    const statusMap = {
      approve: "approved",
      edit_and_send: "edited_approved",
      reject: "rejected",
    } as const;

    existing.status = statusMap[input.decision];
    existing.decidedAt = now;
    existing.editedPayload = editedPayload;

    let createdRule: DelegationRule | null = null;
    if (input.rememberRule && input.decision !== "reject") {
      const ruleId = `rule_local_${this.counter++}`;
      const scope: Record<string, unknown> =
        existing.actionType === "mcp_tool_call"
          ? {
              serverId:
                typeof effectivePayload.serverId === "string"
                  ? effectivePayload.serverId
                  : effectivePayload.server,
              tool:
                typeof effectivePayload.tool === "string"
                  ? effectivePayload.tool
                  : effectivePayload.toolName,
            }
          : {
              targetConversationId:
                typeof effectivePayload.targetConversationId === "string"
                  ? effectivePayload.targetConversationId
                  : existing.conversationId,
            };
      createdRule = {
        id: ruleId,
        ownerHumanId: this.snapshot.currentHuman.id,
        name: input.ruleName?.trim() || `允许自动执行：${existing.targetSummary}`,
        actionType: existing.actionType,
        scope,
        decision: "allow",
        enabled: true,
        hitCount: 1,
        createdAt: now,
        updatedAt: now,
      };
      existing.matchedRuleId = ruleId;
      this.snapshot.delegationRules = [createdRule, ...this.snapshot.delegationRules];
    }

    let emittedMessage: MessageEnvelope | null = null;
    let toolOutput: Record<string, unknown> | null = null;

    if (
      (input.decision === "approve" || input.decision === "edit_and_send") &&
      (existing.actionType === "send_message" || existing.actionType === "a2a_delegate")
    ) {
      const targetConv =
        typeof effectivePayload.targetConversationId === "string"
          ? effectivePayload.targetConversationId
          : existing.conversationId;
      const text = typeof effectivePayload.text === "string" ? effectivePayload.text.trim() : "";

      if (text) {
        const sent = this.insertMessageInternal(
          {
            conversationId: targetConv,
            senderPrincipalId: existing.agentPrincipalId,
            text,
            replyToMessageId: null,
          },
          true,
        );
        emittedMessage = sent.message;
      }
    } else if (
      (input.decision === "approve" || input.decision === "edit_and_send") &&
      existing.actionType === "mcp_tool_call"
    ) {
      const toolLabel = typeof effectivePayload.tool === "string" ? effectivePayload.tool : "tool";
      toolOutput = {
        ok: true,
        mode: "preview_mock",
        tool: toolLabel,
        content: [
          {
            type: "text",
            text: `已批准并模拟执行 ${toolLabel}`,
          },
        ],
      };
      existing.status = "executed";
      existing.executionResult = toolOutput;
    }

    for (const task of this.snapshot.activeTasks) {
      if (task.approvalRequestId === existing.id) {
        task.status = input.decision === "reject" ? "rejected" : "completed";
        task.summary =
          input.decision === "reject"
            ? "主人已拒绝该协同审批请求。"
            : "主人已批准并完成外发/执行。";
        task.updatedAt = now;
      }
    }

    return {
      approval: structuredClone(existing),
      createdRule: createdRule ? structuredClone(createdRule) : null,
      emittedMessage: emittedMessage ? structuredClone(emittedMessage) : null,
      toolOutput: toolOutput ? structuredClone(toolOutput) : null,
    };
  }

  toggleDelegationRule(input: ToggleDelegationRuleInput): DelegationRule {
    const rule = this.snapshot.delegationRules.find((r) => r.id === input.ruleId);
    if (!rule) {
      throw new Error(`delegation rule ${input.ruleId} not found`);
    }
    rule.enabled = input.enabled;
    rule.updatedAt = new Date().toISOString();
    return structuredClone(rule);
  }

  deleteDelegationRule(input: DeleteDelegationRuleInput): void {
    this.snapshot.delegationRules = this.snapshot.delegationRules.filter(
      (r) => r.id !== input.ruleId,
    );
  }

  saveMcpServer(input: SaveMcpServerInput): McpServerSummary {
    const name = input.name.trim();
    const commandOrUrl = input.commandOrUrl.trim();
    if (!name || !commandOrUrl) {
      throw new Error("MCP server name and commandOrUrl are required");
    }
    if (input.transport === "http") {
      const lower = commandOrUrl.toLowerCase();
      const validHttp =
        lower.startsWith("https://") ||
        lower.startsWith("http://127.0.0.1") ||
        lower.startsWith("http://localhost") ||
        lower.startsWith("http://[::1]");
      if (!validHttp) {
        throw new Error(
          "HTTP MCP 服务仅允许 https://（或本地开发 http://127.0.0.1 / http://localhost）",
        );
      }
    } else {
      if (input.enabled && !input.trustedStdio) {
        throw new Error("启用本地 stdio MCP 服务前必须先显式确认信任该命令");
      }
      const first = commandOrUrl.split(/\s+/)[0]?.replace(/^['"]|['"]$/g, "") ?? "";
      const base = first.split(/[\\/]/).pop()?.toLowerCase() ?? "";
      if (!base || BLOCKED_STDIO_SHELLS.has(base)) {
        throw new Error(`安全策略禁止将通用 Shell 解释器 (${base}) 配置为 stdio MCP 启动命令`);
      }
    }
    const id = input.id?.trim() || `mcp_local_${this.counter++}`;
    const tokenRef = input.transport === "http" ? `zenvio:keyring:mcp:${id}` : null;
    const existing = this.snapshot.mcpServers.find((s) => s.id === id);
    if (input.transport === "stdio" && existing?.tokenRef) {
      this.secrets.delete(existing.tokenRef);
    }
    const next: McpServerSummary = {
      id,
      name,
      transport: input.transport,
      commandOrUrl,
      args: input.args,
      defaultToolPolicy: input.defaultToolPolicy,
      enabled: input.enabled,
      status: input.enabled ? "configured" : "disabled",
      tokenRef,
      hasAuthToken: tokenRef ? this.secrets.has(tokenRef) : false,
      tools: existing?.tools ?? [],
      lastError: null,
    };
    if (existing) {
      this.snapshot.mcpServers = this.snapshot.mcpServers.map((s) => (s.id === id ? next : s));
    } else {
      this.snapshot.mcpServers = [...this.snapshot.mcpServers, next];
    }
    return structuredClone(next);
  }

  deleteMcpServer(input: DeleteMcpServerInput): void {
    const existing = this.snapshot.mcpServers.find((s) => s.id === input.serverId);
    if (existing?.tokenRef) {
      this.secrets.delete(existing.tokenRef);
    }
    this.snapshot.mcpServers = this.snapshot.mcpServers.filter((s) => s.id !== input.serverId);
  }

  setMcpToken(input: SetMcpTokenInput): McpServerSummary {
    const server = this.snapshot.mcpServers.find((s) => s.id === input.serverId);
    if (!server || !server.tokenRef) {
      throw new Error("HTTP MCP server not found");
    }
    const trimmed = input.token.trim();
    if (trimmed) {
      this.secrets.set(server.tokenRef, trimmed);
      server.hasAuthToken = true;
    } else {
      this.secrets.delete(server.tokenRef);
      server.hasAuthToken = false;
    }
    return structuredClone(server);
  }

  deleteMcpToken(input: DeleteMcpTokenInput): McpServerSummary {
    const server = this.snapshot.mcpServers.find((s) => s.id === input.serverId);
    if (!server) {
      throw new Error("MCP server not found");
    }
    if (server.tokenRef) {
      this.secrets.delete(server.tokenRef);
    }
    server.hasAuthToken = false;
    return structuredClone(server);
  }

  refreshMcpTools(serverId: string): McpServerSummary {
    const server = this.snapshot.mcpServers.find((s) => s.id === serverId);
    if (!server) {
      throw new Error("MCP server not found");
    }
    server.status = "connected";
    if (server.tools.length === 0) {
      server.tools = [
        {
          name: `${server.name}.ping`,
          description: "本地预览模式下模拟发现的 MCP 工具",
          inputSchema: { type: "object" },
        },
      ];
    }
    return structuredClone(server);
  }

  private ruleMatchesScope(
    scope: Record<string, unknown>,
    targetSummary: string,
    payload: Record<string, unknown>,
  ): boolean {
    let checked = 0;
    if (typeof scope.targetConversationId === "string") {
      checked += 1;
      if (payload.targetConversationId !== scope.targetConversationId) return false;
    }
    if (typeof scope.targetSummary === "string") {
      checked += 1;
      if (targetSummary !== scope.targetSummary) return false;
    }
    if (typeof scope.serverId === "string") {
      checked += 1;
      if (payload.serverId !== scope.serverId && payload.server !== scope.serverId) return false;
    }
    if (typeof scope.server === "string") {
      checked += 1;
      if (payload.server !== scope.server && payload.serverId !== scope.server) return false;
    }
    if (typeof scope.tool === "string") {
      checked += 1;
      if (payload.tool !== scope.tool && payload.toolName !== scope.tool) return false;
    }
    if (typeof scope.mode === "string") {
      checked += 1;
      if (scope.mode !== "read_only" || payload.readOnly !== true) return false;
    }
    return checked > 0;
  }

  private findMatchingRule(
    actionType: ApprovalRequest["actionType"],
    targetSummary: string,
    payload: Record<string, unknown>,
  ): DelegationRule | undefined {
    const active = this.snapshot.delegationRules.filter(
      (r) => r.enabled && r.actionType === actionType,
    );
    // Deny-first priority (P1-4)
    const denied = active.find(
      (r) => r.decision === "deny" && this.ruleMatchesScope(r.scope, targetSummary, payload),
    );
    if (denied) return denied;
    return active.find(
      (r) => r.decision === "allow" && this.ruleMatchesScope(r.scope, targetSummary, payload),
    );
  }

  callMcpTool(input: McpToolCallInput): ProposalOutcome {
    const server = this.snapshot.mcpServers.find(
      (s) => s.id === input.serverId || s.name === input.serverId,
    );
    if (!server) {
      throw new Error(`MCP server ${input.serverId} not found`);
    }
    const toolMeta = server.tools.find((t) => t.name === input.toolName);
    const readOnly = Boolean(toolMeta?.readOnly);
    const targetSummary = `${server.name} / ${input.toolName}`;
    const payload = {
      serverId: server.id,
      server: server.name,
      tool: input.toolName,
      arguments: input.arguments,
      readOnly,
    };
    const now = new Date().toISOString();
    const matched = this.findMatchingRule("mcp_tool_call", targetSummary, payload);

    if (matched?.decision === "deny") {
      matched.hitCount += 1;
      const approval: ApprovalRequest = {
        id: `appr_local_${this.counter++}`,
        conversationId: input.conversationId,
        messageId: null,
        agentPrincipalId: this.snapshot.personalAgent.id,
        actionType: "mcp_tool_call",
        targetSummary,
        payload,
        editedPayload: null,
        executionResult: null,
        rationale: `${input.rationale ?? "调用 MCP 工具"}（命中拒绝规则：${matched.name}）`,
        status: "rejected",
        matchedRuleId: matched.id,
        decidedAt: now,
        createdAt: now,
      };
      this.snapshot.approvals = [approval, ...this.snapshot.approvals];
      return {
        approval: structuredClone(approval),
        autoApproved: false,
        cardMessage: null,
        emittedMessage: null,
        toolOutput: null,
      };
    }

    if (matched) {
      matched.hitCount += 1;
      const toolOutput = {
        ok: true,
        autoApprovedBy: matched.name,
        content: [{ type: "text", text: `规则自动放行并执行 ${targetSummary}` }],
      };
      const approval: ApprovalRequest = {
        id: `appr_local_${this.counter++}`,
        conversationId: input.conversationId,
        messageId: null,
        agentPrincipalId: this.snapshot.personalAgent.id,
        actionType: "mcp_tool_call",
        targetSummary,
        payload,
        editedPayload: null,
        executionResult: toolOutput,
        rationale: `${input.rationale ?? "调用 MCP 工具"}（命中委托规则：${matched.name}）`,
        status: "executed",
        matchedRuleId: matched.id,
        decidedAt: now,
        createdAt: now,
      };
      this.snapshot.approvals = [approval, ...this.snapshot.approvals];
      return {
        approval: structuredClone(approval),
        autoApproved: true,
        cardMessage: null,
        emittedMessage: null,
        toolOutput,
      };
    }

    const apprId = `appr_local_${this.counter++}`;
    const msgId = `msg_card_${this.counter++}`;
    const cardMessage: MessageEnvelope = {
      id: msgId,
      clientMsgId: `cmsg_card_${this.counter++}`,
      conversationId: input.conversationId,
      senderPrincipalId: this.snapshot.personalAgent.id,
      onBehalfOfHumanId: this.snapshot.currentHuman.id,
      replyToMessageId: null,
      msgType: "approval_card",
      content: {
        approvalId: apprId,
        text: `请求审批（${targetSummary}）：${input.rationale ?? "调用外部 MCP 工具默认需要主人确认"}`,
      },
      serverSeq: null,
      deliveryState: "delivered",
      createdAt: now,
    };
    const approval: ApprovalRequest = {
      id: apprId,
      conversationId: input.conversationId,
      messageId: msgId,
      agentPrincipalId: this.snapshot.personalAgent.id,
      actionType: "mcp_tool_call",
      targetSummary,
      payload,
      editedPayload: null,
      executionResult: null,
      rationale: input.rationale ?? `调用 MCP 工具 ${targetSummary}，默认须经审批门禁确认。`,
      status: "pending",
      matchedRuleId: null,
      decidedAt: null,
      createdAt: now,
    };
    this.snapshot.approvals = [approval, ...this.snapshot.approvals];
    const existing = this.snapshot.messagesByConversation[input.conversationId] ?? [];
    this.snapshot.messagesByConversation[input.conversationId] = [...existing, cardMessage];
    return {
      approval: structuredClone(approval),
      autoApproved: false,
      cardMessage: structuredClone(cardMessage),
      emittedMessage: null,
      toolOutput: null,
    };
  }

  delegateA2aTask(input: A2aDelegateInput): A2aDelegateOutput {
    const conv = this.snapshot.conversations.find((c) => c.id === input.targetConversationId);
    if (!conv) {
      throw new Error(`conversation ${input.targetConversationId} not found`);
    }
    const now = new Date().toISOString();
    const cleanInstruction = input.instruction.trim().replace(/[。.！!]+$/, "");
    const draftText =
      input.draftText?.trim() ||
      `【静使协同草稿】各位好，关于「${conv.title}」：${cleanInstruction}。如无异议，我们按该安排同步推进。`;
    const payload = {
      targetConversationId: conv.id,
      targetAgentId: input.targetAgentId,
      text: draftText,
    };

    const matched = this.findMatchingRule("send_message", conv.title, payload);
    const taskId = `a2a_local_${this.counter++}`;

    if (matched?.decision === "deny") {
      matched.hitCount += 1;
      const approval: ApprovalRequest = {
        id: `appr_local_${this.counter++}`,
        conversationId: conv.id,
        messageId: null,
        agentPrincipalId: this.snapshot.personalAgent.id,
        actionType: "send_message",
        targetSummary: conv.title,
        payload,
        editedPayload: null,
        executionResult: null,
        rationale: `命中拒绝规则「${matched.name}」，协同外发已拦截`,
        status: "rejected",
        matchedRuleId: matched.id,
        decidedAt: now,
        createdAt: now,
      };
      const task: A2aTask = {
        id: taskId,
        initiatorPrincipalId: this.snapshot.personalAgent.id,
        targetAgentId: input.targetAgentId,
        conversationId: conv.id,
        title: `${conv.title} · ${input.instruction.trim().slice(0, 24)}`,
        status: "rejected",
        summary: "命中拒绝委托规则，协同外发已被安全策略拦截。",
        approvalRequestId: approval.id,
        createdAt: now,
        updatedAt: now,
      };
      this.snapshot.approvals = [approval, ...this.snapshot.approvals];
      this.snapshot.activeTasks = [task, ...this.snapshot.activeTasks];
      return {
        task: structuredClone(task),
        approval: structuredClone(approval),
        emittedMessage: null,
        autoApproved: false,
      };
    }

    if (matched) {
      matched.hitCount += 1;
      const sent = this.insertMessageInternal(
        {
          conversationId: conv.id,
          senderPrincipalId: this.snapshot.personalAgent.id,
          text: draftText,
          replyToMessageId: null,
        },
        true,
      );
      const approval: ApprovalRequest = {
        id: `appr_local_${this.counter++}`,
        conversationId: conv.id,
        messageId: null,
        agentPrincipalId: this.snapshot.personalAgent.id,
        actionType: "send_message",
        targetSummary: conv.title,
        payload,
        editedPayload: null,
        executionResult: null,
        rationale: `命中委托规则「${matched.name}」，已自动外发协同消息`,
        status: "executed",
        matchedRuleId: matched.id,
        decidedAt: now,
        createdAt: now,
      };
      const task: A2aTask = {
        id: taskId,
        initiatorPrincipalId: this.snapshot.personalAgent.id,
        targetAgentId: input.targetAgentId,
        conversationId: conv.id,
        title: `${conv.title} · ${input.instruction.trim().slice(0, 24)}`,
        status: "completed",
        summary: "命中委托白名单规则，已自动执行并写入 Outbox。",
        approvalRequestId: approval.id,
        createdAt: now,
        updatedAt: now,
      };
      this.snapshot.approvals = [approval, ...this.snapshot.approvals];
      this.snapshot.activeTasks = [task, ...this.snapshot.activeTasks];
      return {
        task: structuredClone(task),
        approval: structuredClone(approval),
        emittedMessage: sent.message,
        autoApproved: true,
      };
    }

    const apprId = `appr_local_${this.counter++}`;
    const msgId = `msg_card_${this.counter++}`;
    const cardMessage: MessageEnvelope = {
      id: msgId,
      clientMsgId: `cmsg_card_${this.counter++}`,
      conversationId: conv.id,
      senderPrincipalId: this.snapshot.personalAgent.id,
      onBehalfOfHumanId: this.snapshot.currentHuman.id,
      replyToMessageId: null,
      msgType: "approval_card",
      content: {
        approvalId: apprId,
        text: `静使已起草协同回复，等待你的审批确认后发送至「${conv.title}」。`,
      },
      serverSeq: null,
      deliveryState: "delivered",
      createdAt: now,
    };
    const approval: ApprovalRequest = {
      id: apprId,
      conversationId: conv.id,
      messageId: msgId,
      agentPrincipalId: this.snapshot.personalAgent.id,
      actionType: "send_message",
      targetSummary: conv.title,
      payload,
      editedPayload: null,
      executionResult: null,
      rationale: `响应你的协同委派（「${input.instruction.trim()}」），向「${conv.title}」外发前须经审批门禁确认。`,
      status: "pending",
      matchedRuleId: null,
      decidedAt: null,
      createdAt: now,
    };
    const task: A2aTask = {
      id: taskId,
      initiatorPrincipalId: this.snapshot.personalAgent.id,
      targetAgentId: input.targetAgentId,
      conversationId: conv.id,
      title: `${conv.title} · ${input.instruction.trim().slice(0, 24)}`,
      status: "waiting_approval",
      summary: "协同草稿已就绪，等待主人审批确认后发送。",
      approvalRequestId: apprId,
      createdAt: now,
      updatedAt: now,
    };
    this.snapshot.approvals = [approval, ...this.snapshot.approvals];
    this.snapshot.activeTasks = [task, ...this.snapshot.activeTasks];
    const existing = this.snapshot.messagesByConversation[conv.id] ?? [];
    this.snapshot.messagesByConversation[conv.id] = [...existing, cardMessage];
    return {
      task: structuredClone(task),
      approval: structuredClone(approval),
      emittedMessage: null,
      autoApproved: false,
    };
  }
}

const fallbackBackend = new InMemoryWorkbenchBackend();

export async function bootstrapWorkbench(): Promise<WorkbenchSnapshot> {
  if (isTauriRuntime()) {
    return invoke<WorkbenchSnapshot>("workbench_bootstrap");
  }
  return fallbackBackend.bootstrap();
}

export async function sendMessage(input: SendMessageInput): Promise<SendMessageOutput> {
  if (isTauriRuntime()) {
    return invoke<SendMessageOutput>("message_send", { input });
  }
  return fallbackBackend.sendMessage(input);
}

export async function sendAgentChat(input: AgentChatInput): Promise<AgentChatStartOutput> {
  if (isTauriRuntime()) {
    return invoke<AgentChatStartOutput>("agent_chat_send", { input });
  }
  return fallbackBackend.sendAgentChat(input);
}

export async function cancelAgentChat(turnId: string): Promise<boolean> {
  if (isTauriRuntime()) {
    return invoke<boolean>("agent_chat_cancel", { turnId });
  }
  return fallbackBackend.cancelAgentChat(turnId);
}

export async function saveAgentConfig(input: SaveAgentConfigInput): Promise<AgentConfigSummary> {
  if (isTauriRuntime()) {
    return invoke<AgentConfigSummary>("agent_config_save", { input });
  }
  return fallbackBackend.saveAgentConfig(input);
}

export async function setAgentApiKey(input: SetApiKeyInput): Promise<AgentConfigSummary> {
  if (isTauriRuntime()) {
    return invoke<AgentConfigSummary>("agent_api_key_set", { input });
  }
  return fallbackBackend.setApiKey(input);
}

export async function deleteAgentApiKey(input: DeleteApiKeyInput): Promise<AgentConfigSummary> {
  if (isTauriRuntime()) {
    return invoke<AgentConfigSummary>("agent_api_key_delete", { input });
  }
  return fallbackBackend.deleteApiKey(input);
}

export async function saveRelayConfig(input: SaveRelayConfigInput): Promise<RelayConfigSummary> {
  if (isTauriRuntime()) {
    return invoke<RelayConfigSummary>("relay_config_save", { input });
  }
  return fallbackBackend.saveRelayConfig(input);
}

export async function setRelayToken(input: SetRelayTokenInput): Promise<RelayConfigSummary> {
  if (isTauriRuntime()) {
    return invoke<RelayConfigSummary>("relay_token_set", { input });
  }
  return fallbackBackend.setRelayToken(input);
}

export async function deleteRelayToken(): Promise<RelayConfigSummary> {
  if (isTauriRuntime()) {
    return invoke<RelayConfigSummary>("relay_token_delete");
  }
  return fallbackBackend.deleteRelayToken();
}

export async function connectSync(): Promise<SyncStatusSnapshot> {
  if (isTauriRuntime()) {
    return invoke<SyncStatusSnapshot>("sync_connect");
  }
  return fallbackBackend.connectSync();
}

export async function disconnectSync(): Promise<SyncStatusSnapshot> {
  if (isTauriRuntime()) {
    return invoke<SyncStatusSnapshot>("sync_disconnect");
  }
  return fallbackBackend.disconnectSync();
}

export async function triggerSync(): Promise<SyncStatusSnapshot> {
  if (isTauriRuntime()) {
    return invoke<SyncStatusSnapshot>("sync_trigger");
  }
  return fallbackBackend.triggerSync();
}

export async function createConversation(input: CreateConversationInput): Promise<Conversation> {
  if (isTauriRuntime()) {
    return invoke<Conversation>("conversation_create", { input });
  }
  return fallbackBackend.createConversation(input);
}

export async function decideApproval(
  input: ApprovalDecisionInput,
): Promise<ApprovalDecisionOutput> {
  if (isTauriRuntime()) {
    return invoke<ApprovalDecisionOutput>("approval_decide", { input });
  }
  return fallbackBackend.decideApproval(input);
}

export async function toggleDelegationRule(
  input: ToggleDelegationRuleInput,
): Promise<DelegationRule> {
  if (isTauriRuntime()) {
    return invoke<DelegationRule>("delegation_rule_toggle", { input });
  }
  return fallbackBackend.toggleDelegationRule(input);
}

export async function deleteDelegationRule(input: DeleteDelegationRuleInput): Promise<void> {
  if (isTauriRuntime()) {
    return invoke<void>("delegation_rule_delete", { input });
  }
  fallbackBackend.deleteDelegationRule(input);
}

export async function saveMcpServer(input: SaveMcpServerInput): Promise<McpServerSummary> {
  if (isTauriRuntime()) {
    return invoke<McpServerSummary>("mcp_server_save", { input });
  }
  return fallbackBackend.saveMcpServer(input);
}

export async function deleteMcpServer(input: DeleteMcpServerInput): Promise<void> {
  if (isTauriRuntime()) {
    return invoke<void>("mcp_server_delete", { input });
  }
  fallbackBackend.deleteMcpServer(input);
}

export async function setMcpToken(input: SetMcpTokenInput): Promise<McpServerSummary> {
  if (isTauriRuntime()) {
    return invoke<McpServerSummary>("mcp_token_set", { input });
  }
  return fallbackBackend.setMcpToken(input);
}

export async function deleteMcpToken(input: DeleteMcpTokenInput): Promise<McpServerSummary> {
  if (isTauriRuntime()) {
    return invoke<McpServerSummary>("mcp_token_delete", { input });
  }
  return fallbackBackend.deleteMcpToken(input);
}

export async function refreshMcpTools(serverId: string): Promise<McpServerSummary> {
  if (isTauriRuntime()) {
    return invoke<McpServerSummary>("mcp_tools_refresh", { serverId });
  }
  return fallbackBackend.refreshMcpTools(serverId);
}

export async function callMcpTool(input: McpToolCallInput): Promise<ProposalOutcome> {
  if (isTauriRuntime()) {
    return invoke<ProposalOutcome>("mcp_tool_call", { input });
  }
  return fallbackBackend.callMcpTool(input);
}

export async function delegateA2aTask(input: A2aDelegateInput): Promise<A2aDelegateOutput> {
  if (isTauriRuntime()) {
    return invoke<A2aDelegateOutput>("a2a_task_delegate", { input });
  }
  return fallbackBackend.delegateA2aTask(input);
}

export async function subscribeWorkbenchEvents(handlers: {
  onMessageReceived: (message: MessageEnvelope) => void;
  onConversationUpdated: (conversation: Conversation) => void;
  onApprovalUpdated: (approval: ApprovalRequest) => void;
  onAgentStream: (event: AgentStreamEvent) => void;
  onSyncStatus: (status: SyncStatusSnapshot) => void;
  onA2aTaskUpdated?: (task: A2aTask) => void;
  onSyncEvent?: (event: SyncEvent) => void;
}): Promise<() => void> {
  if (!isTauriRuntime()) {
    const unsubStream = fallbackBackend.onStream(handlers.onAgentStream);
    const unsubStatus = fallbackBackend.onSyncStatus(handlers.onSyncStatus);
    return () => {
      unsubStream();
      unsubStatus();
    };
  }

  const unlisteners: UnlistenFn[] = [];
  try {
    unlisteners.push(
      await listen<MessageEnvelope>("zenvio://message/received", (event) => {
        handlers.onMessageReceived(event.payload);
      }),
    );
    unlisteners.push(
      await listen<Conversation>("zenvio://conversation/updated", (event) => {
        handlers.onConversationUpdated(event.payload);
      }),
    );
    unlisteners.push(
      await listen<ApprovalRequest>("zenvio://approval/updated", (event) => {
        handlers.onApprovalUpdated(event.payload);
      }),
    );
    unlisteners.push(
      await listen<AgentStreamEvent>("zenvio://agent/stream", (event) => {
        handlers.onAgentStream(event.payload);
      }),
    );
    unlisteners.push(
      await listen<SyncStatusSnapshot>("zenvio://sync/status", (event) => {
        handlers.onSyncStatus(event.payload);
      }),
    );
    if (handlers.onA2aTaskUpdated) {
      const cb = handlers.onA2aTaskUpdated;
      unlisteners.push(
        await listen<A2aTask>("zenvio://a2a/task", (event) => {
          cb(event.payload);
        }),
      );
    }
    if (handlers.onSyncEvent) {
      const cb = handlers.onSyncEvent;
      unlisteners.push(
        await listen<SyncEvent>("zenvio://sync/event", (event) => {
          cb(event.payload);
        }),
      );
    }
  } catch (err) {
    for (const unlisten of unlisteners) {
      unlisten();
    }
    throw err;
  }

  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}
