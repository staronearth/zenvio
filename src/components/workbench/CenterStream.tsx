import {
  AlertCircle,
  Bot,
  CheckCheck,
  Clock,
  Database,
  Info,
  KeyRound,
  Loader2,
  SendHorizontal,
  Sparkles,
  Square,
  User,
  Users,
  Wifi,
  WifiOff,
} from "lucide-react";
import { Fragment, type KeyboardEvent, type ReactNode, useState } from "react";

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
  SyncStatusSnapshot,
} from "@/lib/protocol";
import { cn } from "@/lib/utils";
import { ApprovalCard } from "./ApprovalCard";

export interface ActiveStreamState {
  turnId: string;
  conversationId: string;
  content: string;
  status: "streaming" | "error";
  error?: string;
  errorCode?: string | null;
}

interface CenterStreamProps {
  conversation: Conversation | undefined;
  messages: MessageEnvelope[];
  principalsById: Record<string, Principal>;
  approvalsById: Record<string, ApprovalRequest>;
  submittingApprovalIds: Set<string>;
  currentHuman: Principal;
  personalAgent: Principal;
  hasApiKey: boolean;
  syncCursor: SyncCursor;
  syncStatus: SyncStatusSnapshot;
  outboxPendingCount: number;
  activeStream: ActiveStreamState | null;
  onSendMessage: (text: string) => Promise<void>;
  onCancelStream: (turnId: string) => Promise<void>;
  onDismissStreamError: () => void;
  onOpenSettings: (tab?: "model" | "relay" | "mcp") => void;
  onDecideApproval: (input: ApprovalDecisionInput) => Promise<void>;
  onAgentDraftAssist: (instruction: string) => Promise<void>;
}

function formatTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
  });
}

function renderInlineMarkdown(line: string): ReactNode[] {
  const tokens: ReactNode[] = [];
  const regex = /(`[^`]+`|\*\*[^*]+\*\*)/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null = regex.exec(line);
  let keyIdx = 0;

  while (match !== null) {
    if (match.index > lastIndex) {
      tokens.push(line.slice(lastIndex, match.index));
    }
    const token = match[0];
    if (token.startsWith("`") && token.endsWith("`")) {
      tokens.push(
        <code
          key={`code-${keyIdx++}`}
          className="rounded bg-muted px-1 py-0.5 font-mono text-[12px] text-foreground"
        >
          {token.slice(1, -1)}
        </code>,
      );
    } else if (token.startsWith("**") && token.endsWith("**")) {
      tokens.push(
        <strong key={`bold-${keyIdx++}`} className="font-semibold">
          {token.slice(2, -2)}
        </strong>,
      );
    }
    lastIndex = match.index + token.length;
    match = regex.exec(line);
  }
  if (lastIndex < line.length) {
    tokens.push(line.slice(lastIndex));
  }
  return tokens;
}

/** Safe lightweight Markdown renderer (no raw HTML injection). */
function SafeMarkdown({ text }: { text: string }) {
  const blocks = text.split(/```/);
  return (
    <div className="space-y-1.5">
      {blocks.map((block, blockIndex) => {
        if (blockIndex % 2 === 1) {
          const lines = block.split("\n");
          const codeBody = lines.length > 1 ? lines.slice(1).join("\n") : block;
          return (
            <pre
              key={`fence-${blockIndex}`}
              className="overflow-x-auto rounded-lg border border-border/80 bg-muted/70 px-2.5 py-2 font-mono text-[11.5px] leading-relaxed text-foreground"
            >
              <code>{codeBody.trimEnd()}</code>
            </pre>
          );
        }

        const lines = block.split("\n");
        return (
          <Fragment key={`txt-${blockIndex}`}>
            {lines.map((rawLine, lineIdx) => {
              const trimmed = rawLine.trim();
              if (!trimmed) {
                return lineIdx > 0 ? <div key={`sp-${lineIdx}`} className="h-1" /> : null;
              }
              if (trimmed.startsWith("### ")) {
                return (
                  <div key={`h3-${lineIdx}`} className="text-[13px] font-semibold text-foreground">
                    {renderInlineMarkdown(trimmed.slice(4))}
                  </div>
                );
              }
              if (trimmed.startsWith("## ") || trimmed.startsWith("# ")) {
                const content = trimmed.replace(/^#+\s+/, "");
                return (
                  <div
                    key={`h2-${lineIdx}`}
                    className="text-[13.5px] font-semibold text-foreground"
                  >
                    {renderInlineMarkdown(content)}
                  </div>
                );
              }
              if (/^[-*]\s+/.test(trimmed)) {
                return (
                  <div key={`ul-${lineIdx}`} className="flex items-start gap-1.5 pl-1">
                    <span className="mt-1.5 size-1 shrink-0 rounded-full bg-slate-400" />
                    <span>{renderInlineMarkdown(trimmed.replace(/^[-*]\s+/, ""))}</span>
                  </div>
                );
              }
              const orderedMatch = /^(\d+\.)\s+(.*)$/.exec(trimmed);
              if (orderedMatch) {
                return (
                  <div key={`ol-${lineIdx}`} className="flex items-start gap-1.5 pl-0.5">
                    <span className="shrink-0 font-mono text-[12px] text-muted-foreground">
                      {orderedMatch[1]}
                    </span>
                    <span>{renderInlineMarkdown(orderedMatch[2] ?? "")}</span>
                  </div>
                );
              }
              return <div key={`p-${lineIdx}`}>{renderInlineMarkdown(rawLine)}</div>;
            })}
          </Fragment>
        );
      })}
    </div>
  );
}

export function CenterStream({
  conversation,
  messages,
  principalsById,
  approvalsById,
  submittingApprovalIds,
  currentHuman,
  personalAgent,
  hasApiKey,
  syncCursor,
  syncStatus,
  outboxPendingCount,
  activeStream,
  onSendMessage,
  onCancelStream,
  onDismissStreamError,
  onOpenSettings,
  onDecideApproval,
  onAgentDraftAssist,
}: CenterStreamProps) {
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [drafting, setDrafting] = useState(false);
  const [composerError, setComposerError] = useState<string | null>(null);

  const isStreamingHere =
    activeStream?.status === "streaming" && activeStream.conversationId === conversation?.id;
  const streamErrorHere =
    activeStream?.status === "error" && activeStream.conversationId === conversation?.id
      ? activeStream
      : null;

  const handleSubmit = async () => {
    const trimmed = draft.trim();
    if (!trimmed || !conversation || sending || isStreamingHere) return;
    setSending(true);
    setComposerError(null);
    try {
      await onSendMessage(trimmed);
      setDraft("");
    } catch (err) {
      setComposerError(err instanceof Error ? err.message : String(err));
    } finally {
      setSending(false);
    }
  };

  const handleDraftAssist = async () => {
    if (!conversation || drafting) return;
    const instruction =
      draft.trim() || `结合「${conversation.title}」最新上下文起草一条简明协同回复`;
    setDrafting(true);
    setComposerError(null);
    try {
      await onAgentDraftAssist(instruction);
      setDraft("");
    } catch (err) {
      setComposerError(err instanceof Error ? err.message : String(err));
    } finally {
      setDrafting(false);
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
    <main className="flex h-full min-w-0 flex-col overflow-hidden bg-background">
      {/* Active Conversation Header */}
      <header className="flex shrink-0 items-center justify-between gap-3 border-b border-border bg-card/60 px-5 py-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <h2 className="truncate text-sm font-semibold tracking-tight text-foreground">
              {conversation.title}
            </h2>
            <Badge
              variant={conversation.kind === "agent_dm" ? "agent" : "outline"}
              className="shrink-0"
            >
              {conversation.kind === "agent_dm"
                ? "专属静使"
                : conversation.kind === "group"
                  ? "多 Agent 协同群"
                  : "直连私聊"}
            </Badge>
          </div>
          <div className="mt-1 flex items-center gap-2 text-[11px] text-muted-foreground">
            <span className="inline-flex items-center gap-1 whitespace-nowrap">
              <Users className="size-3 shrink-0" />
              {humanCount} 位成员 · {agentCount} 位静使
            </span>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2 text-[11px] text-muted-foreground">
          <button type="button" onClick={() => onOpenSettings("relay")} className="cursor-pointer">
            <Badge
              variant={
                syncStatus.state === "connected"
                  ? "approved"
                  : syncStatus.state === "reconnecting" || syncStatus.state === "connecting"
                    ? "pending"
                    : syncStatus.state === "auth_failed"
                      ? "rejected"
                      : "secondary"
              }
            >
              {syncStatus.state === "connected" ? (
                <Wifi className="size-3" />
              ) : (
                <WifiOff className="size-3" />
              )}
              {syncStatus.state === "connected"
                ? "已连接"
                : syncStatus.state === "reconnecting" || syncStatus.state === "connecting"
                  ? "重连中"
                  : syncStatus.state === "auth_failed"
                    ? "认证失败"
                    : "离线本地"}
            </Badge>
          </button>
          <span className="inline-flex items-center gap-1 whitespace-nowrap rounded-full border border-border bg-card px-2.5 py-0.5">
            <Database className="size-3 text-slate-500" />
            seq #{Math.max(syncCursor.lastSeq, syncStatus.lastSeq)}
          </span>
          {outboxPendingCount > 0 && (
            <Badge variant="pending" className="whitespace-nowrap">
              Outbox 待同步 {outboxPendingCount}
            </Badge>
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
                  {msg.deliveryState === "local_pending" ? (
                    <span className="inline-flex items-center gap-0.5 text-amber-700">
                      <Clock className="size-2.5" />
                      待同步
                    </span>
                  ) : msg.deliveryState === "failed" ? (
                    <span className="inline-flex items-center gap-0.5 text-rose-700">
                      <AlertCircle className="size-2.5" />
                      发送失败
                    </span>
                  ) : (
                    isSelfHuman && (
                      <span className="inline-flex items-center gap-0.5 text-emerald-700">
                        <CheckCheck className="size-2.5" />
                        已同步
                      </span>
                    )
                  )}
                </div>

                {text && (
                  <div
                    className={cn(
                      "max-w-[85%] rounded-2xl px-3.5 py-2.5 text-[13px] leading-relaxed break-words",
                      msg.msgType !== "markdown" && "whitespace-pre-wrap",
                      isSelfHuman
                        ? "bg-primary text-primary-foreground rounded-tr-sm"
                        : isAgent
                          ? "border border-slate-200/90 bg-card text-foreground shadow-2xs rounded-tl-sm"
                          : "border border-border bg-secondary/60 text-foreground rounded-tl-sm",
                    )}
                  >
                    {msg.msgType === "markdown" && !isSelfHuman ? (
                      <SafeMarkdown text={text} />
                    ) : (
                      text
                    )}
                  </div>
                )}

                {msg.msgType === "approval_card" && linkedApproval && (
                  <div className="w-full max-w-[92%]">
                    <ApprovalCard
                      approval={linkedApproval}
                      isSubmitting={submittingApprovalIds.has(linkedApproval.id)}
                      onDecide={onDecideApproval}
                    />
                  </div>
                )}
              </div>
            );
          })}

          {/* Live Streaming Personal Agent Bubble */}
          {isStreamingHere && activeStream && (
            <div className="flex flex-col items-start gap-1.5">
              <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
                <span className="font-medium text-foreground/90">{personalAgent.displayName}</span>
                <Badge variant="agent" className="px-1.5 py-0 text-[10px]">
                  <Loader2 className="size-2.5 animate-spin" />
                  生成中
                </Badge>
              </div>
              <div className="max-w-[85%] rounded-2xl rounded-tl-sm border border-slate-200/90 bg-card px-3.5 py-2.5 text-[13px] leading-relaxed text-foreground shadow-2xs whitespace-pre-wrap break-words">
                {activeStream.content || "正在思考并连接模型..."}
                <span className="ml-0.5 inline-block h-3.5 w-1.5 animate-pulse rounded-xs bg-slate-400 align-middle" />
              </div>
            </div>
          )}

          {/* Stream Notice / Error Guidance (P3-1: cancelled renders as neutral notice) */}
          {streamErrorHere &&
            (streamErrorHere.errorCode === "cancelled" ? (
              <div className="flex items-center justify-between gap-2 rounded-xl border border-border bg-muted/60 px-3.5 py-2.5 text-xs text-muted-foreground">
                <div className="flex items-center gap-2">
                  <Info className="size-3.5 shrink-0 text-slate-500" />
                  <span>已停止生成，你可以继续补充或重新发送指令。</span>
                </div>
                <Button type="button" size="sm" variant="ghost" onClick={onDismissStreamError}>
                  知道了
                </Button>
              </div>
            ) : (
              <div className="rounded-xl border border-rose-200 bg-rose-50/70 px-3.5 py-3 text-xs text-rose-900">
                <div className="flex items-start justify-between gap-2">
                  <div className="flex items-start gap-2">
                    <AlertCircle className="mt-0.5 size-4 shrink-0 text-rose-600" />
                    <div className="space-y-1">
                      <div className="font-medium">个人静使回复未完成</div>
                      <p className="text-[11.5px] leading-relaxed text-rose-800/90">
                        {streamErrorHere.error ?? "模型调用失败，请检查网络或配置。"}
                      </p>
                    </div>
                  </div>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    onClick={onDismissStreamError}
                    className="text-rose-700 hover:bg-rose-100/70"
                  >
                    忽略
                  </Button>
                </div>
                {(streamErrorHere.errorCode === "missing_api_key" ||
                  streamErrorHere.errorCode === "invalid_api_key") && (
                  <div className="mt-2.5 pl-6">
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      onClick={() => onOpenSettings("model")}
                    >
                      <KeyRound />
                      前往配置 API Key（OS Keyring）
                    </Button>
                  </div>
                )}
              </div>
            ))}
        </div>
      </div>

      <Separator />

      {/* Composer */}
      <div className="shrink-0 bg-card/70 px-5 py-3">
        <div className="mx-auto max-w-3xl">
          {composerError && (
            <div className="mb-2 flex items-center justify-between gap-2 rounded-lg border border-rose-200 bg-rose-50 px-3 py-1.5 text-[11px] text-rose-800">
              <span>{composerError}</span>
              <button
                type="button"
                onClick={() => setComposerError(null)}
                className="shrink-0 font-medium underline underline-offset-2 cursor-pointer"
              >
                关闭
              </button>
            </div>
          )}
          {conversation.kind === "agent_dm" && !hasApiKey && (
            <div className="mb-2 flex items-center justify-between gap-2 rounded-lg border border-amber-200/80 bg-amber-50/60 px-3 py-1.5 text-[11px] text-amber-900">
              <span>尚未在系统钥匙串配置 LLM API Key，配置后即可与个人静使流式对话。</span>
              <button
                type="button"
                onClick={() => onOpenSettings("model")}
                className="shrink-0 font-medium underline underline-offset-2 hover:text-amber-950 cursor-pointer"
              >
                去配置
              </button>
            </div>
          )}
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
              {isStreamingHere && activeStream ? (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => void onCancelStream(activeStream.turnId)}
                >
                  <Square />
                  停止生成
                </Button>
              ) : (
                <div className="flex items-center gap-1.5">
                  {conversation.kind !== "agent_dm" && (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={drafting}
                      onClick={() => void handleDraftAssist()}
                      title="由个人静使结合上下文起草协同回复，并经审批门禁确认后发送"
                    >
                      <Bot />
                      {drafting ? "起草中..." : "请静使起草"}
                    </Button>
                  )}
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
              )}
            </div>
          </div>
        </div>
      </div>
    </main>
  );
}
