import { Check, Pencil, ShieldAlert, ShieldCheck, Wrench, X } from "lucide-react";
import { useState } from "react";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import type { ApprovalDecisionInput, ApprovalRequest } from "@/lib/protocol";
import { cn } from "@/lib/utils";

interface ApprovalCardProps {
  approval: ApprovalRequest;
  compact?: boolean;
  onDecide: (input: ApprovalDecisionInput) => Promise<void>;
}

const actionLabels: Record<ApprovalRequest["actionType"], string> = {
  send_message: "外发消息",
  mcp_tool_call: "MCP 工具调用",
  a2a_delegate: "A2A 跨 Agent 委派",
};

const statusLabels: Record<
  ApprovalRequest["status"],
  { label: string; variant: "pending" | "approved" | "rejected" | "secondary" }
> = {
  pending: { label: "待审批", variant: "pending" },
  approved: { label: "已批准", variant: "approved" },
  edited_approved: { label: "已编辑并发送", variant: "approved" },
  auto_approved: { label: "规则自动放行", variant: "approved" },
  executed: { label: "已执行", variant: "approved" },
  rejected: { label: "已拒绝", variant: "rejected" },
  expired: { label: "已过期", variant: "secondary" },
  failed: { label: "执行失败", variant: "rejected" },
};

function formatPayloadPreview(approval: ApprovalRequest): string {
  const source = approval.editedPayload ?? approval.payload;
  if (approval.actionType === "send_message" && typeof source.text === "string") {
    return source.text;
  }
  return JSON.stringify(source, null, 2);
}

export function ApprovalCard({ approval, compact = false, onDecide }: ApprovalCardProps) {
  const [editing, setEditing] = useState(false);
  const [draftText, setDraftText] = useState(() => formatPayloadPreview(approval));
  const [rememberRule, setRememberRule] = useState(false);
  const [submitting, setSubmitting] = useState(false);

  const isPending = approval.status === "pending";
  const statusInfo = statusLabels[approval.status];

  const handleDecision = async (decision: ApprovalDecisionInput["decision"]) => {
    setSubmitting(true);
    try {
      let editedPayload: Record<string, unknown> | null = null;
      if (decision === "edit_and_send") {
        if (approval.actionType === "send_message") {
          editedPayload = {
            ...approval.payload,
            text: draftText.trim(),
          };
        } else {
          try {
            const parsed = JSON.parse(draftText) as unknown;
            editedPayload =
              parsed && typeof parsed === "object" && !Array.isArray(parsed)
                ? (parsed as Record<string, unknown>)
                : { raw: draftText };
          } catch {
            editedPayload = { ...approval.payload, rawEdited: draftText };
          }
        }
      }

      await onDecide({
        approvalId: approval.id,
        decision,
        editedPayload,
        rememberRule,
        ruleName: rememberRule ? `自动放行：${approval.targetSummary}` : null,
      });
      setEditing(false);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className={cn(
        "rounded-xl border bg-card transition-colors",
        isPending ? "border-amber-200/90 bg-amber-50/30" : "border-border bg-card/80",
        compact ? "p-3" : "p-3.5",
      )}
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex items-center gap-1.5 min-w-0">
          {approval.actionType === "mcp_tool_call" ? (
            <Wrench className="size-3.5 shrink-0 text-slate-600" />
          ) : isPending ? (
            <ShieldAlert className="size-3.5 shrink-0 text-amber-600" />
          ) : (
            <ShieldCheck className="size-3.5 shrink-0 text-emerald-600" />
          )}
          <span className="text-xs font-semibold text-foreground truncate">
            {actionLabels[approval.actionType]}
          </span>
        </div>
        <Badge variant={statusInfo.variant}>{statusInfo.label}</Badge>
      </div>

      <div className="mt-2 space-y-2 text-xs">
        <div className="flex items-baseline gap-1.5">
          <span className="shrink-0 text-[11px] text-muted-foreground">目标</span>
          <span className="font-medium text-foreground truncate">{approval.targetSummary}</span>
        </div>

        <div>
          <div className="mb-1 text-[11px] text-muted-foreground">
            {approval.actionType === "send_message" ? "草稿内容" : "调用参数"}
          </div>
          {editing ? (
            <Textarea
              value={draftText}
              onChange={(e) => setDraftText(e.target.value)}
              className="font-mono text-[11px] leading-relaxed bg-card"
              rows={4}
            />
          ) : (
            <pre
              className={cn(
                "rounded-lg border border-border/80 bg-muted/50 px-2.5 py-2 text-[11px] leading-relaxed text-foreground whitespace-pre-wrap break-words",
                approval.actionType !== "send_message" && "font-mono text-[10.5px]",
              )}
            >
              {formatPayloadPreview(approval)}
            </pre>
          )}
        </div>

        <div className="text-[11px] leading-relaxed text-muted-foreground">
          <span className="font-medium text-foreground/80">理由：</span>
          {approval.rationale}
        </div>

        {approval.executionResult && (
          <div>
            <div className="mb-1 text-[11px] font-medium text-emerald-700">执行结果</div>
            <pre className="rounded-lg border border-emerald-200/80 bg-emerald-50/50 px-2.5 py-2 font-mono text-[10.5px] leading-relaxed text-emerald-950 whitespace-pre-wrap break-words">
              {JSON.stringify(approval.executionResult, null, 2)}
            </pre>
          </div>
        )}
      </div>

      {isPending && (
        <div className="mt-3 space-y-2.5 border-t border-border/70 pt-2.5">
          <label className="flex items-center gap-2 text-[11px] text-muted-foreground cursor-pointer select-none">
            <input
              type="checkbox"
              checked={rememberRule}
              onChange={(e) => setRememberRule(e.target.checked)}
              className="size-3.5 rounded border-input accent-slate-800"
            />
            <span>记住此类规则（加入委托白名单）</span>
          </label>

          <div className="flex flex-wrap items-center gap-1.5">
            {editing ? (
              <>
                <Button
                  type="button"
                  size="sm"
                  disabled={submitting || !draftText.trim()}
                  onClick={() => void handleDecision("edit_and_send")}
                >
                  <Check />
                  确认编辑并发送
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  disabled={submitting}
                  onClick={() => {
                    setDraftText(formatPayloadPreview(approval));
                    setEditing(false);
                  }}
                >
                  取消编辑
                </Button>
              </>
            ) : (
              <>
                <Button
                  type="button"
                  size="sm"
                  disabled={submitting}
                  onClick={() => void handleDecision("approve")}
                >
                  <Check />
                  批准
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={submitting}
                  onClick={() => {
                    setDraftText(formatPayloadPreview(approval));
                    setEditing(true);
                  }}
                >
                  <Pencil />
                  编辑后发送
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  disabled={submitting}
                  onClick={() => void handleDecision("reject")}
                  className="text-rose-700 hover:bg-rose-50 hover:text-rose-800"
                >
                  <X />
                  拒绝
                </Button>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
