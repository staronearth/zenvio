import { useCallback, useEffect, useMemo, useState } from "react";

import { type ActiveStreamState, CenterStream } from "@/components/workbench/CenterStream";
import { LeftSidebar } from "@/components/workbench/LeftSidebar";
import { ModelSettingsDialog } from "@/components/workbench/ModelSettingsDialog";
import { NewConversationDialog } from "@/components/workbench/NewConversationDialog";
import { RightPanel } from "@/components/workbench/RightPanel";
import type {
  AgentStreamEvent,
  ApprovalDecisionInput,
  ApprovalRequest,
  Conversation,
  CreateConversationInput,
  DeleteApiKeyInput,
  MessageEnvelope,
  Principal,
  SaveAgentConfigInput,
  SaveRelayConfigInput,
  SetApiKeyInput,
  SetRelayTokenInput,
  SyncStatusSnapshot,
  WorkbenchSnapshot,
} from "@/lib/protocol";
import {
  bootstrapWorkbench,
  cancelAgentChat,
  connectSync,
  createConversation,
  decideApproval,
  deleteAgentApiKey,
  deleteRelayToken,
  disconnectSync,
  saveAgentConfig,
  saveRelayConfig,
  sendAgentChat,
  sendMessage,
  setAgentApiKey,
  setRelayToken,
  subscribeWorkbenchEvents,
  triggerSync,
} from "@/lib/tauri";

function upsertMessage(
  map: Record<string, MessageEnvelope[]>,
  incoming: MessageEnvelope,
): Record<string, MessageEnvelope[]> {
  const existing = map[incoming.conversationId] ?? [];
  const idx = existing.findIndex(
    (m) => m.id === incoming.id || m.clientMsgId === incoming.clientMsgId,
  );
  if (idx !== -1) {
    const next = [...existing];
    next[idx] = incoming;
    return { ...map, [incoming.conversationId]: next };
  }
  return {
    ...map,
    [incoming.conversationId]: [...existing, incoming],
  };
}

function upsertConversation(list: Conversation[], incoming: Conversation): Conversation[] {
  const idx = list.findIndex((c) => c.id === incoming.id);
  if (idx !== -1) {
    const next = [...list];
    next[idx] = incoming;
    return next;
  }
  const pinned = list.filter((c) => c.kind === "agent_dm");
  const rest = list.filter((c) => c.kind !== "agent_dm");
  return [...pinned, incoming, ...rest];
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
  const [activeStream, setActiveStream] = useState<ActiveStreamState | null>(null);
  const [settingsTab, setSettingsTab] = useState<"model" | "relay" | null>(null);
  const [newConvOpen, setNewConvOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleAgentStreamEvent = useCallback((event: AgentStreamEvent) => {
    switch (event.kind) {
      case "started":
        setActiveStream({
          turnId: event.turnId,
          conversationId: event.conversationId,
          content: "",
          status: "streaming",
        });
        break;
      case "delta":
        setActiveStream((prev) => {
          const base =
            prev && prev.turnId === event.turnId && prev.status === "streaming" ? prev.content : "";
          return {
            turnId: event.turnId,
            conversationId: event.conversationId,
            content: base + (event.delta ?? ""),
            status: "streaming",
          };
        });
        break;
      case "completed":
        if (event.message) {
          const completedMessage = event.message;
          setSnapshot((prev) => {
            if (!prev) return prev;
            return {
              ...prev,
              messagesByConversation: upsertMessage(prev.messagesByConversation, completedMessage),
            };
          });
        }
        setActiveStream((prev) => (prev?.turnId === event.turnId ? null : prev));
        break;
      case "error":
        setActiveStream({
          turnId: event.turnId,
          conversationId: event.conversationId,
          content: "",
          status: "error",
          error: event.error ?? "模型生成失败",
          errorCode: event.errorCode,
        });
        break;
    }
  }, []);

  const applySyncStatus = useCallback((status: SyncStatusSnapshot) => {
    setSnapshot((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        syncStatus: status,
        outboxPendingCount: status.outboxPendingCount,
        syncCursor: {
          ...prev.syncCursor,
          lastSeq: Math.max(prev.syncCursor.lastSeq, status.lastSeq),
        },
      };
    });
  }, []);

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
                messagesByConversation: upsertMessage(prev.messagesByConversation, message),
              };
            });
          },
          onConversationUpdated: (conversation) => {
            setSnapshot((prev) => {
              if (!prev) return prev;
              return {
                ...prev,
                conversations: upsertConversation(prev.conversations, conversation),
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
          onAgentStream: handleAgentStreamEvent,
          onSyncStatus: applySyncStatus,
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
  }, [handleAgentStreamEvent, applySyncStatus]);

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
      if (!snapshot || !activeConversation) return;

      if (activeConversation.kind === "agent_dm") {
        setActiveStream(null);
        const started = await sendAgentChat({
          conversationId: activeConversation.id,
          text,
        });
        setSnapshot((prev) => {
          if (!prev) return prev;
          return {
            ...prev,
            outboxPendingCount: prev.outboxPendingCount + 1,
            messagesByConversation: upsertMessage(prev.messagesByConversation, started.userMessage),
          };
        });
        return;
      }

      const output = await sendMessage({
        conversationId: activeConversation.id,
        senderPrincipalId: snapshot.currentHuman.id,
        text,
        replyToMessageId: null,
      });

      setSnapshot((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          outboxPendingCount: prev.outboxPendingCount + 1,
          messagesByConversation: upsertMessage(prev.messagesByConversation, output.message),
        };
      });
    },
    [snapshot, activeConversation],
  );

  const handleCreateConversation = useCallback(async (input: CreateConversationInput) => {
    const conv = await createConversation(input);
    setSnapshot((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        conversations: upsertConversation(prev.conversations, conv),
        messagesByConversation: {
          ...prev.messagesByConversation,
          [conv.id]: prev.messagesByConversation[conv.id] ?? [],
        },
      };
    });
    setActiveConversationId(conv.id);
  }, []);

  const handleCancelStream = useCallback(async (turnId: string) => {
    await cancelAgentChat(turnId);
  }, []);

  const handleSaveConfig = useCallback(async (input: SaveAgentConfigInput) => {
    const updated = await saveAgentConfig(input);
    setSnapshot((prev) => (prev ? { ...prev, agentConfig: updated } : prev));
  }, []);

  const handleSetApiKey = useCallback(async (input: SetApiKeyInput) => {
    const updated = await setAgentApiKey(input);
    setSnapshot((prev) => (prev ? { ...prev, agentConfig: updated } : prev));
  }, []);

  const handleDeleteApiKey = useCallback(async (input: DeleteApiKeyInput) => {
    const updated = await deleteAgentApiKey(input);
    setSnapshot((prev) => (prev ? { ...prev, agentConfig: updated } : prev));
  }, []);

  const handleSaveRelayConfig = useCallback(async (input: SaveRelayConfigInput) => {
    const updated = await saveRelayConfig(input);
    setSnapshot((prev) => (prev ? { ...prev, relayConfig: updated } : prev));
  }, []);

  const handleSetRelayToken = useCallback(async (input: SetRelayTokenInput) => {
    const updated = await setRelayToken(input);
    setSnapshot((prev) => (prev ? { ...prev, relayConfig: updated } : prev));
  }, []);

  const handleDeleteRelayToken = useCallback(async () => {
    const updated = await deleteRelayToken();
    setSnapshot((prev) => (prev ? { ...prev, relayConfig: updated } : prev));
  }, []);

  const handleConnectSync = useCallback(async () => {
    const status = await connectSync();
    applySyncStatus(status);
  }, [applySyncStatus]);

  const handleDisconnectSync = useCallback(async () => {
    const status = await disconnectSync();
    applySyncStatus(status);
  }, [applySyncStatus]);

  const handleTriggerSync = useCallback(async () => {
    const status = await triggerSync();
    applySyncStatus(status);
    // Refresh snapshot messages in non-Tauri mode so deliveryState reflects synced status
    const fresh = await bootstrapWorkbench();
    setSnapshot((prev) =>
      prev
        ? {
            ...fresh,
            syncStatus: status,
          }
        : fresh,
    );
  }, [applySyncStatus]);

  const handleDecideApproval = useCallback(async (input: ApprovalDecisionInput) => {
    const output = await decideApproval(input);
    setSnapshot((prev) => {
      if (!prev) return prev;
      const nextMessages = output.emittedMessage
        ? upsertMessage(prev.messagesByConversation, output.emittedMessage)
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
    <>
      <div className="grid h-screen w-screen overflow-hidden grid-cols-[264px_minmax(0,1fr)_336px] bg-background text-foreground">
        <LeftSidebar
          workspaceName={snapshot.workspaceName}
          currentHuman={snapshot.currentHuman}
          personalAgent={snapshot.personalAgent}
          conversations={snapshot.conversations}
          messagesByConversation={snapshot.messagesByConversation}
          principals={snapshot.principals}
          approvals={snapshot.approvals}
          syncStatus={snapshot.syncStatus}
          activeConversationId={activeConversationId}
          onSelectConversation={setActiveConversationId}
          onOpenNewConversation={() => setNewConvOpen(true)}
          onOpenSettings={(tab = "model") => setSettingsTab(tab)}
        />
        <CenterStream
          conversation={activeConversation}
          messages={snapshot.messagesByConversation[activeConversationId] ?? []}
          principalsById={principalsById}
          approvalsById={approvalsById}
          currentHuman={snapshot.currentHuman}
          personalAgent={snapshot.personalAgent}
          hasApiKey={Boolean(snapshot.agentConfig?.hasApiKey)}
          syncCursor={snapshot.syncCursor}
          syncStatus={snapshot.syncStatus}
          outboxPendingCount={snapshot.outboxPendingCount}
          activeStream={activeStream}
          onSendMessage={handleSendMessage}
          onCancelStream={handleCancelStream}
          onDismissStreamError={() => setActiveStream(null)}
          onOpenSettings={(tab = "model") => setSettingsTab(tab)}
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
          onOpenSettings={() => setSettingsTab("model")}
        />
      </div>

      {settingsTab && (
        <ModelSettingsDialog
          key={`${settingsTab}-${snapshot.agentConfig?.updatedAt ?? "m"}-${snapshot.relayConfig.updatedAt}`}
          open
          initialTab={settingsTab}
          config={snapshot.agentConfig}
          relayConfig={snapshot.relayConfig}
          syncStatus={snapshot.syncStatus}
          principalId={snapshot.personalAgent.id}
          onClose={() => setSettingsTab(null)}
          onSaveConfig={handleSaveConfig}
          onSetApiKey={handleSetApiKey}
          onDeleteApiKey={handleDeleteApiKey}
          onSaveRelayConfig={handleSaveRelayConfig}
          onSetRelayToken={handleSetRelayToken}
          onDeleteRelayToken={handleDeleteRelayToken}
          onConnectSync={handleConnectSync}
          onDisconnectSync={handleDisconnectSync}
          onTriggerSync={handleTriggerSync}
        />
      )}

      {newConvOpen && (
        <NewConversationDialog
          open
          currentHuman={snapshot.currentHuman}
          personalAgent={snapshot.personalAgent}
          principals={snapshot.principals}
          onClose={() => setNewConvOpen(false)}
          onCreate={handleCreateConversation}
        />
      )}
    </>
  );
}

export default App;
