import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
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
  MessageEnvelope,
  OutboxItem,
  RelayConfigSummary,
  SaveAgentConfigInput,
  SaveRelayConfigInput,
  SendMessageInput,
  SendMessageOutput,
  SetApiKeyInput,
  SetRelayTokenInput,
  SyncEvent,
  SyncStatusSnapshot,
  WorkbenchSnapshot,
} from "./protocol";

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" && ("__TAURI_INTERNALS__" in window || "__TAURI__" in window)
  );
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
          server: "enterprise-docs-mcp",
          tool: "docs.create_note",
          arguments: {
            space: "Zenvio-RND",
            title: "M1 架构与审批流评审议程",
            visibility: "team",
          },
        },
        editedPayload: null,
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
        commandOrUrl: "npx -y @zenvio/mcp-calendar",
        defaultToolPolicy: "read_only_auto",
        enabled: true,
        status: "configured",
      },
      {
        id: "mcp_docs",
        name: "enterprise-docs-mcp",
        transport: "http",
        commandOrUrl: "https://mcp.internal.zenvio.local/docs",
        defaultToolPolicy: "require_approval",
        enabled: true,
        status: "configured",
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
        title: "与 静使 · 陈序 协调周三 M1 评审议程",
        status: "waiting_approval",
        approvalRequestId: "appr_seed_send_recap",
        createdAt: "2026-12-27T09:20:00Z",
        updatedAt: t3,
      },
      {
        id: "a2a_digest_daily",
        initiatorPrincipalId: "agent_lin",
        targetAgentId: "agent_shen",
        title: "汇总跨群未读上下文并静默归档",
        status: "working",
        approvalRequestId: null,
        createdAt: "2026-12-27T09:05:00Z",
        updatedAt: t1,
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
    const trimmed = input.text.trim();
    if (!trimmed) {
      throw new Error("message text cannot be empty");
    }

    const now = new Date().toISOString();
    const seqId = this.counter++;
    const msgId = `msg_local_${seqId}`;
    const clientMsgId = `cmsg_local_${seqId}`;
    const sender = this.snapshot.principals.find((p) => p.id === input.senderPrincipalId);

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
      deliveryState: "local_pending",
      createdAt: now,
    };

    const outboxItem: OutboxItem = {
      id: `out_local_${seqId}`,
      clientMsgId,
      conversationId: input.conversationId,
      payload: {
        messageId: msgId,
        clientMsgId,
        conversationId: input.conversationId,
        senderPrincipalId: input.senderPrincipalId,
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
    this.snapshot.outboxPendingCount += 1;

    const conv = this.snapshot.conversations.find((c) => c.id === input.conversationId);
    if (conv) {
      conv.lastMessageId = msgId;
      conv.lastActivityAt = now;
    }

    return {
      message: structuredClone(message),
      outboxItem: structuredClone(outboxItem),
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

    const now = new Date().toISOString();
    const statusMap = {
      approve: "approved",
      edit_and_send: "edited_approved",
      reject: "rejected",
    } as const;

    existing.status = statusMap[input.decision];
    existing.decidedAt = now;
    existing.editedPayload =
      input.decision === "edit_and_send" ? structuredClone(input.editedPayload) : null;

    let createdRule: DelegationRule | null = null;
    if (input.rememberRule && input.decision !== "reject") {
      const ruleId = `rule_local_${this.counter++}`;
      createdRule = {
        id: ruleId,
        ownerHumanId: this.snapshot.currentHuman.id,
        name: input.ruleName?.trim() || `允许自动执行：${existing.targetSummary}`,
        actionType: existing.actionType,
        scope: {
          targetSummary: existing.targetSummary,
          actionType: existing.actionType,
        },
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
    if (
      (input.decision === "approve" || input.decision === "edit_and_send") &&
      existing.actionType === "send_message"
    ) {
      const effectivePayload = existing.editedPayload ?? existing.payload;
      const targetConv =
        typeof effectivePayload.targetConversationId === "string"
          ? effectivePayload.targetConversationId
          : existing.conversationId;
      const text = typeof effectivePayload.text === "string" ? effectivePayload.text.trim() : "";

      if (text) {
        const sent = this.sendMessage({
          conversationId: targetConv,
          senderPrincipalId: existing.agentPrincipalId,
          text,
          replyToMessageId: null,
        });
        emittedMessage = sent.message;
      }
    }

    return {
      approval: structuredClone(existing),
      createdRule: createdRule ? structuredClone(createdRule) : null,
      emittedMessage: emittedMessage ? structuredClone(emittedMessage) : null,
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

export async function subscribeWorkbenchEvents(handlers: {
  onMessageReceived: (message: MessageEnvelope) => void;
  onConversationUpdated: (conversation: Conversation) => void;
  onApprovalUpdated: (approval: ApprovalRequest) => void;
  onAgentStream: (event: AgentStreamEvent) => void;
  onSyncStatus: (status: SyncStatusSnapshot) => void;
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
  if (handlers.onSyncEvent) {
    const cb = handlers.onSyncEvent;
    unlisteners.push(
      await listen<SyncEvent>("zenvio://sync/event", (event) => {
        cb(event.payload);
      }),
    );
  }

  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}
