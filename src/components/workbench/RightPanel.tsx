import {
  Activity,
  Bot,
  KeyRound,
  ListChecks,
  Play,
  Plus,
  Power,
  RefreshCw,
  Settings,
  ShieldCheck,
  Terminal,
  Trash2,
  Wrench,
} from "lucide-react";
import { useState } from "react";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import type {
  A2aTask,
  AgentCapabilityCard,
  AgentConfigSummary,
  ApprovalDecisionInput,
  ApprovalRequest,
  DelegationRule,
  McpServerSummary,
  Principal,
} from "@/lib/protocol";
import { cn } from "@/lib/utils";
import { ApprovalCard } from "./ApprovalCard";

interface RightPanelProps {
  personalAgent: Principal;
  approvals: ApprovalRequest[];
  delegationRules: DelegationRule[];
  agentConfig: AgentConfigSummary | null;
  mcpServers: McpServerSummary[];
  activeTasks: A2aTask[];
  agentCards: AgentCapabilityCard[];
  onDecideApproval: (input: ApprovalDecisionInput) => Promise<void>;
  onToggleRule: (ruleId: string, enabled: boolean) => Promise<void>;
  onDeleteRule: (ruleId: string) => Promise<void>;
  onRefreshMcpTools: (serverId: string) => Promise<void>;
  onInvokeMcpTool: (serverId: string, toolName: string) => Promise<void>;
  onOpenSettings: (tab?: "model" | "relay" | "mcp") => void;
}

const taskStatusLabels: Record<A2aTask["status"], string> = {
  submitted: "已提交",
  working: "执行中",
  waiting_approval: "待审批",
  input_required: "待补充",
  completed: "已完成",
  rejected: "已拒绝",
  failed: "失败",
};

export function RightPanel({
  personalAgent,
  approvals,
  delegationRules,
  agentConfig,
  mcpServers,
  activeTasks,
  agentCards,
  onDecideApproval,
  onToggleRule,
  onDeleteRule,
  onRefreshMcpTools,
  onInvokeMcpTool,
  onOpenSettings,
}: RightPanelProps) {
  const [tab, setTab] = useState<"approvals" | "context" | "tools">("approvals");
  const [busyServerId, setBusyServerId] = useState<string | null>(null);
  const [toolError, setToolError] = useState<string | null>(null);

  const pendingApprovals = approvals.filter((a) => a.status === "pending");
  const resolvedApprovals = approvals.filter((a) => a.status !== "pending");

  const handleRefresh = async (serverId: string) => {
    setBusyServerId(serverId);
    setToolError(null);
    try {
      await onRefreshMcpTools(serverId);
    } catch (err) {
      setToolError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyServerId(null);
    }
  };

  return (
    <aside className="flex h-full flex-col border-l border-border bg-card/70">
      {/* Header */}
      <div className="px-4 py-3.5">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <span className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-slate-100 text-slate-700">
              <Bot className="size-4" />
            </span>
            <div className="min-w-0">
              <h2 className="truncate text-xs font-semibold text-foreground">
                {personalAgent.displayName}
              </h2>
              <p className="truncate text-[11px] text-muted-foreground">
                静默协同中 · 审批门禁已启用
              </p>
            </div>
          </div>
          {pendingApprovals.length > 0 && (
            <Badge variant="pending">{pendingApprovals.length} 待批</Badge>
          )}
        </div>

        {/* Panel Tabs */}
        <div className="mt-3 grid grid-cols-3 rounded-lg bg-muted p-0.5 text-[11px]">
          <button
            type="button"
            onClick={() => setTab("approvals")}
            className={cn(
              "flex items-center justify-center gap-1 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
              tab === "approvals"
                ? "bg-card text-foreground shadow-2xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            <ShieldCheck className="size-3" />
            待审批
          </button>
          <button
            type="button"
            onClick={() => setTab("context")}
            className={cn(
              "flex items-center justify-center gap-1 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
              tab === "context"
                ? "bg-card text-foreground shadow-2xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            <Activity className="size-3" />
            上下文
          </button>
          <button
            type="button"
            onClick={() => setTab("tools")}
            className={cn(
              "flex items-center justify-center gap-1 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
              tab === "tools"
                ? "bg-card text-foreground shadow-2xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            <Wrench className="size-3" />
            工具
          </button>
        </div>
      </div>

      <Separator />

      {/* Panel Body */}
      <div className="flex-1 overflow-y-auto px-3.5 py-3.5">
        {tab === "approvals" && (
          <div className="space-y-4">
            <div className="space-y-2.5">
              <div className="flex items-center justify-between text-[11px] font-medium text-muted-foreground">
                <span>待决审批队列</span>
                <span>{pendingApprovals.length}</span>
              </div>
              {pendingApprovals.length === 0 ? (
                <div className="rounded-xl border border-dashed border-border px-3 py-5 text-center text-xs text-muted-foreground">
                  当前无待审批动作，静使运行平稳
                </div>
              ) : (
                pendingApprovals.map((approval) => (
                  <ApprovalCard
                    key={approval.id}
                    approval={approval}
                    compact
                    onDecide={onDecideApproval}
                  />
                ))
              )}
            </div>

            {resolvedApprovals.length > 0 && (
              <div className="space-y-2">
                <div className="text-[11px] font-medium text-muted-foreground">近期已处理</div>
                {resolvedApprovals.slice(0, 6).map((approval) => (
                  <ApprovalCard
                    key={approval.id}
                    approval={approval}
                    compact
                    onDecide={onDecideApproval}
                  />
                ))}
              </div>
            )}

            <Card>
              <CardHeader>
                <CardTitle className="flex items-center justify-between">
                  <span className="inline-flex items-center gap-1.5">
                    <ListChecks className="size-3.5 text-slate-600" />
                    委托白名单规则
                  </span>
                  <span className="text-[11px] font-normal text-muted-foreground">
                    {delegationRules.length} 条
                  </span>
                </CardTitle>
              </CardHeader>
              <CardContent className="space-y-2">
                {delegationRules.length === 0 ? (
                  <div className="text-[11px] text-muted-foreground">
                    暂无自动放行规则，所有外发与写工具均默认拦截。
                  </div>
                ) : (
                  delegationRules.map((rule) => (
                    <div
                      key={rule.id}
                      className={cn(
                        "rounded-lg border px-2.5 py-2 text-[11px] space-y-1.5",
                        rule.enabled
                          ? "border-border/80 bg-muted/40"
                          : "border-border/50 bg-muted/20 opacity-65",
                      )}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <span className="font-medium text-foreground leading-snug">
                          {rule.name}
                        </span>
                        <Badge
                          variant={rule.enabled ? "approved" : "secondary"}
                          className="shrink-0 px-1.5 py-0 text-[10px]"
                        >
                          {rule.enabled ? `命中 ${rule.hitCount}` : "已停用"}
                        </Badge>
                      </div>
                      <div className="flex items-center justify-end gap-1">
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          className="h-6 px-2 text-[10.5px]"
                          onClick={() => void onToggleRule(rule.id, !rule.enabled)}
                        >
                          <Power className="size-3" />
                          {rule.enabled ? "停用" : "启用"}
                        </Button>
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          className="h-6 px-2 text-[10.5px] text-rose-700 hover:bg-rose-50 hover:text-rose-800"
                          onClick={() => void onDeleteRule(rule.id)}
                        >
                          <Trash2 className="size-3" />
                          撤销
                        </Button>
                      </div>
                    </div>
                  ))
                )}
              </CardContent>
            </Card>
          </div>
        )}

        {tab === "context" && (
          <div className="space-y-3.5">
            <Card>
              <CardHeader>
                <CardTitle className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5">
                    <KeyRound className="size-3.5 text-slate-600" />
                    模型与安全凭据
                  </span>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => onOpenSettings("model")}
                  >
                    <Settings />
                    配置
                  </Button>
                </CardTitle>
              </CardHeader>
              <CardContent className="space-y-2 text-[11px]">
                {agentConfig ? (
                  <>
                    <div className="flex items-center justify-between">
                      <span className="text-muted-foreground">Provider</span>
                      <span className="font-medium text-foreground">
                        {agentConfig.providerKind === "anthropic"
                          ? "Anthropic Direct"
                          : "OpenAI-compatible"}
                      </span>
                    </div>
                    <div className="flex items-center justify-between">
                      <span className="text-muted-foreground">Model</span>
                      <span className="font-mono text-foreground">{agentConfig.modelName}</span>
                    </div>
                    <div className="flex items-center justify-between">
                      <span className="text-muted-foreground">API Key</span>
                      <Badge variant={agentConfig.hasApiKey ? "approved" : "pending"}>
                        {agentConfig.hasApiKey ? "已配置 (Keyring)" : "未配置"}
                      </Badge>
                    </div>
                    <div className="flex items-center justify-between gap-2">
                      <span className="shrink-0 text-muted-foreground">Keyring Ref</span>
                      <span className="truncate font-mono text-[10.5px] text-emerald-700">
                        {agentConfig.apiKeyRef}
                      </span>
                    </div>
                  </>
                ) : (
                  <div className="text-muted-foreground">尚未配置模型参数</div>
                )}
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle className="flex items-center justify-between">
                  <span>活跃协同任务（A2A）</span>
                  <span className="text-[11px] font-normal text-muted-foreground">
                    {activeTasks.length} 项
                  </span>
                </CardTitle>
              </CardHeader>
              <CardContent className="space-y-2">
                {activeTasks.map((task) => (
                  <div
                    key={task.id}
                    className="rounded-lg border border-border/80 bg-muted/40 px-2.5 py-2 text-[11px] space-y-1"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <span className="font-medium text-foreground leading-snug">{task.title}</span>
                      <Badge
                        variant={
                          task.status === "waiting_approval"
                            ? "pending"
                            : task.status === "completed"
                              ? "approved"
                              : task.status === "rejected" || task.status === "failed"
                                ? "rejected"
                                : "agent"
                        }
                        className="shrink-0"
                      >
                        {taskStatusLabels[task.status]}
                      </Badge>
                    </div>
                    {task.summary && (
                      <p className="text-[10.5px] text-muted-foreground leading-relaxed">
                        {task.summary}
                      </p>
                    )}
                  </div>
                ))}
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle className="flex items-center justify-between">
                  <span>本地 Agent Cards</span>
                  <span className="text-[11px] font-normal text-muted-foreground">
                    {agentCards.length} 位
                  </span>
                </CardTitle>
              </CardHeader>
              <CardContent className="space-y-2">
                {agentCards.map((card) => (
                  <div
                    key={card.agentId}
                    className="rounded-lg border border-border/80 bg-muted/30 px-2.5 py-2 text-[11px] space-y-1"
                  >
                    <div className="flex items-center justify-between">
                      <span className="font-medium text-foreground">{card.name}</span>
                      <Badge variant="outline" className="text-[10px]">
                        A2A v{card.protocolVersion}
                      </Badge>
                    </div>
                    <div className="flex flex-wrap gap-1">
                      {card.capabilities.map((cap) => (
                        <span
                          key={cap}
                          className="rounded bg-secondary px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground"
                        >
                          {cap}
                        </span>
                      ))}
                    </div>
                  </div>
                ))}
              </CardContent>
            </Card>
          </div>
        )}

        {tab === "tools" && (
          <div className="space-y-3">
            <div className="flex items-center justify-between">
              <span className="text-[11px] font-medium text-muted-foreground">
                MCP 服务与工具 ({mcpServers.length})
              </span>
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => onOpenSettings("mcp")}
              >
                <Plus />
                管理 MCP
              </Button>
            </div>

            {toolError && (
              <div className="rounded-lg border border-rose-200 bg-rose-50 px-2.5 py-2 text-[11px] text-rose-800">
                {toolError}
              </div>
            )}

            {mcpServers.map((server) => (
              <Card key={server.id}>
                <CardContent className="pt-3 space-y-2 text-[11px]">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 font-medium text-foreground min-w-0">
                      <Terminal className="size-3.5 shrink-0 text-slate-600" />
                      <span className="truncate">{server.name}</span>
                    </div>
                    <div className="flex items-center gap-1 shrink-0">
                      <Badge variant="outline" className="uppercase text-[10px]">
                        {server.transport}
                      </Badge>
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        className="h-6 px-1.5"
                        disabled={busyServerId === server.id}
                        onClick={() => void handleRefresh(server.id)}
                        title="连接并刷新工具列表"
                      >
                        <RefreshCw
                          className={cn("size-3", busyServerId === server.id && "animate-spin")}
                        />
                      </Button>
                    </div>
                  </div>
                  <div className="truncate font-mono text-[10.5px] text-muted-foreground">
                    {server.commandOrUrl}
                    {server.args.length > 0 ? ` ${server.args.join(" ")}` : ""}
                  </div>
                  <div className="flex items-center justify-between">
                    <Badge
                      variant={
                        server.defaultToolPolicy === "read_only_auto" ? "approved" : "pending"
                      }
                    >
                      {server.defaultToolPolicy === "read_only_auto"
                        ? "只读自动放行"
                        : "默认需审批"}
                    </Badge>
                    <span className="text-[10.5px] text-muted-foreground">
                      状态：{server.status === "connected" ? "已连接" : server.status}
                    </span>
                  </div>

                  {server.tools.length > 0 && (
                    <div className="space-y-1.5 border-t border-border/70 pt-2">
                      {server.tools.map((tool) => (
                        <div
                          key={tool.name}
                          className="flex items-center justify-between gap-2 rounded-md bg-muted/50 px-2 py-1.5"
                        >
                          <div className="min-w-0">
                            <div className="truncate font-mono text-[10.5px] font-medium text-foreground">
                              {tool.name}
                            </div>
                            {tool.description && (
                              <div className="truncate text-[10px] text-muted-foreground">
                                {tool.description}
                              </div>
                            )}
                          </div>
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            className="h-6 shrink-0 px-2 text-[10px]"
                            onClick={() => void onInvokeMcpTool(server.id, tool.name)}
                          >
                            <Play className="size-2.5" />
                            调用
                          </Button>
                        </div>
                      ))}
                    </div>
                  )}
                </CardContent>
              </Card>
            ))}
          </div>
        )}
      </div>
    </aside>
  );
}
