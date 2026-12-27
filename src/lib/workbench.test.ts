import { describe, expect, it } from "vite-plus/test";

import { InMemoryWorkbenchBackend } from "./tauri";

describe("InMemoryWorkbenchBackend (Tauri IPC fallback)", () => {
  it("bootstraps dual-entity workspace, conversations, approvals, and keyring ref", () => {
    const backend = new InMemoryWorkbenchBackend();
    const snapshot = backend.bootstrap();

    expect(snapshot.currentHuman.kind).toBe("human");
    expect(snapshot.personalAgent.kind).toBe("personal_agent");
    expect(snapshot.personalAgent.ownerHumanId).toBe(snapshot.currentHuman.id);
    expect(snapshot.conversations).toHaveLength(3);
    expect(snapshot.approvals.filter((a) => a.status === "pending")).toHaveLength(2);
    expect(snapshot.agentConfig?.apiKeyRef).toBe("zenvio:keyring:llm:default");
  });

  it("enqueues local message into outbox atomically", () => {
    const backend = new InMemoryWorkbenchBackend();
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
    const backend = new InMemoryWorkbenchBackend();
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
});
