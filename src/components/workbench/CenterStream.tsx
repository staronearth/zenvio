import { Bot, Clock, Database, SendHorizontal, Sparkles, User, Users } from "lucide-react";
import { type KeyboardEvent, useState } from "react";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";
import { Textarea } from "@/components/ui/textarea";
import type {
  ApprovalDecisionInput,
  ApprovalRequest,
  Conversation,
  MessageEnvelope,
  Principal,
  SyncCursor,
} from "@/lib/protocol";
import { cn } from "@/lib/utils";
import { ApprovalCard } from "./ApprovalCard";

interface CenterStreamProps {
  conversation: Conversation | undefined;
  messages: MessageEnvelope[];
  principalsById: Record<string, Principal>;
  approvalsById: Record<string, ApprovalRequest>;
  currentHuman: Principal;
  syncCursor: SyncCursor;
  outboxPendingCount: number;
  onSendMessage: (text: string) => Promise<void>;
  onDecideApproval: (input: ApprovalDecisionInput) => Promise<void>;
}

function formatTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function CenterStream({
  conversation,
  messages,
  principalsById,
  approvalsById,
  currentHuman,
  syncCursor,
  outboxPendingCount,
  onSendMessage,
  onDecideApproval,
}: CenterStreamProps) {
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);

  const handleSubmit = async () => {
    const trimmed = draft.trim();
    if (!trimmed || !conversation || sending) return;
    setSending(true);
    try {
      await onSendMessage(trimmed);
      setDraft("");
    } finally {
      setSending(false);
    }
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      void handleSubmit();
    }
  };

  if (!conversation) {
    return (
      <main className="flex h-full items-center justify-center bg-background text-xs text-muted-foreground">
        请选择一个会话开始协作
      </main>
    );
  }

  const members = conversation.memberIds
    .map((id) => principalsById[id])
    .filter((p): p is Principal => Boolean(p));
  const humanCount = members.filter((m) => m.kind === "human").length;
  const agentCount = members.filter((m) => m.kind === "personal_agent").length;

  return (
    <main className="flex h-full min-w-0 flex-col bg-background">
      {/* Active Conversation Header */}
      <header className="flex items-center justify-between gap-3 border-b border-border bg-card/60 px-5 py-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <h2 className="truncate text-sm font-semibold tracking-tight text-foreground">
              {conversation.title}
            </h2>
            <Badge variant={conversation.kind === "agent_dm" ? "agent" : "outline"}>
              {conversation.kind === "agent_dm"
                ? "专属静使"
                : conversation.kind === "group"
                  ? "多 Agent 协同群"
                  : "直连私聊"}
            </Badge>
          </div>
          <div className="mt-1 flex items-center gap-2 text-[11px] text-muted-foreground">
            <span className="inline-flex items-center gap-1">
              <Users className="size-3" />
              {humanCount} 位成员 · {agentCount} 位静使
            </span>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2 text-[11px] text-muted-foreground">
          <span className="inline-flex items-center gap-1 rounded-full border border-border bg-card px-2.5 py-0.5">
            <Database className="size-3 text-slate-500" />
            seq #{syncCursor.lastSeq}
          </span>
          {outboxPendingCount > 0 && (
            <Badge variant="pending">Outbox 待同步 {outboxPendingCount}</Badge>
          )}
        </div>
      </header>

      {/* Message & Multi-Agent Collaboration Stream */}
      <div className="flex-1 overflow-y-auto px-5 py-4">
        <div className="mx-auto flex max-w-3xl flex-col gap-4">
          {messages.map((msg) => {
            const sender = principalsById[msg.senderPrincipalId];
            const isAgent = sender?.kind === "personal_agent";
            const isSelfHuman = msg.senderPrincipalId === currentHuman.id;
            const text = typeof msg.content.text === "string" ? msg.content.text : "";
            const approvalId =
              typeof msg.content.approvalId === "string" ? msg.content.approvalId : null;
            const linkedApproval = approvalId ? approvalsById[approvalId] : undefined;

            return (
              <div
                key={msg.id}
                className={cn("flex flex-col gap-1.5", isSelfHuman ? "items-end" : "items-start")}
              >
                <div
                  className={cn(
                    "flex items-center gap-1.5 text-[11px] text-muted-foreground",
                    isSelfHuman && "flex-row-reverse",
                  )}
                >
                  <span className="font-medium text-foreground/90">
                    {sender?.displayName ?? msg.senderPrincipalId}
                  </span>
                  {isAgent ? (
                    <Badge variant="agent" className="px-1.5 py-0 text-[10px]">
                      <Bot className="size-2.5" />
                      静使
                    </Badge>
                  ) : (
                    <span className="inline-flex items-center gap-0.5 text-[10px] text-muted-foreground">
                      <User className="size-2.5" />
                      人类
                    </span>
                  )}
                  <span>{formatTime(msg.createdAt)}</span>
                  {msg.deliveryState === "local_pending" && (
                    <span className="inline-flex items-center gap-0.5 text-amber-700">
                      <Clock className="size-2.5" />
                      已写入 Outbox
                    </span>
                  )}
                </div>

                {text && (
                  <div
                    className={cn(
                      "max-w-[85%] rounded-2xl px-3.5 py-2.5 text-[13px] leading-relaxed whitespace-pre-wrap break-words",
                      isSelfHuman
                        ? "bg-primary text-primary-foreground rounded-tr-sm"
                        : isAgent
                          ? "border border-slate-200/90 bg-card text-foreground shadow-2xs rounded-tl-sm"
                          : "border border-border bg-secondary/60 text-foreground rounded-tl-sm",
                    )}
                  >
                    {text}
                  </div>
                )}

                {msg.msgType === "approval_card" && linkedApproval && (
                  <div className="w-full max-w-[92%]">
                    <ApprovalCard approval={linkedApproval} onDecide={onDecideApproval} />
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>

      <Separator />

      {/* Composer */}
      <div className="bg-card/70 px-5 py-3">
        <div className="mx-auto max-w-3xl">
          <div className="rounded-xl border border-border bg-card p-2 shadow-2xs focus-within:ring-2 focus-within:ring-ring/30">
            <Textarea
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={handleKeyDown}
              placeholder={
                conversation.kind === "agent_dm"
                  ? "告诉你的静使需要整理、起草或协调的事项（Enter 发送，Shift+Enter 换行）..."
                  : `在「${conversation.title}」发言，或 @静使 发起协同（Enter 发送）...`
              }
              rows={2}
              className="min-h-[52px] border-0 shadow-none focus-visible:ring-0 px-1.5 py-1 text-[13px]"
            />
            <div className="mt-1.5 flex items-center justify-between px-1">
              <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
                <Sparkles className="size-3 text-slate-500" />
                <span>外发与敏感工具默认经审批门禁确认</span>
              </div>
              <Button
                type="button"
                size="sm"
                disabled={sending || !draft.trim()}
                onClick={() => void handleSubmit()}
              >
                <SendHorizontal />
                发送
              </Button>
            </div>
          </div>
        </div>
      </div>
    </main>
  );
}
