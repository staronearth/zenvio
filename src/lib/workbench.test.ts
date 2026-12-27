import { describe, expect, it } from "vite-plus/test";

import type { AgentStreamEvent } from "./protocol";
import { InMemoryWorkbenchBackend } from "./tauri";

describe("InMemoryWorkbenchBackend (Tauri IPC fallback)", () => {
  it("bootstraps dual-entity workspace, conversations, approvals, and keyring ref", () => {
    const backend = new InMemoryWorkbenchBackend(undefined, { streamDelayMs: 0 });
    const snapshot = backend.bootstrap();

    expect(snapshot.currentHuman.kind).toBe("human");
    expect(snapshot.personalAgent.kind).toBe("personal_agent");
    expect(snapshot.personalAgent.ownerHumanId).toBe(snapshot.currentHuman.id);
    expect(snapshot.conversations).toHaveLength(3);
    expect(snapshot.approvals.filter((a) => a.status === "pending")).toHaveLength(2);
    expect(snapshot.agentConfig?.apiKeyRef).toBe("zenvio:keyring:llm:default");
    expect(snapshot.agentConfig?.hasApiKey).toBe(false);
  });

  it("enqueues local message into outbox atomically", () => {
    const backend = new InMemoryWorkbenchBackend(undefined, { streamDelayMs: 0 });
    const out = backend.sendMessage({
      conversationId: "conv_agent_dm",
      senderPrincipalId: "human_lin",
      text: "请帮我汇总今天的架构评审结论",
      replyToMessageId: null,
    });

    expect(out.message.deliveryState).toBe("local_pending");
    expect(out.outboxItem.status).toBe("queued");
    expect(out.outboxItem.clientMsgId).toBe(out.message.clientMsgId);

    const refreshed = backend.bootstrap();
    expect(refreshed.outboxPendingCount).toBe(1);
    expect(
      refreshed.messagesByConversation.conv_agent_dm?.some((m) => m.id === out.message.id),
    ).toBe(true);
  });

  it("handles edit_and_send with rememberRule and emits outbound message", () => {
    const backend = new InMemoryWorkbenchBackend(undefined, { streamDelayMs: 0 });
    const decision = backend.decideApproval({
      approvalId: "appr_seed_send_recap",
      decision: "edit_and_send",
      editedPayload: {
        targetConversationId: "conv_group_rnd",
        text: "周三 15:00 评审 M1，议程已更新。",
      },
      rememberRule: true,
      ruleName: "自动放行研发群同步",
    });

    expect(decision.approval.status).toBe("edited_approved");
    expect(decision.createdRule?.name).toBe("自动放行研发群同步");
    expect(decision.emittedMessage?.conversationId).toBe("conv_group_rnd");
    expect(decision.emittedMessage?.content.text).toBe("周三 15:00 评审 M1，议程已更新。");

    const rejected = backend.decideApproval({
      approvalId: "appr_seed_mcp_doc",
      decision: "reject",
      editedPayload: null,
      rememberRule: false,
      ruleName: null,
    });
    expect(rejected.approval.status).toBe("rejected");
    expect(rejected.createdRule).toBeNull();
    expect(rejected.emittedMessage).toBeNull();
  });

  it("saves model config and isolates API key without leaking raw secret into snapshot", () => {
    const backend = new InMemoryWorkbenchBackend(undefined, { streamDelayMs: 0 });
    const secret = "sk-ant-never-leak-into-snapshot";

    const updatedConfig = backend.saveAgentConfig({
      principalId: "agent_lin",
      providerKind: "anthropic",
      baseUrl: "https://api.anthropic.com",
      modelName: "claude-sonnet-4-20250514",
      systemPrompt: "安静、简洁地协助主人处理协作消息",
      temperature: 0.4,
    });
    expect(updatedConfig.providerKind).toBe("anthropic");
    expect(updatedConfig.hasApiKey).toBe(false);

    const withKey = backend.setApiKey({ principalId: "agent_lin", apiKey: secret });
    expect(withKey.hasApiKey).toBe(true);

    // Ensure raw secret never appears anywhere in serialized WorkbenchSnapshot
    const snapshotJson = JSON.stringify(backend.bootstrap());
    expect(snapshotJson).not.toContain(secret);

    const cleared = backend.deleteApiKey({ principalId: "agent_lin" });
    expect(cleared.hasApiKey).toBe(false);
  });

  it("streams personal agent reply when key is set and emits missing_api_key when unset", async () => {
    const backend = new InMemoryWorkbenchBackend(undefined, { streamDelayMs: 0 });
    const missingEvents: AgentStreamEvent[] = [];

    const unsub1 = backend.onStream((ev) => missingEvents.push(ev));
    backend.sendAgentChat({ conversationId: "conv_agent_dm", text: "你好" });
    await new Promise((resolve) => setTimeout(resolve, 10));
    unsub1();

    expect(missingEvents).toHaveLength(1);
    expect(missingEvents[0]?.kind).toBe("error");
    expect(missingEvents[0]?.errorCode).toBe("missing_api_key");

    // Configure key and stream a full turn
    backend.setApiKey({ principalId: "agent_lin", apiKey: "sk-preview-valid" });
    const streamEvents: AgentStreamEvent[] = [];
    const completedPromise = new Promise<void>((resolve) => {
      const unsub = backend.onStream((ev) => {
        streamEvents.push(ev);
        if (ev.kind === "completed") {
          unsub();
          resolve();
        }
      });
    });

    const started = backend.sendAgentChat({
      conversationId: "conv_agent_dm",
      text: "请整理周三评审议程",
    });
    expect(started.userMessage.content.text).toBe("请整理周三评审议程");
    await completedPromise;

    expect(streamEvents[0]?.kind).toBe("started");
    const deltas = streamEvents.filter((e) => e.kind === "delta").map((e) => e.delta ?? "");
    expect(deltas.length).toBeGreaterThanOrEqual(2);
    const completed = streamEvents[streamEvents.length - 1];
    expect(completed?.kind).toBe("completed");
    expect(completed?.message?.senderPrincipalId).toBe("agent_lin");
    expect(completed?.message?.content.text).toBe(deltas.join(""));
  });

  it("creates direct and multi-agent group conversations cleanly", () => {
    const backend = new InMemoryWorkbenchBackend(undefined, { streamDelayMs: 0 });

    const group = backend.createConversation({
      kind: "group",
      title: "发布协同群",
      createdBy: "human_lin",
      memberIds: ["human_lin", "agent_lin", "human_chen", "agent_chen"],
    });
    expect(group.kind).toBe("group");
    expect(group.memberIds).toEqual(["human_lin", "agent_lin", "human_chen", "agent_chen"]);

    const dm = backend.createConversation({
      kind: "human_dm",
      title: "沈微",
      createdBy: "human_lin",
      memberIds: ["human_shen"],
    });
    expect(dm.memberIds).toEqual(["human_lin", "human_shen"]);
    expect(backend.bootstrap().conversations.some((c) => c.id === group.id)).toBe(true);
    expect(backend.bootstrap().conversations.some((c) => c.id === dm.id)).toBe(true);
  });

  it("manages relay settings, isolates workspace token, and flushes outbox on connect/sync", () => {
    const backend = new InMemoryWorkbenchBackend(undefined, { streamDelayMs: 0 });
    const secretToken = "zenvio-relay-token-never-in-snapshot";

    expect(() => backend.connectSync()).toThrow();
    expect(backend.bootstrap().syncStatus.state).toBe("auth_failed");

    const savedCfg = backend.saveRelayConfig({
      serverUrl: "http://127.0.0.1:8787/",
      autoConnect: true,
    });
    expect(savedCfg.serverUrl).toBe("http://127.0.0.1:8787");
    expect(savedCfg.autoConnect).toBe(true);

    const withToken = backend.setRelayToken({ token: secretToken });
    expect(withToken.hasToken).toBe(true);
    expect(JSON.stringify(backend.bootstrap())).not.toContain(secretToken);

    // Queue offline message then connect + sync
    const sent = backend.sendMessage({
      conversationId: "conv_group_rnd",
      senderPrincipalId: "human_lin",
      text: "离线待同步消息",
      replyToMessageId: null,
    });
    expect(sent.message.deliveryState).toBe("local_pending");
    expect(backend.bootstrap().outboxPendingCount).toBe(1);

    const connectedStatus = backend.connectSync();
    expect(connectedStatus.state).toBe("connected");
    expect(connectedStatus.outboxPendingCount).toBe(0);
    expect(connectedStatus.lastSeq).toBeGreaterThanOrEqual(1);

    const updatedMsg = backend
      .bootstrap()
      .messagesByConversation.conv_group_rnd?.find((m) => m.id === sent.message.id);
    expect(updatedMsg?.deliveryState).toBe("sent");

    const disconnected = backend.disconnectSync();
    expect(disconnected.state).toBe("offline");

    const cleared = backend.deleteRelayToken();
    expect(cleared.hasToken).toBe(false);
  });
});
