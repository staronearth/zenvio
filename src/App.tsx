import { useCallback, useEffect, useMemo, useState } from "react";

import { CenterStream } from "@/components/workbench/CenterStream";
import { LeftSidebar } from "@/components/workbench/LeftSidebar";
import { RightPanel } from "@/components/workbench/RightPanel";
import type {
  ApprovalDecisionInput,
  ApprovalRequest,
  MessageEnvelope,
  Principal,
  WorkbenchSnapshot,
} from "@/lib/protocol";
import {
  bootstrapWorkbench,
  decideApproval,
  sendMessage,
  subscribeWorkbenchEvents,
} from "@/lib/tauri";

function appendUniqueMessage(
  map: Record<string, MessageEnvelope[]>,
  incoming: MessageEnvelope,
): Record<string, MessageEnvelope[]> {
  const existing = map[incoming.conversationId] ?? [];
  if (existing.some((m) => m.id === incoming.id)) {
    return map;
  }
  return {
    ...map,
    [incoming.conversationId]: [...existing, incoming],
  };
}

function upsertApproval(list: ApprovalRequest[], updated: ApprovalRequest): ApprovalRequest[] {
  const idx = list.findIndex((item) => item.id === updated.id);
  if (idx === -1) {
    return [updated, ...list];
  }
  const next = [...list];
  next[idx] = updated;
  return next;
}

export function App() {
  const [snapshot, setSnapshot] = useState<WorkbenchSnapshot | null>(null);
  const [activeConversationId, setActiveConversationId] = useState<string>("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;

    void (async () => {
      try {
        const data = await bootstrapWorkbench();
        if (!active) return;
        setSnapshot(data);
        setActiveConversationId((prev) => prev || data.conversations[0]?.id || "");

        unlisten = await subscribeWorkbenchEvents({
          onMessageReceived: (message) => {
            setSnapshot((prev) => {
              if (!prev) return prev;
              return {
                ...prev,
                messagesByConversation: appendUniqueMessage(prev.messagesByConversation, message),
              };
            });
          },
          onApprovalUpdated: (approval) => {
            setSnapshot((prev) => {
              if (!prev) return prev;
              return {
                ...prev,
                approvals: upsertApproval(prev.approvals, approval),
              };
            });
          },
        });
      } catch (err) {
        if (!active) return;
        setError(err instanceof Error ? err.message : String(err));
      }
    })();

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const principalsById = useMemo(() => {
    if (!snapshot) return {};
    return snapshot.principals.reduce<Record<string, Principal>>((acc, item) => {
      acc[item.id] = item;
      return acc;
    }, {});
  }, [snapshot]);

  const approvalsById = useMemo(() => {
    if (!snapshot) return {};
    return snapshot.approvals.reduce<Record<string, ApprovalRequest>>((acc, item) => {
      acc[item.id] = item;
      return acc;
    }, {});
  }, [snapshot]);

  const activeConversation = useMemo(
    () => snapshot?.conversations.find((c) => c.id === activeConversationId),
    [snapshot, activeConversationId],
  );

  const handleSendMessage = useCallback(
    async (text: string) => {
      if (!snapshot || !activeConversationId) return;
      const output = await sendMessage({
        conversationId: activeConversationId,
        senderPrincipalId: snapshot.currentHuman.id,
        text,
        replyToMessageId: null,
      });

      setSnapshot((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          outboxPendingCount: prev.outboxPendingCount + 1,
          messagesByConversation: appendUniqueMessage(prev.messagesByConversation, output.message),
        };
      });
    },
    [snapshot, activeConversationId],
  );

  const handleDecideApproval = useCallback(async (input: ApprovalDecisionInput) => {
    const output = await decideApproval(input);
    setSnapshot((prev) => {
      if (!prev) return prev;
      const nextMessages = output.emittedMessage
        ? appendUniqueMessage(prev.messagesByConversation, output.emittedMessage)
        : prev.messagesByConversation;
      const nextRules = output.createdRule
        ? [output.createdRule, ...prev.delegationRules]
        : prev.delegationRules;
      return {
        ...prev,
        approvals: upsertApproval(prev.approvals, output.approval),
        delegationRules: nextRules,
        messagesByConversation: nextMessages,
        outboxPendingCount: output.emittedMessage
          ? prev.outboxPendingCount + 1
          : prev.outboxPendingCount,
      };
    });
  }, []);

  if (error) {
    return (
      <div className="flex h-screen items-center justify-center bg-background p-6 text-xs text-destructive">
        工作台初始化失败：{error}
      </div>
    );
  }

  if (!snapshot) {
    return (
      <div className="flex h-screen items-center justify-center bg-background text-xs text-muted-foreground">
        正在加载 Zenvio 静使工作台...
      </div>
    );
  }

  return (
    <div className="grid h-screen w-screen overflow-hidden grid-cols-[264px_minmax(0,1fr)_336px] bg-background text-foreground">
      <LeftSidebar
        workspaceName={snapshot.workspaceName}
        currentHuman={snapshot.currentHuman}
        personalAgent={snapshot.personalAgent}
        conversations={snapshot.conversations}
        messagesByConversation={snapshot.messagesByConversation}
        principals={snapshot.principals}
        approvals={snapshot.approvals}
        activeConversationId={activeConversationId}
        onSelectConversation={setActiveConversationId}
      />
      <CenterStream
        conversation={activeConversation}
        messages={snapshot.messagesByConversation[activeConversationId] ?? []}
        principalsById={principalsById}
        approvalsById={approvalsById}
        currentHuman={snapshot.currentHuman}
        syncCursor={snapshot.syncCursor}
        outboxPendingCount={snapshot.outboxPendingCount}
        onSendMessage={handleSendMessage}
        onDecideApproval={handleDecideApproval}
      />
      <RightPanel
        personalAgent={snapshot.personalAgent}
        approvals={snapshot.approvals}
        delegationRules={snapshot.delegationRules}
        agentConfig={snapshot.agentConfig}
        mcpServers={snapshot.mcpServers}
        activeTasks={snapshot.activeTasks}
        onDecideApproval={handleDecideApproval}
      />
    </div>
  );
}

export default App;
