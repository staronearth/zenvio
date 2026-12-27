import {
  Check,
  KeyRound,
  Plug,
  Plus,
  RefreshCw,
  Server,
  ShieldCheck,
  Terminal,
  Trash2,
  Unplug,
  Wrench,
  X,
} from "lucide-react";
import { useState } from "react";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { Textarea } from "@/components/ui/textarea";
import type {
  AgentConfigSummary,
  DeleteApiKeyInput,
  DeleteMcpServerInput,
  DeleteMcpTokenInput,
  LlmProviderKind,
  McpServerSummary,
  McpToolPolicy,
  McpTransport,
  RelayConfigSummary,
  SaveAgentConfigInput,
  SaveMcpServerInput,
  SaveRelayConfigInput,
  SetApiKeyInput,
  SetMcpTokenInput,
  SetRelayTokenInput,
  SyncStatusSnapshot,
} from "@/lib/protocol";
import { parseCommandArgs } from "@/lib/tauri";
import { cn } from "@/lib/utils";

interface ModelSettingsDialogProps {
  open: boolean;
  initialTab?: "model" | "relay" | "mcp";
  config: AgentConfigSummary | null;
  relayConfig: RelayConfigSummary;
  syncStatus: SyncStatusSnapshot;
  mcpServers: McpServerSummary[];
  principalId: string;
  onClose: () => void;
  onSaveConfig: (input: SaveAgentConfigInput) => Promise<void>;
  onSetApiKey: (input: SetApiKeyInput) => Promise<void>;
  onDeleteApiKey: (input: DeleteApiKeyInput) => Promise<void>;
  onSaveRelayConfig: (input: SaveRelayConfigInput) => Promise<void>;
  onSetRelayToken: (input: SetRelayTokenInput) => Promise<void>;
  onDeleteRelayToken: () => Promise<void>;
  onConnectSync: () => Promise<void>;
  onDisconnectSync: () => Promise<void>;
  onTriggerSync: () => Promise<void>;
  onSaveMcpServer: (input: SaveMcpServerInput) => Promise<void>;
  onDeleteMcpServer: (input: DeleteMcpServerInput) => Promise<void>;
  onSetMcpToken: (input: SetMcpTokenInput) => Promise<void>;
  onDeleteMcpToken: (input: DeleteMcpTokenInput) => Promise<void>;
  onRefreshMcpTools: (serverId: string) => Promise<void>;
}

const providerDefaults: Record<LlmProviderKind, { baseUrl: string; modelName: string }> = {
  openai_compatible: {
    baseUrl: "https://api.openai.com/v1",
    modelName: "gpt-4.1-mini",
  },
  anthropic: {
    baseUrl: "https://api.anthropic.com",
    modelName: "claude-sonnet-4-20250514",
  },
};

const syncStateBadge: Record<
  SyncStatusSnapshot["state"],
  { label: string; variant: "approved" | "pending" | "rejected" | "secondary" }
> = {
  connected: { label: "已连接", variant: "approved" },
  connecting: { label: "连接中", variant: "pending" },
  reconnecting: { label: "重连中", variant: "pending" },
  auth_failed: { label: "认证失败", variant: "rejected" },
  offline: { label: "离线本地", variant: "secondary" },
};

export function ModelSettingsDialog({
  open,
  initialTab = "model",
  config,
  relayConfig,
  syncStatus,
  mcpServers,
  principalId,
  onClose,
  onSaveConfig,
  onSetApiKey,
  onDeleteApiKey,
  onSaveRelayConfig,
  onSetRelayToken,
  onDeleteRelayToken,
  onConnectSync,
  onDisconnectSync,
  onTriggerSync,
  onSaveMcpServer,
  onDeleteMcpServer,
  onSetMcpToken,
  onDeleteMcpToken,
  onRefreshMcpTools,
}: ModelSettingsDialogProps) {
  const [tab, setTab] = useState<"model" | "relay" | "mcp">(initialTab);
  const [providerKind, setProviderKind] = useState<LlmProviderKind>(
    config?.providerKind ?? "openai_compatible",
  );
  const [baseUrl, setBaseUrl] = useState(
    config?.baseUrl ?? providerDefaults.openai_compatible.baseUrl,
  );
  const [modelName, setModelName] = useState(
    config?.modelName ?? providerDefaults.openai_compatible.modelName,
  );
  const [temperature, setTemperature] = useState(String(config?.temperature ?? 0.3));
  const [systemPrompt, setSystemPrompt] = useState(config?.systemPrompt ?? "");
  const [apiKeyDraft, setApiKeyDraft] = useState("");
  const [savingConfig, setSavingConfig] = useState(false);
  const [savingKey, setSavingKey] = useState(false);

  const [serverUrl, setServerUrl] = useState(relayConfig.serverUrl);
  const [autoConnect, setAutoConnect] = useState(relayConfig.autoConnect);
  const [relayTokenDraft, setRelayTokenDraft] = useState("");
  const [savingRelay, setSavingRelay] = useState(false);
  const [syncBusy, setSyncBusy] = useState(false);

  // MCP add form state
  const [mcpName, setMcpName] = useState("");
  const [mcpTransport, setMcpTransport] = useState<McpTransport>("stdio");
  const [mcpCommandOrUrl, setMcpCommandOrUrl] = useState("");
  const [mcpArgsText, setMcpArgsText] = useState("");
  const [mcpPolicy, setMcpPolicy] = useState<McpToolPolicy>("require_approval");
  const [mcpTrustedStdio, setMcpTrustedStdio] = useState(false);
  const [mcpTokenDrafts, setMcpTokenDrafts] = useState<Record<string, string>>({});
  const [mcpBusy, setMcpBusy] = useState(false);

  const [feedback, setFeedback] = useState<{ kind: "ok" | "err"; text: string } | null>(null);

  if (!open) return null;

  const statusMeta = syncStateBadge[syncStatus.state];
  const isConnectedOrConnecting =
    syncStatus.state === "connected" ||
    syncStatus.state === "connecting" ||
    syncStatus.state === "reconnecting";

  const handleProviderSwitch = (next: LlmProviderKind) => {
    setProviderKind(next);
    const prevDefaults = providerDefaults[providerKind];
    const nextDefaults = providerDefaults[next];
    if (!baseUrl.trim() || baseUrl.trim() === prevDefaults.baseUrl) {
      setBaseUrl(nextDefaults.baseUrl);
    }
    if (!modelName.trim() || modelName.trim() === prevDefaults.modelName) {
      setModelName(nextDefaults.modelName);
    }
  };

  const handleSaveConfig = async () => {
    setSavingConfig(true);
    setFeedback(null);
    try {
      const parsedTemp = Number.parseFloat(temperature);
      await onSaveConfig({
        principalId,
        providerKind,
        baseUrl: baseUrl.trim() || null,
        modelName: modelName.trim(),
        systemPrompt: systemPrompt.trim(),
        temperature: Number.isFinite(parsedTemp) ? Math.min(2, Math.max(0, parsedTemp)) : 0.3,
      });
      setFeedback({ kind: "ok", text: "模型参数已保存至本地 SQLite（不含任何明文密钥）。" });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setSavingConfig(false);
    }
  };

  const handleSaveKey = async () => {
    const trimmed = apiKeyDraft.trim();
    if (!trimmed) return;
    setSavingKey(true);
    setFeedback(null);
    try {
      await onSetApiKey({ principalId, apiKey: trimmed });
      setApiKeyDraft("");
      setFeedback({ kind: "ok", text: "API Key 已安全写入系统钥匙串（OS Keyring）。" });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setSavingKey(false);
    }
  };

  const handleDeleteKey = async () => {
    setSavingKey(true);
    setFeedback(null);
    try {
      await onDeleteApiKey({ principalId });
      setApiKeyDraft("");
      setFeedback({ kind: "ok", text: "已从系统钥匙串清除该 API Key。" });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setSavingKey(false);
    }
  };

  const handleSaveRelay = async () => {
    setSavingRelay(true);
    setFeedback(null);
    try {
      await onSaveRelayConfig({ serverUrl: serverUrl.trim(), autoConnect });
      setFeedback({ kind: "ok", text: "中继服务地址已保存至本地 SQLite。" });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setSavingRelay(false);
    }
  };

  const handleSaveRelayToken = async () => {
    const trimmed = relayTokenDraft.trim();
    if (!trimmed) return;
    setSavingRelay(true);
    setFeedback(null);
    try {
      await onSetRelayToken({ token: trimmed });
      setRelayTokenDraft("");
      setFeedback({ kind: "ok", text: "工作区 Token 已写入系统钥匙串（OS Keyring）。" });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setSavingRelay(false);
    }
  };

  const handleDeleteRelayToken = async () => {
    setSavingRelay(true);
    setFeedback(null);
    try {
      await onDeleteRelayToken();
      setRelayTokenDraft("");
      setFeedback({ kind: "ok", text: "已从系统钥匙串清除工作区 Token。" });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setSavingRelay(false);
    }
  };

  const runSyncAction = async (fn: () => Promise<void>, okText: string) => {
    setSyncBusy(true);
    setFeedback(null);
    try {
      await fn();
      setFeedback({ kind: "ok", text: okText });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setSyncBusy(false);
    }
  };

  const handleAddMcp = async () => {
    if (!mcpName.trim() || !mcpCommandOrUrl.trim()) return;
    setMcpBusy(true);
    setFeedback(null);
    try {
      const args = parseCommandArgs(mcpArgsText);
      await onSaveMcpServer({
        name: mcpName.trim(),
        transport: mcpTransport,
        commandOrUrl: mcpCommandOrUrl.trim(),
        args: mcpTransport === "stdio" ? args : [],
        defaultToolPolicy: mcpPolicy,
        enabled: true,
        trustedStdio: mcpTransport === "stdio" ? mcpTrustedStdio : false,
      });
      setMcpName("");
      setMcpCommandOrUrl("");
      setMcpArgsText("");
      setMcpTrustedStdio(false);
      setFeedback({ kind: "ok", text: "已保存 MCP 服务配置。" });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setMcpBusy(false);
    }
  };

  const runMcpAction = async (fn: () => Promise<void>, okText: string) => {
    setMcpBusy(true);
    setFeedback(null);
    try {
      await fn();
      setFeedback({ kind: "ok", text: okText });
    } catch (err) {
      setFeedback({
        kind: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setMcpBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/30 p-4 backdrop-blur-[1px]"
      role="dialog"
      aria-modal="true"
      aria-label="Zenvio 工作台设置"
    >
      <div className="w-full max-w-xl rounded-2xl border border-border bg-card shadow-lg">
        {/* Header */}
        <div className="flex items-center justify-between px-5 pt-4 pb-3">
          <div>
            <h2 className="text-sm font-semibold text-foreground">工作台设置</h2>
            <p className="mt-0.5 text-[11px] text-muted-foreground">
              管理个人静使模型、中继同步服务、MCP 工具与系统钥匙串凭据
            </p>
          </div>
          <Button type="button" variant="ghost" size="icon" onClick={onClose} aria-label="关闭">
            <X />
          </Button>
        </div>

        {/* Settings Tabs */}
        <div className="px-5 pb-3">
          <div className="grid grid-cols-3 rounded-lg bg-muted p-0.5 text-xs">
            <button
              type="button"
              onClick={() => {
                setTab("model");
                setFeedback(null);
              }}
              className={cn(
                "flex items-center justify-center gap-1.5 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
                tab === "model"
                  ? "bg-card text-foreground shadow-2xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <KeyRound className="size-3.5" />
              模型与静使
            </button>
            <button
              type="button"
              onClick={() => {
                setTab("relay");
                setFeedback(null);
              }}
              className={cn(
                "flex items-center justify-center gap-1.5 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
                tab === "relay"
                  ? "bg-card text-foreground shadow-2xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Server className="size-3.5" />
              中继与同步
            </button>
            <button
              type="button"
              onClick={() => {
                setTab("mcp");
                setFeedback(null);
              }}
              className={cn(
                "flex items-center justify-center gap-1.5 rounded-md py-1.5 font-medium transition-colors cursor-pointer",
                tab === "mcp"
                  ? "bg-card text-foreground shadow-2xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Wrench className="size-3.5" />
              MCP 工具
            </button>
          </div>
        </div>

        <Separator />

        <div className="max-h-[72vh] space-y-4 overflow-y-auto px-5 py-4">
          {tab === "model" && (
            <>
              <div className="space-y-1.5">
                <span className="text-xs font-medium text-foreground">模型协议</span>
                <div className="grid grid-cols-2 gap-2">
                  <button
                    type="button"
                    onClick={() => handleProviderSwitch("openai_compatible")}
                    className={cn(
                      "rounded-xl border px-3 py-2.5 text-left transition-colors cursor-pointer",
                      providerKind === "openai_compatible"
                        ? "border-primary bg-accent/60"
                        : "border-border hover:bg-muted/50",
                    )}
                  >
                    <div className="text-xs font-semibold text-foreground">OpenAI 兼容</div>
                    <div className="mt-0.5 text-[10.5px] text-muted-foreground">
                      OpenAI / DeepSeek / OpenRouter / Ollama
                    </div>
                  </button>
                  <button
                    type="button"
                    onClick={() => handleProviderSwitch("anthropic")}
                    className={cn(
                      "rounded-xl border px-3 py-2.5 text-left transition-colors cursor-pointer",
                      providerKind === "anthropic"
                        ? "border-primary bg-accent/60"
                        : "border-border hover:bg-muted/50",
                    )}
                  >
                    <div className="text-xs font-semibold text-foreground">Anthropic 直连</div>
                    <div className="mt-0.5 text-[10.5px] text-muted-foreground">
                      Anthropic Messages API (Claude)
                    </div>
                  </button>
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <label className="space-y-1">
                  <span className="text-[11px] font-medium text-muted-foreground">Base URL</span>
                  <Input
                    value={baseUrl}
                    onChange={(e) => setBaseUrl(e.target.value)}
                    placeholder={providerDefaults[providerKind].baseUrl}
                  />
                </label>
                <label className="space-y-1">
                  <span className="text-[11px] font-medium text-muted-foreground">模型名称</span>
                  <Input
                    value={modelName}
                    onChange={(e) => setModelName(e.target.value)}
                    placeholder={providerDefaults[providerKind].modelName}
                  />
                </label>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <label className="space-y-1">
                  <span className="text-[11px] font-medium text-muted-foreground">
                    Temperature (0 - 2)
                  </span>
                  <Input
                    type="number"
                    step="0.1"
                    min="0"
                    max="2"
                    value={temperature}
                    onChange={(e) => setTemperature(e.target.value)}
                  />
                </label>
                <div className="sm:col-span-2 flex items-end justify-end">
                  <Button
                    type="button"
                    disabled={savingConfig || !modelName.trim()}
                    onClick={() => void handleSaveConfig()}
                  >
                    <Check />
                    保存模型配置
                  </Button>
                </div>
              </div>

              <label className="block space-y-1">
                <span className="text-[11px] font-medium text-muted-foreground">
                  System Prompt（个人静使行为准则）
                </span>
                <Textarea
                  value={systemPrompt}
                  onChange={(e) => setSystemPrompt(e.target.value)}
                  rows={3}
                  placeholder="定义个人静使的语气、职责与汇报风格..."
                />
              </label>

              <Separator />

              <div className="space-y-2.5 rounded-xl border border-border bg-muted/30 p-3.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
                    <KeyRound className="size-3.5 text-slate-600" />
                    API Key（OS Keyring 安全隔离）
                  </div>
                  <Badge variant={config?.hasApiKey ? "approved" : "pending"}>
                    {config?.hasApiKey ? "已配置" : "未配置"}
                  </Badge>
                </div>

                <div className="flex items-center gap-2">
                  <Input
                    type="password"
                    autoComplete="off"
                    value={apiKeyDraft}
                    onChange={(e) => setApiKeyDraft(e.target.value)}
                    placeholder={
                      config?.hasApiKey
                        ? "已安全存储（输入新密钥可覆盖，不会回显旧密钥）"
                        : "输入 API Key，保存至系统钥匙串..."
                    }
                  />
                  <Button
                    type="button"
                    size="sm"
                    disabled={savingKey || !apiKeyDraft.trim()}
                    onClick={() => void handleSaveKey()}
                  >
                    <ShieldCheck />
                    保存密钥
                  </Button>
                  {config?.hasApiKey && (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={savingKey}
                      onClick={() => void handleDeleteKey()}
                      className="text-rose-700 hover:bg-rose-50 hover:text-rose-800"
                    >
                      <Trash2 />
                      清除
                    </Button>
                  )}
                </div>

                <p className="text-[10.5px] leading-relaxed text-muted-foreground">
                  Keyring 槽位：
                  <span className="font-mono text-foreground/80">
                    {config?.apiKeyRef ?? "zenvio:keyring:llm:default"}
                  </span>
                  。明文密钥永不写入 SQLite、日志或前端存储。
                </p>
              </div>
            </>
          )}

          {tab === "relay" && (
            <>
              <div className="rounded-xl border border-border bg-muted/30 p-3.5 space-y-2.5">
                <div className="flex items-center justify-between">
                  <span className="text-xs font-semibold text-foreground">当前同步状态</span>
                  <Badge variant={statusMeta.variant}>{statusMeta.label}</Badge>
                </div>
                <div className="grid grid-cols-2 gap-2 text-[11px] text-muted-foreground">
                  <div>
                    同步游标：
                    <span className="font-mono text-foreground">seq #{syncStatus.lastSeq}</span>
                  </div>
                  <div>
                    Outbox 队列：
                    <span className="font-mono text-foreground">
                      {syncStatus.outboxPendingCount} 待同步
                    </span>
                  </div>
                </div>
                {syncStatus.lastError && (
                  <p className="rounded-lg bg-rose-50 px-2.5 py-1.5 text-[11px] text-rose-800">
                    {syncStatus.lastError}
                  </p>
                )}
                <div className="flex flex-wrap items-center gap-2 pt-1">
                  {isConnectedOrConnecting ? (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={syncBusy}
                      onClick={() =>
                        void runSyncAction(onDisconnectSync, "已断开中继连接，切回本地离线模式。")
                      }
                    >
                      <Unplug />
                      断开连接
                    </Button>
                  ) : (
                    <Button
                      type="button"
                      size="sm"
                      disabled={syncBusy}
                      onClick={() =>
                        void runSyncAction(onConnectSync, "已发起中继实时连接与增量同步。")
                      }
                    >
                      <Plug />
                      连接中继
                    </Button>
                  )}
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={syncBusy}
                    onClick={() =>
                      void runSyncAction(onTriggerSync, "已完成 Outbox 刷新与增量同步。")
                    }
                  >
                    <RefreshCw />
                    立即同步
                  </Button>
                </div>
              </div>

              <div className="space-y-2.5">
                <label className="block space-y-1">
                  <span className="text-[11px] font-medium text-muted-foreground">
                    中继服务地址（zenvio-server）
                  </span>
                  <Input
                    value={serverUrl}
                    onChange={(e) => setServerUrl(e.target.value)}
                    placeholder="http://127.0.0.1:8787"
                  />
                </label>

                <div className="flex items-center justify-between">
                  <label className="flex items-center gap-2 text-xs text-muted-foreground cursor-pointer select-none">
                    <input
                      type="checkbox"
                      checked={autoConnect}
                      onChange={(e) => setAutoConnect(e.target.checked)}
                      className="size-3.5 rounded border-input accent-slate-800"
                    />
                    <span>启动桌面端时自动连接中继</span>
                  </label>
                  <Button
                    type="button"
                    size="sm"
                    disabled={savingRelay || !serverUrl.trim()}
                    onClick={() => void handleSaveRelay()}
                  >
                    <Check />
                    保存地址
                  </Button>
                </div>
              </div>

              <Separator />

              <div className="space-y-2.5 rounded-xl border border-border bg-muted/30 p-3.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
                    <KeyRound className="size-3.5 text-slate-600" />
                    Workspace Token（OS Keyring）
                  </div>
                  <Badge variant={relayConfig.hasToken ? "approved" : "pending"}>
                    {relayConfig.hasToken ? "已配置" : "未配置"}
                  </Badge>
                </div>

                <div className="flex items-center gap-2">
                  <Input
                    type="password"
                    autoComplete="off"
                    value={relayTokenDraft}
                    onChange={(e) => setRelayTokenDraft(e.target.value)}
                    placeholder={
                      relayConfig.hasToken
                        ? "已安全存储（输入新 Token 可覆盖）"
                        : "输入工作区 Token（本地开发默认 zenvio-dev-token）"
                    }
                  />
                  <Button
                    type="button"
                    size="sm"
                    disabled={savingRelay || !relayTokenDraft.trim()}
                    onClick={() => void handleSaveRelayToken()}
                  >
                    <ShieldCheck />
                    保存
                  </Button>
                  {relayConfig.hasToken && (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={savingRelay}
                      onClick={() => void handleDeleteRelayToken()}
                      className="text-rose-700 hover:bg-rose-50 hover:text-rose-800"
                    >
                      <Trash2 />
                      清除
                    </Button>
                  )}
                </div>

                <p className="text-[10.5px] leading-relaxed text-muted-foreground">
                  Keyring 槽位：
                  <span className="font-mono text-foreground/80">{relayConfig.tokenRef}</span>
                  。Token 仅用于 REST / WebSocket Bearer 鉴权，绝不写入 SQLite 或日志。
                </p>
              </div>
            </>
          )}

          {tab === "mcp" && (
            <>
              {/* Add MCP Server Form */}
              <div className="space-y-3 rounded-xl border border-border bg-muted/30 p-3.5">
                <div className="text-xs font-semibold text-foreground">新增 MCP 服务</div>
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  <Input
                    value={mcpName}
                    onChange={(e) => setMcpName(e.target.value)}
                    placeholder="服务名称（如 github-mcp）"
                  />
                  <div className="grid grid-cols-2 rounded-lg bg-muted p-0.5 text-[11px]">
                    <button
                      type="button"
                      onClick={() => setMcpTransport("stdio")}
                      className={cn(
                        "rounded-md py-1 font-medium cursor-pointer",
                        mcpTransport === "stdio"
                          ? "bg-card text-foreground shadow-2xs"
                          : "text-muted-foreground",
                      )}
                    >
                      stdio
                    </button>
                    <button
                      type="button"
                      onClick={() => setMcpTransport("http")}
                      className={cn(
                        "rounded-md py-1 font-medium cursor-pointer",
                        mcpTransport === "http"
                          ? "bg-card text-foreground shadow-2xs"
                          : "text-muted-foreground",
                      )}
                    >
                      HTTP
                    </button>
                  </div>
                </div>

                <Input
                  value={mcpCommandOrUrl}
                  onChange={(e) => setMcpCommandOrUrl(e.target.value)}
                  placeholder={
                    mcpTransport === "stdio"
                      ? "启动命令（如 npx 或 node）"
                      : "HTTP JSON-RPC 端点（如 https://mcp.internal/rpc）"
                  }
                />

                {mcpTransport === "stdio" && (
                  <>
                    <Input
                      value={mcpArgsText}
                      onChange={(e) => setMcpArgsText(e.target.value)}
                      placeholder='命令参数（支持引号包裹含空格路径，如 "/path/with spaces/mcp.py" --flag）'
                    />
                    <label className="flex items-center gap-2 text-[11px] text-muted-foreground cursor-pointer select-none">
                      <input
                        type="checkbox"
                        checked={mcpTrustedStdio}
                        onChange={(e) => setMcpTrustedStdio(e.target.checked)}
                        className="size-3.5 rounded border-input accent-slate-800"
                      />
                      <span>我确认信任该本地 stdio 命令并在受限环境变量下启动</span>
                    </label>
                  </>
                )}

                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2 text-[11px]">
                    <span className="text-muted-foreground">默认策略：</span>
                    <select
                      value={mcpPolicy}
                      onChange={(e) => setMcpPolicy(e.target.value as McpToolPolicy)}
                      className="rounded-md border border-input bg-card px-2 py-1 text-[11px] text-foreground"
                    >
                      <option value="require_approval">默认需审批</option>
                      <option value="read_only_auto">只读自动放行</option>
                    </select>
                  </div>
                  <Button
                    type="button"
                    size="sm"
                    disabled={
                      mcpBusy ||
                      !mcpName.trim() ||
                      !mcpCommandOrUrl.trim() ||
                      (mcpTransport === "stdio" && !mcpTrustedStdio)
                    }
                    onClick={() => void handleAddMcp()}
                  >
                    <Plus />
                    添加服务
                  </Button>
                </div>
              </div>

              {/* Existing MCP Servers */}
              <div className="space-y-2.5">
                {mcpServers.map((server) => (
                  <div
                    key={server.id}
                    className="rounded-xl border border-border bg-card p-3 space-y-2 text-[11px]"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5 font-semibold text-foreground">
                        <Terminal className="size-3.5 text-slate-600" />
                        <span>{server.name}</span>
                        <Badge variant="outline" className="uppercase text-[10px]">
                          {server.transport}
                        </Badge>
                      </div>
                      <div className="flex items-center gap-1">
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          disabled={mcpBusy}
                          onClick={() =>
                            void runMcpAction(
                              () => onRefreshMcpTools(server.id),
                              `已刷新 ${server.name} 工具列表。`,
                            )
                          }
                        >
                          <RefreshCw className="size-3" />
                          刷新
                        </Button>
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          disabled={mcpBusy}
                          onClick={() =>
                            void runMcpAction(
                              () => onDeleteMcpServer({ serverId: server.id }),
                              `已移除 MCP 服务 ${server.name}。`,
                            )
                          }
                          className="text-rose-700 hover:bg-rose-50 hover:text-rose-800"
                        >
                          <Trash2 className="size-3" />
                        </Button>
                      </div>
                    </div>

                    <div className="truncate font-mono text-[10.5px] text-muted-foreground">
                      {server.commandOrUrl}
                      {server.args.length > 0 ? ` ${server.args.join(" ")}` : ""}
                    </div>

                    {server.transport === "http" && (
                      <div className="flex items-center gap-2 pt-1">
                        <Input
                          type="password"
                          autoComplete="off"
                          value={mcpTokenDrafts[server.id] ?? ""}
                          onChange={(e) =>
                            setMcpTokenDrafts((prev) => ({
                              ...prev,
                              [server.id]: e.target.value,
                            }))
                          }
                          placeholder={
                            server.hasAuthToken
                              ? "HTTP Token 已存于 OS Keyring（输入新值覆盖）"
                              : "可选 HTTP Bearer Token（存入 OS Keyring）"
                          }
                          className="h-7 text-[11px]"
                        />
                        <Button
                          type="button"
                          size="sm"
                          disabled={mcpBusy || !(mcpTokenDrafts[server.id] ?? "").trim()}
                          onClick={() =>
                            void runMcpAction(async () => {
                              await onSetMcpToken({
                                serverId: server.id,
                                token: (mcpTokenDrafts[server.id] ?? "").trim(),
                              });
                              setMcpTokenDrafts((prev) => ({ ...prev, [server.id]: "" }));
                            }, `已将 ${server.name} HTTP Token 写入 OS Keyring。`)
                          }
                        >
                          存密钥
                        </Button>
                        {server.hasAuthToken && (
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            disabled={mcpBusy}
                            onClick={() =>
                              void runMcpAction(
                                () => onDeleteMcpToken({ serverId: server.id }),
                                `已清除 ${server.name} HTTP Token。`,
                              )
                            }
                          >
                            清除
                          </Button>
                        )}
                      </div>
                    )}
                  </div>
                ))}
              </div>
            </>
          )}

          {feedback && (
            <div
              className={cn(
                "rounded-lg border px-3 py-2 text-xs",
                feedback.kind === "ok"
                  ? "border-emerald-200 bg-emerald-50 text-emerald-800"
                  : "border-rose-200 bg-rose-50 text-rose-800",
              )}
            >
              {feedback.text}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
