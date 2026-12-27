import { Bot, Check, User, Users, X } from "lucide-react";
import { useState } from "react";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import type { ConversationKind, CreateConversationInput, Principal } from "@/lib/protocol";
import { cn } from "@/lib/utils";

interface NewConversationDialogProps {
  open: boolean;
  currentHuman: Principal;
  personalAgent: Principal;
  principals: Principal[];
  onClose: () => void;
  onCreate: (input: CreateConversationInput) => Promise<void>;
}

export function NewConversationDialog({
  open,
  currentHuman,
  personalAgent,
  principals,
  onClose,
  onCreate,
}: NewConversationDialogProps) {
  const [kind, setKind] = useState<Extract<ConversationKind, "human_dm" | "group">>("group");
  const [title, setTitle] = useState("");
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [includePersonalAgents, setIncludePersonalAgents] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!open) return null;

  const selectableHumans = principals.filter((p) => p.kind === "human" && p.id !== currentHuman.id);

  const toggleMember = (id: string) => {
    if (kind === "human_dm") {
      setSelectedIds([id]);
      return;
    }
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  };

  const handleSubmit = async () => {
    setError(null);
    if (selectedIds.length === 0) {
      setError("请至少选择一位联系人");
      return;
    }

    let resolvedTitle = title.trim();
    if (kind === "human_dm") {
      const peer = selectableHumans.find((h) => h.id === selectedIds[0]);
      resolvedTitle = resolvedTitle || peer?.displayName || "新私聊";
    } else if (!resolvedTitle) {
      setError("请输入群组名称");
      return;
    }

    const memberIds = new Set<string>([currentHuman.id, ...selectedIds]);
    if (kind === "group" && includePersonalAgents) {
      memberIds.add(personalAgent.id);
      for (const humanId of selectedIds) {
        const pairedAgent = principals.find(
          (p) => p.kind === "personal_agent" && p.ownerHumanId === humanId,
        );
        if (pairedAgent) {
          memberIds.add(pairedAgent.id);
        }
      }
    }

    setSubmitting(true);
    try {
      await onCreate({
        kind,
        title: resolvedTitle,
        createdBy: currentHuman.id,
        memberIds: Array.from(memberIds),
      });
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/30 p-4 backdrop-blur-[1px]"
      role="dialog"
      aria-modal="true"
      aria-label="新建单聊或群组"
    >
      <div className="w-full max-w-md rounded-2xl border border-border bg-card shadow-lg">
        <div className="flex items-center justify-between px-5 py-4">
          <div>
            <h2 className="text-sm font-semibold text-foreground">新建协作会话</h2>
            <p className="mt-0.5 text-[11px] text-muted-foreground">
              发起单聊或包含人类与个人静使的多 Agent 协同群组
            </p>
          </div>
          <Button type="button" variant="ghost" size="icon" onClick={onClose} aria-label="关闭">
            <X />
          </Button>
        </div>

        <Separator />

        <div className="space-y-4 px-5 py-4">
          {/* Mode toggle */}
          <div className="grid grid-cols-2 rounded-lg bg-muted p-0.5 text-xs">
            <button
              type="button"
              onClick={() => {
                setKind("group");
                setError(null);
              }}
              className={cn(
                "flex items-center justify-center gap-1.5 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
                kind === "group"
                  ? "bg-card text-foreground shadow-2xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Users className="size-3.5" />
              多 Agent 群聊
            </button>
            <button
              type="button"
              onClick={() => {
                setKind("human_dm");
                setSelectedIds((prev) => prev.slice(0, 1));
                setError(null);
              }}
              className={cn(
                "flex items-center justify-center gap-1.5 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
                kind === "human_dm"
                  ? "bg-card text-foreground shadow-2xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <User className="size-3.5" />
              直连单聊
            </button>
          </div>

          {kind === "group" && (
            <label className="block space-y-1">
              <span className="text-[11px] font-medium text-muted-foreground">群组名称</span>
              <Input
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                placeholder="例如：架构评审与发布协同群"
              />
            </label>
          )}

          <div className="space-y-2">
            <div className="flex items-center justify-between text-[11px] font-medium text-muted-foreground">
              <span>{kind === "human_dm" ? "选择联系人" : "选择群成员"}</span>
              <span>已选 {selectedIds.length} 人</span>
            </div>
            <div className="max-h-48 space-y-1.5 overflow-y-auto pr-1">
              {selectableHumans.map((human) => {
                const selected = selectedIds.includes(human.id);
                const pairedAgent = principals.find(
                  (p) => p.kind === "personal_agent" && p.ownerHumanId === human.id,
                );
                return (
                  <button
                    key={human.id}
                    type="button"
                    onClick={() => toggleMember(human.id)}
                    className={cn(
                      "flex w-full items-center justify-between rounded-xl border px-3 py-2 text-left transition-colors cursor-pointer",
                      selected
                        ? "border-primary bg-accent/60"
                        : "border-border bg-card hover:bg-muted/50",
                    )}
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      <span className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-secondary text-secondary-foreground">
                        <User className="size-3.5" />
                      </span>
                      <div className="min-w-0">
                        <div className="truncate text-xs font-medium text-foreground">
                          {human.displayName}
                        </div>
                        <div className="truncate text-[10.5px] text-muted-foreground">
                          {human.handle}
                          {pairedAgent ? ` · ${pairedAgent.displayName}` : ""}
                        </div>
                      </div>
                    </div>
                    {selected && (
                      <Badge variant="default" className="shrink-0">
                        <Check className="size-3" />
                      </Badge>
                    )}
                  </button>
                );
              })}
            </div>
          </div>

          {kind === "group" && (
            <label className="flex items-center gap-2 rounded-lg border border-border/80 bg-muted/40 px-3 py-2 text-[11px] text-muted-foreground cursor-pointer select-none">
              <input
                type="checkbox"
                checked={includePersonalAgents}
                onChange={(e) => setIncludePersonalAgents(e.target.checked)}
                className="size-3.5 rounded border-input accent-slate-800"
              />
              <Bot className="size-3.5 shrink-0 text-slate-600" />
              <span>同时邀请已选成员各自的个人静使（Personal Agent）入群</span>
            </label>
          )}

          {error && (
            <div className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-800">
              {error}
            </div>
          )}

          <div className="flex items-center justify-end gap-2 pt-1">
            <Button type="button" variant="ghost" onClick={onClose}>
              取消
            </Button>
            <Button type="button" disabled={submitting} onClick={() => void handleSubmit()}>
              <Check />
              {kind === "group" ? "创建群组" : "发起私聊"}
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
