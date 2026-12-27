import { useCallback, useEffect, useMemo, useState } from "react";

import { type ActiveStreamState, CenterStream } from "@/components/workbench/CenterStream";
import { LeftSidebar } from "@/components/workbench/LeftSidebar";
import { ModelSettingsDialog } from "@/components/workbench/ModelSettingsDialog";
import { NewConversationDialog } from "@/components/workbench/NewConversationDialog";
import { RightPanel } from "@/components/workbench/RightPanel";
import type {
  A2aTask,
  AgentStreamEvent,
  ApprovalDecisionInput,
  ApprovalRequest,
  Conversation,
  CreateConversationInput,
  DeleteApiKeyInput,
  DeleteMcpServerInput,
  DeleteMcpTokenInput,
  McpServerSummary,
  MessageEnvelope,
  Principal,
  SaveAgentConfigInput,
  SaveMcpServerInput,
  SaveRelayConfigInput,
  SetApiKeyInput,
  SetMcpTokenInput,
  SetRelayTokenInput,
  SyncStatusSnapshot,
  WorkbenchSnapshot,
} from "@/lib/protocol";
import {
  bootstrapWorkbench,
  callMcpTool,
  cancelAgentChat,
  connectSync,
  createConversation,
  decideApproval,
  delegateA2aTask,
  deleteAgentApiKey,
  deleteDelegationRule,
  deleteMcpServer,
  deleteMcpToken,
  deleteRelayToken,
  disconnectSync,
  refreshMcpTools,
  saveAgentConfig,
  saveMcpServer,
  saveRelayConfig,
  sendAgentChat,
  sendMessage,
  setAgentApiKey,
  setMcpToken,
  setRelayToken,
  subscribeWorkbenchEvents,
  toggleDelegationRule,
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

function upsertTask(list: A2aTask[], updated: A2aTask): A2aTask[] {
  const idx = list.findIndex((item) => item.id === updated.id);
  if (idx === -1) {
    return [updated, ...list];
  }
  const next = [...list];
  next[idx] = updated;
  return next;
}

function upsertMcpServer(list: McpServerSummary[], updated: McpServerSummary): McpServerSummary[] {
  const idx = list.findIndex((s) => s.id === updated.id);
  if (idx === -1) {
    return [...list, updated];
  }
  const next = [...list];
  next[idx] = updated;
  return next;
}

export function App() {
  const [snapshot, setSnapshot] = useState<WorkbenchSnapshot | null>(null);
  const [activeConversationId, setActiveConversationId] = useState<string>("");
  const [activeStream, setActiveStream] = useState<ActiveStreamState | null>(null);
  const [settingsTab, setSettingsTab] = useState<"model" | "relay" | "mcp" | null>(null);
  const [newConvOpen, setNewConvOpen] = useState(false);
  const [submittingApprovalIds, setSubmittingApprovalIds] = useState<Set<string>>(() => new Set());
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

        const sub = await subscribeWorkbenchEvents({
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
          onA2aTaskUpdated: (task) => {
            setSnapshot((prev) => {
              if (!prev) return prev;
              return {
                ...prev,
                activeTasks: upsertTask(prev.activeTasks, task),
              };
            });
          },
        });
        // P1-9: under React 19 StrictMode / fast unmount, immediately clean up resolved listeners
        if (!active) {
          sub();
          return;
        }
        unlisten = sub;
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
        // P1-3: agent_dm messages are private local-only and do not enter relay outbox
        setSnapshot((prev) => {
          if (!prev) return prev;
          return {
            ...prev,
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
          outboxPendingCount: output.outboxItem
            ? prev.outboxPendingCount + 1
            : prev.outboxPendingCount,
          messagesByConversation: upsertMessage(prev.messagesByConversation, output.message),
        };
      });
    },
    [snapshot, activeConversation],
  );

  const handleAgentDraftAssist = useCallback(
    async (instruction: string) => {
      if (!snapshot || !activeConversation) return;
      const peerAgent =
        activeConversation.memberIds.find(
          (id) => id.startsWith("agent_") && id !== snapshot.personalAgent.id,
        ) ?? snapshot.personalAgent.id;
      const delegated = await delegateA2aTask({
        targetConversationId: activeConversation.id,
        targetAgentId: peerAgent,
        instruction,
      });
      const fresh = await bootstrapWorkbench();
      setSnapshot((prev) =>
        prev
          ? {
              ...fresh,
              syncStatus: prev.syncStatus,
              activeTasks: upsertTask(fresh.activeTasks, delegated.task),
            }
          : fresh,
      );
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
    setSubmittingApprovalIds((prev) => {
      const next = new Set(prev);
      next.add(input.approvalId);
      return next;
    });
    try {
      const output = await decideApproval(input);
      setSnapshot((prev) => {
        if (!prev) return prev;
        const nextMessages = output.emittedMessage
          ? upsertMessage(prev.messagesByConversation, output.emittedMessage)
          : prev.messagesByConversation;
        const nextRules = output.createdRule
          ? [output.createdRule, ...prev.delegationRules]
          : prev.delegationRules;
        const nextTasks = prev.activeTasks.map((task) =>
          task.approvalRequestId === output.approval.id
            ? {
                ...task,
                status:
                  input.decision === "reject"
                    ? ("rejected" as const)
                    : output.approval.status === "failed"
                      ? ("failed" as const)
                      : ("completed" as const),
              }
            : task,
        );
        return {
          ...prev,
          approvals: upsertApproval(prev.approvals, output.approval),
          delegationRules: nextRules,
          activeTasks: nextTasks,
          messagesByConversation: nextMessages,
          outboxPendingCount:
            output.emittedMessage && output.emittedMessage.deliveryState === "local_pending"
              ? prev.outboxPendingCount + 1
              : prev.outboxPendingCount,
        };
      });
    } finally {
      setSubmittingApprovalIds((prev) => {
        const next = new Set(prev);
        next.delete(input.approvalId);
        return next;
      });
    }
  }, []);

  const handleToggleRule = useCallback(async (ruleId: string, enabled: boolean) => {
    const updated = await toggleDelegationRule({ ruleId, enabled });
    setSnapshot((prev) =>
      prev
        ? {
            ...prev,
            delegationRules: prev.delegationRules.map((r) => (r.id === ruleId ? updated : r)),
          }
        : prev,
    );
  }, []);

  const handleDeleteRule = useCallback(async (ruleId: string) => {
    await deleteDelegationRule({ ruleId });
    setSnapshot((prev) =>
      prev
        ? {
            ...prev,
            delegationRules: prev.delegationRules.filter((r) => r.id !== ruleId),
          }
        : prev,
    );
  }, []);

  const handleSaveMcpServer = useCallback(async (input: SaveMcpServerInput) => {
    const saved = await saveMcpServer(input);
    setSnapshot((prev) =>
      prev ? { ...prev, mcpServers: upsertMcpServer(prev.mcpServers, saved) } : prev,
    );
  }, []);

  const handleDeleteMcpServer = useCallback(async (input: DeleteMcpServerInput) => {
    await deleteMcpServer(input);
    setSnapshot((prev) =>
      prev
        ? {
            ...prev,
            mcpServers: prev.mcpServers.filter((s) => s.id !== input.serverId),
          }
        : prev,
    );
  }, []);

  const handleSetMcpToken = useCallback(async (input: SetMcpTokenInput) => {
    const updated = await setMcpToken(input);
    setSnapshot((prev) =>
      prev ? { ...prev, mcpServers: upsertMcpServer(prev.mcpServers, updated) } : prev,
    );
  }, []);

  const handleDeleteMcpToken = useCallback(async (input: DeleteMcpTokenInput) => {
    const updated = await deleteMcpToken(input);
    setSnapshot((prev) =>
      prev ? { ...prev, mcpServers: upsertMcpServer(prev.mcpServers, updated) } : prev,
    );
  }, []);

  const handleRefreshMcpTools = useCallback(async (serverId: string) => {
    const refreshed = await refreshMcpTools(serverId);
    setSnapshot((prev) =>
      prev ? { ...prev, mcpServers: upsertMcpServer(prev.mcpServers, refreshed) } : prev,
    );
  }, []);

  const handleInvokeMcpTool = useCallback(
    async (serverId: string, toolName: string, args: Record<string, unknown> = {}) => {
      if (!activeConversationId) return;
      const outcome = await callMcpTool({
        serverId,
        toolName,
        arguments: args,
        conversationId: activeConversationId,
      });
      setSnapshot((prev) => {
        if (!prev) return prev;
        const nextMessages = outcome.cardMessage
          ? upsertMessage(prev.messagesByConversation, outcome.cardMessage)
          : prev.messagesByConversation;
        return {
          ...prev,
          approvals: upsertApproval(prev.approvals, outcome.approval),
          messagesByConversation: nextMessages,
        };
      });
    },
    [activeConversationId],
  );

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
          submittingApprovalIds={submittingApprovalIds}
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
          onAgentDraftAssist={handleAgentDraftAssist}
        />
        <RightPanel
          personalAgent={snapshot.personalAgent}
          approvals={snapshot.approvals}
          submittingApprovalIds={submittingApprovalIds}
          delegationRules={snapshot.delegationRules}
          agentConfig={snapshot.agentConfig}
          mcpServers={snapshot.mcpServers}
          activeTasks={snapshot.activeTasks}
          agentCards={snapshot.agentCards}
          onDecideApproval={handleDecideApproval}
          onToggleRule={handleToggleRule}
          onDeleteRule={handleDeleteRule}
          onRefreshMcpTools={handleRefreshMcpTools}
          onInvokeMcpTool={handleInvokeMcpTool}
          onOpenSettings={(tab = "model") => setSettingsTab(tab)}
        />
      </div>

      {settingsTab && (
        <ModelSettingsDialog
          key={settingsTab}
          open
          initialTab={settingsTab}
          config={snapshot.agentConfig}
          relayConfig={snapshot.relayConfig}
          syncStatus={snapshot.syncStatus}
          mcpServers={snapshot.mcpServers}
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
          onSaveMcpServer={handleSaveMcpServer}
          onDeleteMcpServer={handleDeleteMcpServer}
          onSetMcpToken={handleSetMcpToken}
          onDeleteMcpToken={handleDeleteMcpToken}
          onRefreshMcpTools={handleRefreshMcpTools}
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
