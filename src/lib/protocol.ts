export type PrincipalKind = "human" | "personal_agent";
export type PrincipalStatus = "online" | "idle" | "offline";

export interface Principal {
  id: string;
  kind: PrincipalKind;
  ownerHumanId: string | null;
  displayName: string;
  handle: string;
  avatarUrl: string | null;
  workspaceId: string;
  status: PrincipalStatus;
  createdAt: string;
  updatedAt: string;
}

export type ConversationKind = "agent_dm" | "human_dm" | "group";

export interface Conversation {
  id: string;
  kind: ConversationKind;
  title: string;
  createdBy: string;
  lastMessageId: string | null;
  lastActivityAt: string;
  createdAt: string;
  memberIds: string[];
}

export type MessageType = "text" | "markdown" | "approval_card" | "a2a_task" | "system";
export type DeliveryState = "local_pending" | "sent" | "delivered" | "failed";

export interface MessageEnvelope {
  id: string;
  clientMsgId: string;
  conversationId: string;
  senderPrincipalId: string;
  onBehalfOfHumanId: string | null;
  replyToMessageId: string | null;
  msgType: MessageType;
  content: Record<string, unknown>;
  serverSeq: number | null;
  deliveryState: DeliveryState;
  createdAt: string;
}

export type OutboxStatus = "queued" | "in_flight" | "acked" | "failed";

export interface OutboxItem {
  id: string;
  clientMsgId: string;
  conversationId: string;
  payload: Record<string, unknown>;
  status: OutboxStatus;
  retryCount: number;
  nextRetryAt: string | null;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface SyncCursor {
  scope: string;
  lastSeq: number;
  updatedAt: string;
}

export type SyncEventKind =
  | "principal_upserted"
  | "conversation_created"
  | "conversation_updated"
  | "message_created"
  | "approval_updated"
  | "presence_changed";

export interface SyncEvent {
  seq: number;
  eventType: SyncEventKind;
  conversationId: string | null;
  payload: Record<string, unknown>;
  createdAt: string;
}

export type RelayConnectionState =
  | "offline"
  | "connecting"
  | "connected"
  | "reconnecting"
  | "auth_failed";

export interface RelayConfigSummary {
  serverUrl: string;
  tokenRef: string;
  hasToken: boolean;
  autoConnect: boolean;
  updatedAt: string;
}

export interface SaveRelayConfigInput {
  serverUrl: string;
  autoConnect: boolean;
}

export interface SetRelayTokenInput {
  token: string;
}

export interface SyncStatusSnapshot {
  state: RelayConnectionState;
  serverUrl: string;
  lastSeq: number;
  outboxPendingCount: number;
  lastSyncedAt: string | null;
  lastError: string | null;
}

export interface CreateConversationInput {
  id?: string | null;
  kind: ConversationKind;
  title: string;
  createdBy: string;
  memberIds: string[];
}

export type ApprovalActionType = "send_message" | "mcp_tool_call" | "a2a_delegate";
export type ApprovalStatus =
  | "pending"
  | "approved"
  | "edited_approved"
  | "rejected"
  | "auto_approved"
  | "expired"
  | "executed"
  | "failed";
export type ApprovalDecisionKind = "approve" | "edit_and_send" | "reject";

export interface ApprovalRequest {
  id: string;
  conversationId: string;
  messageId: string | null;
  agentPrincipalId: string;
  actionType: ApprovalActionType;
  targetSummary: string;
  payload: Record<string, unknown>;
  editedPayload: Record<string, unknown> | null;
  executionResult: Record<string, unknown> | null;
  rationale: string;
  status: ApprovalStatus;
  matchedRuleId: string | null;
  decidedAt: string | null;
  createdAt: string;
}

export interface ApprovalDecisionInput {
  approvalId: string;
  decision: ApprovalDecisionKind;
  editedPayload: Record<string, unknown> | null;
  rememberRule: boolean;
  ruleName: string | null;
}

export type DelegationDecision = "allow" | "deny";

export interface DelegationRule {
  id: string;
  ownerHumanId: string;
  name: string;
  actionType: ApprovalActionType;
  scope: Record<string, unknown>;
  decision: DelegationDecision;
  enabled: boolean;
  hitCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface ToggleDelegationRuleInput {
  ruleId: string;
  enabled: boolean;
}

export interface DeleteDelegationRuleInput {
  ruleId: string;
}

export interface ProposalOutcome {
  approval: ApprovalRequest;
  autoApproved: boolean;
  cardMessage: MessageEnvelope | null;
  emittedMessage: MessageEnvelope | null;
  toolOutput: Record<string, unknown> | null;
}

export type A2aTaskStatus =
  | "submitted"
  | "working"
  | "waiting_approval"
  | "input_required"
  | "completed"
  | "rejected"
  | "failed";

export interface AgentCapabilityCard {
  agentId: string;
  name: string;
  description: string;
  capabilities: string[];
  protocolVersion: string;
  localOnly: boolean;
}

export interface A2aTask {
  id: string;
  initiatorPrincipalId: string;
  targetAgentId: string;
  conversationId: string | null;
  title: string;
  status: A2aTaskStatus;
  summary: string | null;
  approvalRequestId: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface A2aDelegateInput {
  targetConversationId: string;
  targetAgentId: string;
  instruction: string;
  draftText?: string | null;
}

export interface A2aDelegateOutput {
  task: A2aTask;
  approval: ApprovalRequest | null;
  emittedMessage: MessageEnvelope | null;
  autoApproved: boolean;
}

export type LlmProviderKind = "openai_compatible" | "anthropic";

export interface AgentConfigSummary {
  id: string;
  principalId: string;
  providerKind: LlmProviderKind;
  baseUrl: string | null;
  modelName: string;
  apiKeyRef: string;
  hasApiKey: boolean;
  systemPrompt: string;
  temperature: number;
  isDefault: boolean;
  updatedAt: string;
}

export interface SaveAgentConfigInput {
  principalId: string;
  providerKind: LlmProviderKind;
  baseUrl: string | null;
  modelName: string;
  systemPrompt: string;
  temperature: number;
}

export interface SetApiKeyInput {
  principalId: string;
  apiKey: string;
}

export interface DeleteApiKeyInput {
  principalId: string;
}

export interface AgentChatInput {
  conversationId: string;
  text: string;
}

export interface AgentChatStartOutput {
  turnId: string;
  userMessage: MessageEnvelope;
}

export type AgentStreamEventKind = "started" | "delta" | "completed" | "error";

export interface AgentStreamEvent {
  turnId: string;
  conversationId: string;
  kind: AgentStreamEventKind;
  delta: string | null;
  message: MessageEnvelope | null;
  error: string | null;
  errorCode: string | null;
}

export type McpTransport = "stdio" | "http";
export type McpToolPolicy = "require_approval" | "read_only_auto";

export interface McpToolInfo {
  name: string;
  description: string | null;
  inputSchema: Record<string, unknown>;
  readOnly?: boolean;
}

export interface McpServerSummary {
  id: string;
  name: string;
  transport: McpTransport;
  commandOrUrl: string;
  args: string[];
  defaultToolPolicy: McpToolPolicy;
  enabled: boolean;
  status: string;
  tokenRef: string | null;
  hasAuthToken: boolean;
  tools: McpToolInfo[];
  lastError: string | null;
}

export interface SaveMcpServerInput {
  id?: string | null;
  name: string;
  transport: McpTransport;
  commandOrUrl: string;
  args: string[];
  defaultToolPolicy: McpToolPolicy;
  enabled: boolean;
  trustedStdio?: boolean;
}

export interface DeleteMcpServerInput {
  serverId: string;
}

export interface SetMcpTokenInput {
  serverId: string;
  token: string;
}

export interface DeleteMcpTokenInput {
  serverId: string;
}

export interface McpToolCallInput {
  serverId: string;
  toolName: string;
  arguments: Record<string, unknown>;
  conversationId: string;
  rationale?: string | null;
}

export interface WorkbenchSnapshot {
  workspaceName: string;
  currentHuman: Principal;
  personalAgent: Principal;
  principals: Principal[];
  conversations: Conversation[];
  messagesByConversation: Record<string, MessageEnvelope[]>;
  approvals: ApprovalRequest[];
  delegationRules: DelegationRule[];
  agentConfig: AgentConfigSummary | null;
  mcpServers: McpServerSummary[];
  syncCursor: SyncCursor;
  outboxPendingCount: number;
  relayConfig: RelayConfigSummary;
  syncStatus: SyncStatusSnapshot;
  activeTasks: A2aTask[];
  agentCards: AgentCapabilityCard[];
}

export interface SendMessageInput {
  conversationId: string;
  senderPrincipalId: string;
  text: string;
  replyToMessageId: string | null;
}

export interface SendMessageOutput {
  message: MessageEnvelope;
  outboxItem: OutboxItem | null;
}

export interface ApprovalDecisionOutput {
  approval: ApprovalRequest;
  createdRule: DelegationRule | null;
  emittedMessage: MessageEnvelope | null;
  toolOutput: Record<string, unknown> | null;
}
