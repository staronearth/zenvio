import { Bot, MessageSquare, Plus, Search, Settings, Sparkles, User, Users } from "lucide-react";
import { useState } from "react";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import type {
  ApprovalRequest,
  Conversation,
  MessageEnvelope,
  Principal,
  SyncStatusSnapshot,
} from "@/lib/protocol";
import { cn } from "@/lib/utils";

interface LeftSidebarProps {
  workspaceName: string;
  currentHuman: Principal;
  personalAgent: Principal;
  conversations: Conversation[];
  messagesByConversation: Record<string, MessageEnvelope[]>;
  principals: Principal[];
  approvals: ApprovalRequest[];
  syncStatus: SyncStatusSnapshot;
  activeConversationId: string;
  onSelectConversation: (conversationId: string) => void;
  onOpenNewConversation: () => void;
  onOpenSettings: (tab?: "model" | "relay" | "mcp") => void;
}

function getLastPreview(messages: MessageEnvelope[] | undefined): string {
  const last = messages?.[messages.length - 1];
  if (!last) return "暂无消息";
  const text = last.content.text;
  return typeof text === "string" ? text : "结构化协作卡片";
}

export function LeftSidebar({
  workspaceName,
  currentHuman,
  personalAgent,
  conversations,
  messagesByConversation,
  principals,
  approvals,
  syncStatus,
  activeConversationId,
  onSelectConversation,
  onOpenNewConversation,
  onOpenSettings,
}: LeftSidebarProps) {
  const [navTab, setNavTab] = useState<"conversations" | "directory">("conversations");
  const [query, setQuery] = useState("");

  const normalizedQuery = query.trim().toLowerCase();
  const filteredConversations = conversations.filter((conv) =>
    conv.title.toLowerCase().includes(normalizedQuery),
  );
  const filteredPrincipals = principals.filter(
    (p) =>
      p.displayName.toLowerCase().includes(normalizedQuery) ||
      p.handle.toLowerCase().includes(normalizedQuery),
  );

  const pendingCountByConv = approvals.reduce<Record<string, number>>((acc, item) => {
    if (item.status === "pending") {
      acc[item.conversationId] = (acc[item.conversationId] ?? 0) + 1;
    }
    return acc;
  }, {});

  const humans = filteredPrincipals.filter((p) => p.kind === "human");
  const agents = filteredPrincipals.filter((p) => p.kind === "personal_agent");

  return (
    <aside className="flex h-full flex-col border-r border-border bg-card/70">
      {/* Workspace Header */}
      <div className="flex items-center justify-between gap-2 px-4 py-3.5">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <div className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-primary text-primary-foreground text-xs font-semibold">
              静
            </div>
            <div className="min-w-0">
              <h1 className="truncate text-sm font-semibold tracking-tight text-foreground">
                {workspaceName}
              </h1>
              <p className="truncate text-[11px] text-muted-foreground">
                {currentHuman.displayName} · {personalAgent.displayName}
              </p>
            </div>
          </div>
        </div>
        <Button
          type="button"
          size="icon"
          variant="outline"
          onClick={onOpenNewConversation}
          title="新建单聊或群组"
          aria-label="新建单聊或群组"
        >
          <Plus />
        </Button>
      </div>

      {/* Navigation Switcher */}
      <div className="px-3 pb-2.5">
        <div className="grid grid-cols-2 rounded-lg bg-muted p-0.5 text-xs">
          <button
            type="button"
            onClick={() => setNavTab("conversations")}
            className={cn(
              "flex items-center justify-center gap-1.5 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
              navTab === "conversations"
                ? "bg-card text-foreground shadow-2xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            <MessageSquare className="size-3.5" />
            会话
          </button>
          <button
            type="button"
            onClick={() => setNavTab("directory")}
            className={cn(
              "flex items-center justify-center gap-1.5 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
              navTab === "directory"
                ? "bg-card text-foreground shadow-2xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            <Users className="size-3.5" />
            通讯录与静使
          </button>
        </div>

        <div className="relative mt-2.5">
          <Search className="pointer-events-none absolute top-2 left-2.5 size-3.5 text-muted-foreground" />
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={navTab === "conversations" ? "搜索会话..." : "搜索同事或静使..."}
            className="pl-8 bg-background/70"
          />
        </div>
      </div>

      <Separator />

      {/* Content Area */}
      <div className="flex-1 overflow-y-auto px-2 py-2.5">
        {navTab === "conversations" ? (
          <div className="space-y-1">
            {filteredConversations.map((conv) => {
              const isActive = conv.id === activeConversationId;
              const pendingCount = pendingCountByConv[conv.id] ?? 0;
              const preview = getLastPreview(messagesByConversation[conv.id]);

              return (
                <button
                  key={conv.id}
                  type="button"
                  onClick={() => onSelectConversation(conv.id)}
                  className={cn(
                    "w-full rounded-lg px-2.5 py-2.5 text-left transition-colors cursor-pointer",
                    isActive ? "bg-accent text-foreground" : "hover:bg-muted/70 text-foreground/90",
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className={cn(
                          "flex size-6 shrink-0 items-center justify-center rounded-md text-[11px]",
                          conv.kind === "agent_dm"
                            ? "bg-slate-900 text-white"
                            : conv.kind === "group"
                              ? "bg-slate-200 text-slate-700"
                              : "bg-secondary text-secondary-foreground",
                        )}
                      >
                        {conv.kind === "agent_dm" ? (
                          <Sparkles className="size-3.5" />
                        ) : conv.kind === "group" ? (
                          <Users className="size-3.5" />
                        ) : (
                          <User className="size-3.5" />
                        )}
                      </span>
                      <span className="truncate text-xs font-medium">{conv.title}</span>
                    </div>
                    {pendingCount > 0 && (
                      <Badge variant="pending" className="shrink-0 px-1.5 py-0 text-[10px]">
                        {pendingCount} 待批
                      </Badge>
                    )}
                  </div>
                  <p className="mt-1 truncate pl-8 text-[11px] text-muted-foreground">{preview}</p>
                </button>
              );
            })}
          </div>
        ) : (
          <div className="space-y-4 px-1">
            <div>
              <div className="mb-1.5 flex items-center justify-between px-1.5 text-[11px] font-medium text-muted-foreground">
                <span>个人 Agent（静使）</span>
                <span>{agents.length}</span>
              </div>
              <div className="space-y-1">
                {agents.map((agent) => (
                  <div
                    key={agent.id}
                    className="flex items-center justify-between rounded-lg px-2 py-2 hover:bg-muted/60"
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      <span className="flex size-6 shrink-0 items-center justify-center rounded-md bg-slate-100 text-slate-700">
                        <Bot className="size-3.5" />
                      </span>
                      <div className="min-w-0">
                        <div className="truncate text-xs font-medium text-foreground">
                          {agent.displayName}
                        </div>
                        <div className="truncate text-[10.5px] text-muted-foreground">
                          {agent.handle}
                        </div>
                      </div>
                    </div>
                    <Badge variant="agent" className="shrink-0">
                      静使
                    </Badge>
                  </div>
                ))}
              </div>
            </div>

            <div>
              <div className="mb-1.5 flex items-center justify-between px-1.5 text-[11px] font-medium text-muted-foreground">
                <span>企业成员</span>
                <span>{humans.length}</span>
              </div>
              <div className="space-y-1">
                {humans.map((human) => (
                  <div
                    key={human.id}
                    className="flex items-center justify-between rounded-lg px-2 py-2 hover:bg-muted/60"
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      <span className="flex size-6 shrink-0 items-center justify-center rounded-md bg-secondary text-secondary-foreground">
                        <User className="size-3.5" />
                      </span>
                      <div className="min-w-0">
                        <div className="truncate text-xs font-medium text-foreground">
                          {human.displayName}
                        </div>
                        <div className="truncate text-[10.5px] text-muted-foreground">
                          {human.handle}
                        </div>
                      </div>
                    </div>
                    <span
                      className={cn(
                        "size-2 rounded-full",
                        human.status === "online" ? "bg-emerald-500" : "bg-amber-400",
                      )}
                      title={human.status}
                    />
                  </div>
                ))}
              </div>
            </div>
          </div>
        )}
      </div>

      {/* Footer status */}
      <Separator />
      <div className="flex items-center justify-between px-3.5 py-2.5 text-[11px] text-muted-foreground">
        <button
          type="button"
          onClick={() => onOpenSettings("relay")}
          className="flex items-center gap-1.5 rounded-md px-1 py-0.5 transition-colors hover:bg-accent hover:text-foreground cursor-pointer"
        >
          <span
            className={cn(
              "size-1.5 rounded-full",
              syncStatus.state === "connected"
                ? "bg-emerald-500"
                : syncStatus.state === "reconnecting" || syncStatus.state === "connecting"
                  ? "bg-amber-400 animate-pulse"
                  : syncStatus.state === "auth_failed"
                    ? "bg-rose-500"
                    : "bg-slate-400",
            )}
          />
          <span>
            {syncStatus.state === "connected"
              ? "已连接"
              : syncStatus.state === "reconnecting" || syncStatus.state === "connecting"
                ? "重连中"
                : syncStatus.state === "auth_failed"
                  ? "认证失败"
                  : "离线本地"}
          </span>
        </button>
        <button
          type="button"
          onClick={() => onOpenSettings("model")}
          className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[11px] font-medium text-foreground/80 transition-colors hover:bg-accent hover:text-foreground cursor-pointer"
        >
          <Settings className="size-3" />
          设置
        </button>
      </div>
    </aside>
  );
}
