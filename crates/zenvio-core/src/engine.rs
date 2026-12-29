//! Core A2A Negotiation & Delegation Engine for Zenvio（静使）.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::RwLock;
use zenvio_protocol::{
    new_id, AuditEvent, AuditEventKind, AuthorizationMode, AuthorizationPolicy, CalendarEvent,
    DecisionAction, DecisionCard, DecisionCardStatus, EmployeeId, Envelope, EnvelopePayload,
    EnvelopeStatus, ExpectedAction, InlineNote, IntentKind, KnowledgeDoc, Matter, MatterStatus,
    PermissionLevel, ProtocolError, TimeSlot,
};

use crate::calendar::{attendee_has_conflict, find_common_free_slots};
use crate::directory::{Department, Employee, Organization};
use crate::kb::{search_recipient_knowledge, visible_docs_for_viewer};
use crate::llm::{build_default_gateway, ModelGateway, ParsedInstruction};
use crate::persistence::{MemoryStore, PersistenceError, PersistenceStore, WorkspaceState};
use crate::seed::{demo_day_start_utc, seed_demo_state};

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("employee not found: {0}")]
    EmployeeNotFound(String),
    #[error("matter not found: {0}")]
    MatterNotFound(String),
    #[error("decision card not found: {0}")]
    DecisionCardNotFound(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("persistence error: {0}")]
    Persistence(#[from] PersistenceError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingRequestInput {
    pub initiator_employee_id: EmployeeId,
    pub attendee_employee_ids: Vec<EmployeeId>,
    pub title: String,
    pub agenda: String,
    pub duration_minutes: u32,
    pub window_start: Option<DateTime<Utc>>,
    pub window_end: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InquiryRequestInput {
    pub initiator_employee_id: EmployeeId,
    pub target_employee_ids: Vec<EmployeeId>,
    pub topic: String,
    pub question: String,
    pub requested_level: Option<PermissionLevel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCommandInput {
    pub actor_employee_id: EmployeeId,
    pub instruction: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCommandResult {
    pub parsed: ParsedInstruction,
    pub matter: Matter,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolveDecisionInput {
    pub actor_employee_id: EmployeeId,
    pub decision_card_id: String,
    pub action: DecisionAction,
    pub reply: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddNoteInput {
    pub actor_employee_id: EmployeeId,
    pub matter_id: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateKnowledgeDocInput {
    pub owner_employee_id: EmployeeId,
    pub title: String,
    pub tags: Vec<String>,
    pub content: String,
    pub permission_level: PermissionLevel,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCalendarEventInput {
    pub owner_employee_id: EmployeeId,
    pub title: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub visibility: PermissionLevel,
    pub notes: Option<String>,
}

/// Complete employee-scoped dashboard payload for Tauri IPC and HTTP clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmployeeWorkspaceView {
    pub organization: Organization,
    pub current_employee: Employee,
    pub departments: Vec<Department>,
    pub colleagues: Vec<Employee>,
    pub policy: AuthorizationPolicy,
    pub pending_decisions: Vec<DecisionCard>,
    pub resolved_decisions: Vec<DecisionCard>,
    pub matters: Vec<Matter>,
    pub calendar_events: Vec<CalendarEvent>,
    pub knowledge_docs: Vec<KnowledgeDoc>,
    pub audit_events: Vec<AuditEvent>,
    pub model_provider: String,
}

pub struct ZenvioEngine {
    state: Arc<RwLock<WorkspaceState>>,
    gateway: Arc<dyn ModelGateway>,
    store: Arc<dyn PersistenceStore>,
}

impl ZenvioEngine {
    pub fn new_demo_in_memory() -> Self {
        Self {
            state: Arc::new(RwLock::new(seed_demo_state())),
            gateway: build_default_gateway(),
            store: Arc::new(MemoryStore),
        }
    }

    pub fn with_store_and_gateway(
        store: Arc<dyn PersistenceStore>,
        gateway: Arc<dyn ModelGateway>,
    ) -> Result<Self, EngineError> {
        let loaded = store.load()?;
        let state = match loaded {
            Some(s) if !s.employees.is_empty() => s,
            _ => {
                let seeded = seed_demo_state();
                store.save(&seeded)?;
                seeded
            }
        };
        Ok(Self {
            state: Arc::new(RwLock::new(state)),
            gateway,
            store,
        })
    }

    pub fn provider_name(&self) -> &str {
        self.gateway.provider_name()
    }

    pub async fn reset_demo_data(&self) -> Result<(), EngineError> {
        let mut st = self.state.write().await;
        *st = seed_demo_state();
        self.store.save(&st)?;
        Ok(())
    }

    /// Parse a natural-language goal via the unified Model Gateway and execute the matching A2A workflow.
    pub async fn execute_agent_command(
        &self,
        input: AgentCommandInput,
    ) -> Result<AgentCommandResult, EngineError> {
        if input.instruction.trim().is_empty() {
            return Err(EngineError::InvalidRequest("指令内容不能为空".into()));
        }

        let (actor, org_employees) = {
            let st = self.state.read().await;
            let actor = find_employee(&st, &input.actor_employee_id)?.clone();
            let org_emps: Vec<Employee> = st
                .employees
                .iter()
                .filter(|e| e.org_id == actor.org_id)
                .cloned()
                .collect();
            (actor, org_emps)
        };

        let parsed = self
            .gateway
            .parse_instruction(&actor, &input.instruction, &org_employees)
            .await;

        let matter = match parsed.intent {
            IntentKind::MeetingCoordination => {
                self.coordinate_meeting(MeetingRequestInput {
                    initiator_employee_id: actor.id,
                    attendee_employee_ids: parsed.target_employee_ids.clone(),
                    title: parsed.title.clone(),
                    agenda: parsed.goal.clone(),
                    duration_minutes: parsed.duration_minutes,
                    window_start: None,
                    window_end: None,
                })
                .await?
            }
            IntentKind::CrossDeptInquiry | IntentKind::ActionFollowUp => {
                self.inquire_cross_dept(InquiryRequestInput {
                    initiator_employee_id: actor.id,
                    target_employee_ids: parsed.target_employee_ids.clone(),
                    topic: parsed.title.clone(),
                    question: parsed.goal.clone(),
                    requested_level: Some(parsed.requested_permission),
                })
                .await?
            }
        };

        Ok(AgentCommandResult { parsed, matter })
    }

    /// Scenario 1: Meeting & Schedule Coordination end-to-end.
    pub async fn coordinate_meeting(
        &self,
        input: MeetingRequestInput,
    ) -> Result<Matter, EngineError> {
        if input.attendee_employee_ids.is_empty() {
            return Err(EngineError::InvalidRequest("请至少指定一位参会同事".into()));
        }
        if input.duration_minutes < 15 || input.duration_minutes > 240 {
            return Err(EngineError::InvalidRequest(
                "会议时长需在 15 至 240 分钟之间".into(),
            ));
        }

        let day_start = demo_day_start_utc();
        let window_start = input.window_start.unwrap_or(day_start);
        let window_end = input
            .window_end
            .unwrap_or_else(|| window_start + Duration::days(2));

        let mut st = self.state.write().await;
        let initiator = find_employee(&st, &input.initiator_employee_id)?.clone();

        // Validate all attendees exist & enforce Org isolation
        let mut attendees: Vec<Employee> = Vec::new();
        for att_id in &input.attendee_employee_ids {
            if att_id == &initiator.id {
                continue;
            }
            let target = find_employee(&st, att_id)?.clone();
            if target.org_id != initiator.org_id {
                let target_policy = st
                    .policies
                    .get(&target.id)
                    .cloned()
                    .unwrap_or_else(|| AuthorizationPolicy::balanced(&target.id));
                if !target_policy.cross_org_allowed {
                    let aud = AuditEvent::new(
                        initiator.org_id.clone(),
                        initiator.id.clone(),
                        Some(initiator.agent_id.clone()),
                        None,
                        None,
                        AuditEventKind::PermissionDenied,
                        PermissionLevel::Sensitive,
                        format!(
                            "拦截跨组织会议协调请求：{}({}) 试图联系外部租户 {}",
                            initiator.name, initiator.org_id, target.org_id
                        ),
                    );
                    st.audit_events.push(aud.clone());
                    self.store.append_audit(&aud)?;
                    self.store.save(&st)?;
                    return Err(EngineError::PermissionDenied(format!(
                        "跨组织权限隔离：禁止向外部租户员工 {} 发起 A2A 协商",
                        target.name
                    )));
                }
            }
            if !attendees.iter().any(|e| e.id == target.id) {
                attendees.push(target);
            }
        }

        if attendees.is_empty() {
            return Err(EngineError::InvalidRequest("参会人不能仅包含发起人本人".into()));
        }

        let mut all_participant_ids = vec![initiator.id.clone()];
        all_participant_ids.extend(attendees.iter().map(|a| a.id.clone()));

        // Check built-in calendars across all participants to find common free slots
        let common_slots = find_common_free_slots(
            &st.calendar_events,
            &all_participant_ids,
            window_start,
            window_end,
            input.duration_minutes,
            3,
        );
        let recommended_slot = common_slots.first().cloned();

        let mut matter = Matter::new(
            initiator.org_id.clone(),
            input.title.clone(),
            IntentKind::MeetingCoordination,
            input.agenda.clone(),
            initiator.id.clone(),
            all_participant_ids.clone(),
        );
        matter.transition_to(MatterStatus::Negotiating)?;

        let mut any_escalated = false;

        for target in &attendees {
            let same_org = target.org_id == initiator.org_id;
            let same_dept = target.department_id == initiator.department_id;
            let policy = st
                .policies
                .get(&target.id)
                .cloned()
                .unwrap_or_else(|| AuthorizationPolicy::balanced(&target.id));

            let has_conflict = match &recommended_slot {
                Some(slot) => attendee_has_conflict(&st.calendar_events, &target.id, slot),
                None => true,
            };

            let (mode, reason) = policy.evaluate_meeting_request(
                same_org,
                same_dept,
                input.duration_minutes,
                has_conflict,
                &input.agenda,
            )?;

            let mut env = Envelope::new(
                matter.id.clone(),
                initiator.org_id.clone(),
                initiator.id.clone(),
                initiator.agent_id.clone(),
                target.id.clone(),
                target.agent_id.clone(),
                IntentKind::MeetingCoordination,
                format!("协调「{}」（{}分钟）", input.title, input.duration_minutes),
                format!(
                    "发起人 {}（{}）请求协调会议；系统检索到 {} 个公共空闲时段。",
                    initiator.name,
                    initiator.department_name,
                    common_slots.len()
                ),
                Some(window_end),
                ExpectedAction::ConfirmMeeting,
                if same_dept {
                    PermissionLevel::Department
                } else {
                    PermissionLevel::Personal
                },
                EnvelopePayload::MeetingRequest {
                    title: input.title.clone(),
                    duration_minutes: input.duration_minutes,
                    window_start,
                    window_end,
                    agenda: input.agenda.clone(),
                    proposed_slots: common_slots.clone(),
                    required_attendees: all_participant_ids.clone(),
                },
            );
            env.authorization_mode = mode;
            env.transition_to(EnvelopeStatus::Dispatched)?;

            record_audit(
                &mut st,
                &self.store,
                AuditEvent::new(
                    initiator.org_id.clone(),
                    initiator.id.clone(),
                    Some(initiator.agent_id.clone()),
                    Some(matter.id.clone()),
                    Some(env.id.clone()),
                    AuditEventKind::EnvelopeDispatched,
                    env.permission_level,
                    format!(
                        "{} 向 {} 发出会议协商信封「{}」",
                        initiator.agent_name, target.agent_name, input.title
                    ),
                ),
            )?;

            match mode {
                AuthorizationMode::AutoReply => {
                    env.transition_to(EnvelopeStatus::AutoReplied)?;
                    env.transition_to(EnvelopeStatus::Completed)?;
                    let slot_desc = recommended_slot
                        .as_ref()
                        .map(format_slot_cn)
                        .unwrap_or_else(|| "待定".into());
                    env.response_summary = Some(format!(
                        "[Agent 静默确认] {}，已同意时段 {}",
                        reason, slot_desc
                    ));
                    record_audit(
                        &mut st,
                        &self.store,
                        AuditEvent::new(
                            target.org_id.clone(),
                            target.id.clone(),
                            Some(target.agent_id.clone()),
                            Some(matter.id.clone()),
                            Some(env.id.clone()),
                            AuditEventKind::AutoReplyExecuted,
                            env.permission_level,
                            format!("{} 自动确认会议「{}」：{}", target.agent_name, input.title, reason),
                        ),
                    )?;
                }
                AuthorizationMode::NeedsHumanConfirmation => {
                    any_escalated = true;
                    env.transition_to(EnvelopeStatus::EscalatedToHuman)?;
                    env.response_summary = Some(format!("[已转决策收件箱] {}", reason));

                    let slot_hint = recommended_slot
                        .as_ref()
                        .map(|s| format!("建议公共空闲时段：{}", format_slot_cn(s)))
                        .unwrap_or_else(|| "当前窗口无公共空闲时段，请建议改期时间".into());

                    let card = DecisionCard {
                        id: new_id("dec"),
                        org_id: target.org_id.clone(),
                        matter_id: matter.id.clone(),
                        envelope_id: env.id.clone(),
                        recipient_employee_id: target.id.clone(),
                        requester_employee_id: initiator.id.clone(),
                        requester_name: format!("{}（{}）", initiator.name, initiator.department_name),
                        intent: IntentKind::MeetingCoordination,
                        title: format!("会议确认：{}", input.title),
                        summary: format!(
                            "议题：{}（时长 {} 分钟）。{}",
                            input.agenda, input.duration_minutes, slot_hint
                        ),
                        reason_for_escalation: reason.clone(),
                        proposed_response: Some(format!("同意按建议时段参加「{}」", input.title)),
                        proposed_slot: recommended_slot.clone(),
                        permission_level: env.permission_level,
                        status: DecisionCardStatus::Pending,
                        human_reply: None,
                        created_at: Utc::now(),
                        resolved_at: None,
                    };
                    st.decision_cards.push(card);

                    record_audit(
                        &mut st,
                        &self.store,
                        AuditEvent::new(
                            target.org_id.clone(),
                            target.id.clone(),
                            Some(target.agent_id.clone()),
                            Some(matter.id.clone()),
                            Some(env.id.clone()),
                            AuditEventKind::EscalatedToDecisionInbox,
                            env.permission_level,
                            format!(
                                "{} 将会议「{}」升级至 {} 的决策收件箱：{}",
                                target.agent_name, input.title, target.name, reason
                            ),
                        ),
                    )?;
                }
            }

            matter.envelopes.push(env);
        }

        let emp_names = employee_name_map(&st);

        if !any_escalated {
            if let Some(slot) = recommended_slot {
                finalize_meeting_booking(
                    &mut st,
                    &self.store,
                    &self.gateway,
                    &mut matter,
                    slot,
                )
                .await?;
            }
        } else {
            matter.transition_to(MatterStatus::WaitingHumanDecision)?;
        }

        matter.summary = self.gateway.summarize_matter(&matter, &emp_names).await;
        st.matters.insert(0, matter.clone());
        self.store.save(&st)?;
        Ok(matter)
    }

    /// Scenario 2: Cross-Department Data & Status Inquiry end-to-end.
    pub async fn inquire_cross_dept(
        &self,
        input: InquiryRequestInput,
    ) -> Result<Matter, EngineError> {
        if input.target_employee_ids.is_empty() {
            return Err(EngineError::InvalidRequest("请至少指定一位问询对象".into()));
        }

        let mut st = self.state.write().await;
        let initiator = find_employee(&st, &input.initiator_employee_id)?.clone();

        let mut targets: Vec<Employee> = Vec::new();
        for target_id in &input.target_employee_ids {
            if target_id == &initiator.id {
                continue;
            }
            let target = find_employee(&st, target_id)?.clone();
            if target.org_id != initiator.org_id {
                let policy = st
                    .policies
                    .get(&target.id)
                    .cloned()
                    .unwrap_or_else(|| AuthorizationPolicy::balanced(&target.id));
                if !policy.cross_org_allowed {
                    record_audit(
                        &mut st,
                        &self.store,
                        AuditEvent::new(
                            initiator.org_id.clone(),
                            initiator.id.clone(),
                            Some(initiator.agent_id.clone()),
                            None,
                            None,
                            AuditEventKind::PermissionDenied,
                            PermissionLevel::Sensitive,
                            format!(
                                "拦截跨组织数据问询：{}({}) 试图访问外部租户 {} 的知识库",
                                initiator.name, initiator.org_id, target.org_id
                            ),
                        ),
                    )?;
                    self.store.save(&st)?;
                    return Err(EngineError::PermissionDenied(format!(
                        "跨组织权限隔离：禁止向外部租户员工 {} 发起查数问询",
                        target.name
                    )));
                }
            }
            if !targets.iter().any(|e| e.id == target.id) {
                targets.push(target);
            }
        }

        if targets.is_empty() {
            return Err(EngineError::InvalidRequest("问询目标不能仅包含发起人本人".into()));
        }

        let mut all_participants = vec![initiator.id.clone()];
        all_participants.extend(targets.iter().map(|t| t.id.clone()));

        let mut matter = Matter::new(
            initiator.org_id.clone(),
            input.topic.clone(),
            IntentKind::CrossDeptInquiry,
            input.question.clone(),
            initiator.id.clone(),
            all_participants,
        );
        matter.transition_to(MatterStatus::Negotiating)?;

        let mut any_escalated = false;
        let query_combined = format!("{} {}", input.topic, input.question);
        let requested_level = input.requested_level.unwrap_or(PermissionLevel::Department);

        for target in &targets {
            let same_org = target.org_id == initiator.org_id;
            let same_dept = target.department_id == initiator.department_id;
            let policy = st
                .policies
                .get(&target.id)
                .cloned()
                .unwrap_or_else(|| AuthorizationPolicy::balanced(&target.id));

            let kb_matches = search_recipient_knowledge(
                &st.knowledge_docs,
                &target.org_id,
                &target.id,
                &target.department_id,
                &query_combined,
            );
            let top_match = kb_matches.first().cloned();

            let mut env = Envelope::new(
                matter.id.clone(),
                initiator.org_id.clone(),
                initiator.id.clone(),
                initiator.agent_id.clone(),
                target.id.clone(),
                target.agent_id.clone(),
                IntentKind::CrossDeptInquiry,
                format!("问询「{}」", input.topic),
                format!(
                    "{}（{}）通过个人 Agent 发起跨部门查数/进度同步。",
                    initiator.name, initiator.department_name
                ),
                Some(Utc::now() + Duration::hours(24)),
                ExpectedAction::ProvideDataOrStatus,
                top_match
                    .as_ref()
                    .map(|m| m.doc.permission_level)
                    .unwrap_or(requested_level),
                EnvelopePayload::DataInquiry {
                    topic: input.topic.clone(),
                    question: input.question.clone(),
                    requested_level,
                    target_departments: vec![target.department_id.clone()],
                },
            );
            env.transition_to(EnvelopeStatus::Dispatched)?;

            record_audit(
                &mut st,
                &self.store,
                AuditEvent::new(
                    initiator.org_id.clone(),
                    initiator.id.clone(),
                    Some(initiator.agent_id.clone()),
                    Some(matter.id.clone()),
                    Some(env.id.clone()),
                    AuditEventKind::EnvelopeDispatched,
                    env.permission_level,
                    format!(
                        "{} 向 {} 发出查数问询信封「{}」",
                        initiator.agent_name, target.agent_name, input.topic
                    ),
                ),
            )?;

            if let Some(best) = top_match {
                let doc = best.doc;
                let (mode, reason) = policy.evaluate_knowledge_share(
                    same_org,
                    same_dept,
                    doc.permission_level,
                    &query_combined,
                )?;
                env.authorization_mode = mode;

                record_audit(
                    &mut st,
                    &self.store,
                    AuditEvent::new(
                        target.org_id.clone(),
                        target.id.clone(),
                        Some(target.agent_id.clone()),
                        Some(matter.id.clone()),
                        Some(env.id.clone()),
                        AuditEventKind::KnowledgeAccessed,
                        doc.permission_level,
                        format!(
                            "{} 检索命中受权知识库「{}」（密级：{}）",
                            target.agent_name,
                            doc.title,
                            doc.permission_level.label_zh()
                        ),
                    ),
                )?;

                match mode {
                    AuthorizationMode::AutoReply => {
                        env.payload = EnvelopePayload::DataResponse {
                            answer: doc.content.clone(),
                            source_doc_ids: vec![doc.id.clone()],
                            shared_level: doc.permission_level,
                            auto_replied: true,
                            redacted: false,
                        };
                        env.response_summary = Some(format!(
                            "[Agent 静默自动回复 · 来源《{}》] {}",
                            doc.title, doc.content
                        ));
                        env.transition_to(EnvelopeStatus::AutoReplied)?;
                        env.transition_to(EnvelopeStatus::Completed)?;

                        record_audit(
                            &mut st,
                            &self.store,
                            AuditEvent::new(
                                target.org_id.clone(),
                                target.id.clone(),
                                Some(target.agent_id.clone()),
                                Some(matter.id.clone()),
                                Some(env.id.clone()),
                                AuditEventKind::AutoReplyExecuted,
                                doc.permission_level,
                                format!(
                                    "{} 依据「{}」零打断自动回复给 {}",
                                    target.agent_name, doc.title, initiator.name
                                ),
                            ),
                        )?;
                    }
                    AuthorizationMode::NeedsHumanConfirmation => {
                        any_escalated = true;
                        env.expected_action = ExpectedAction::ApproveSensitiveShare;
                        env.transition_to(EnvelopeStatus::EscalatedToHuman)?;
                        // IMPORTANT: Never leak sensitive doc content into requester-visible response_summary before approval!
                        env.response_summary = Some(format!(
                            "[待 {} 审批] {}（审批前敏感内容已隔离保护）",
                            target.name, reason
                        ));

                        let card = DecisionCard {
                            id: new_id("dec"),
                            org_id: target.org_id.clone(),
                            matter_id: matter.id.clone(),
                            envelope_id: env.id.clone(),
                            recipient_employee_id: target.id.clone(),
                            requester_employee_id: initiator.id.clone(),
                            requester_name: format!(
                                "{}（{}）",
                                initiator.name, initiator.department_name
                            ),
                            intent: IntentKind::CrossDeptInquiry,
                            title: format!("数据共享审批：{}", input.topic),
                            summary: format!(
                                "对方问询：「{}」。您的个人 Agent 在知识库中检索到《{}》（{}），请确认是否批准共享或编辑脱敏后回复。",
                                input.question,
                                doc.title,
                                doc.permission_level.label_zh()
                            ),
                            reason_for_escalation: reason.clone(),
                            proposed_response: Some(doc.content.clone()),
                            proposed_slot: None,
                            permission_level: doc.permission_level,
                            status: DecisionCardStatus::Pending,
                            human_reply: None,
                            created_at: Utc::now(),
                            resolved_at: None,
                        };
                        st.decision_cards.push(card);

                        record_audit(
                            &mut st,
                            &self.store,
                            AuditEvent::new(
                                target.org_id.clone(),
                                target.id.clone(),
                                Some(target.agent_id.clone()),
                                Some(matter.id.clone()),
                                Some(env.id.clone()),
                                AuditEventKind::EscalatedToDecisionInbox,
                                doc.permission_level,
                                format!(
                                    "{} 拦截敏感条目《{}》并推送决策卡片至 {} 的决策收件箱",
                                    target.agent_name, doc.title, target.name
                                ),
                            ),
                        )?;
                    }
                }
            } else {
                // Missing in KB -> escalate to recipient's Decision Inbox
                any_escalated = true;
                env.authorization_mode = AuthorizationMode::NeedsHumanConfirmation;
                env.transition_to(EnvelopeStatus::EscalatedToHuman)?;
                let reason = "受权知识库中未检索到直接匹配条目，需本人补充答复".to_string();
                env.response_summary = Some(format!("[待 {} 补充] {}", target.name, reason));

                let card = DecisionCard {
                    id: new_id("dec"),
                    org_id: target.org_id.clone(),
                    matter_id: matter.id.clone(),
                    envelope_id: env.id.clone(),
                    recipient_employee_id: target.id.clone(),
                    requester_employee_id: initiator.id.clone(),
                    requester_name: format!("{}（{}）", initiator.name, initiator.department_name),
                    intent: IntentKind::CrossDeptInquiry,
                    title: format!("待补充问询：{}", input.topic),
                    summary: format!(
                        "对方问询：「{}」。您的个人 Agent 未在受权知识库中找到现成答案，请简短回复或拒绝。",
                        input.question
                    ),
                    reason_for_escalation: reason.clone(),
                    proposed_response: None,
                    proposed_slot: None,
                    permission_level: requested_level,
                    status: DecisionCardStatus::Pending,
                    human_reply: None,
                    created_at: Utc::now(),
                    resolved_at: None,
                };
                st.decision_cards.push(card);

                record_audit(
                    &mut st,
                    &self.store,
                    AuditEvent::new(
                        target.org_id.clone(),
                        target.id.clone(),
                        Some(target.agent_id.clone()),
                        Some(matter.id.clone()),
                        Some(env.id.clone()),
                        AuditEventKind::EscalatedToDecisionInbox,
                        requested_level,
                        format!(
                            "{} 未命中知识库，已向 {} 推送待补充决策卡片",
                            target.agent_name, target.name
                        ),
                    ),
                )?;
            }

            matter.envelopes.push(env);
        }

        if any_escalated {
            matter.transition_to(MatterStatus::WaitingHumanDecision)?;
        } else {
            matter.transition_to(MatterStatus::Completed)?;
            record_audit(
                &mut st,
                &self.store,
                AuditEvent::new(
                    initiator.org_id.clone(),
                    initiator.id.clone(),
                    Some(initiator.agent_id.clone()),
                    Some(matter.id.clone()),
                    None,
                    AuditEventKind::MatterCompleted,
                    PermissionLevel::Department,
                    format!("跨部门问询「{}」全部由个人 Agent 静默自动汇总完成", matter.title),
                ),
            )?;
        }

        let emp_names = employee_name_map(&st);
        matter.summary = self.gateway.summarize_matter(&matter, &emp_names).await;
        st.matters.insert(0, matter.clone());
        self.store.save(&st)?;
        Ok(matter)
    }

    /// Resolve a pending Decision Card in the recipient's Decision Inbox ("Needs You").
    pub async fn resolve_decision(
        &self,
        input: ResolveDecisionInput,
    ) -> Result<(DecisionCard, Matter), EngineError> {
        let mut st = self.state.write().await;
        let actor = find_employee(&st, &input.actor_employee_id)?.clone();

        let card_idx = st
            .decision_cards
            .iter()
            .position(|c| c.id == input.decision_card_id)
            .ok_or_else(|| EngineError::DecisionCardNotFound(input.decision_card_id.clone()))?;

        if st.decision_cards[card_idx].recipient_employee_id != actor.id {
            return Err(EngineError::PermissionDenied(
                "只能审批本人决策收件箱中的卡片".into(),
            ));
        }

        let final_reply_text = match input.action {
            DecisionAction::Approve => input
                .reply
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| st.decision_cards[card_idx].proposed_response.clone())
                .unwrap_or_else(|| "已确认同意。".into()),
            DecisionAction::ApproveWithReply => {
                let text = input
                    .reply
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        EngineError::InvalidRequest("选择「修改/补充后批准」时请填写回复内容".into())
                    })?;
                text
            }
            DecisionAction::Reject => input
                .reply
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "暂不便批准或共享该事项。".into()),
        };

        st.decision_cards[card_idx].resolve(input.action, Some(final_reply_text.clone()))?;
        let resolved_card = st.decision_cards[card_idx].clone();

        let matter_idx = st
            .matters
            .iter()
            .position(|m| m.id == resolved_card.matter_id)
            .ok_or_else(|| EngineError::MatterNotFound(resolved_card.matter_id.clone()))?;

        // Update corresponding envelope
        if let Some(env) = st.matters[matter_idx]
            .envelopes
            .iter_mut()
            .find(|e| e.id == resolved_card.envelope_id)
        {
            match input.action {
                DecisionAction::Approve | DecisionAction::ApproveWithReply => {
                    env.transition_to(EnvelopeStatus::Approved)?;
                    env.transition_to(EnvelopeStatus::Completed)?;
                    let redacted = matches!(input.action, DecisionAction::ApproveWithReply);
                    if env.intent == IntentKind::CrossDeptInquiry {
                        env.payload = EnvelopePayload::DataResponse {
                            answer: final_reply_text.clone(),
                            source_doc_ids: Vec::new(),
                            shared_level: resolved_card.permission_level,
                            auto_replied: false,
                            redacted,
                        };
                    }
                    let tag = if redacted {
                        "人类编辑后批准"
                    } else {
                        "人类审批通过"
                    };
                    env.response_summary = Some(format!("[{}] {}", tag, final_reply_text));
                }
                DecisionAction::Reject => {
                    env.transition_to(EnvelopeStatus::Rejected)?;
                    env.response_summary = Some(format!("[人类已拒绝] {}", final_reply_text));
                }
            }
        }

        record_audit(
            &mut st,
            &self.store,
            AuditEvent::new(
                actor.org_id.clone(),
                actor.id.clone(),
                Some(actor.agent_id.clone()),
                Some(resolved_card.matter_id.clone()),
                Some(resolved_card.envelope_id.clone()),
                AuditEventKind::DecisionResolved,
                resolved_card.permission_level,
                format!(
                    "{} 处理了决策卡片「{}」（结果：{:?}）",
                    actor.name, resolved_card.title, resolved_card.status
                ),
            ),
        )?;

        // Check whether all envelopes in this matter have settled
        let mut matter = st.matters[matter_idx].clone();
        let any_still_pending = matter
            .envelopes
            .iter()
            .any(|e| matches!(e.status, EnvelopeStatus::EscalatedToHuman | EnvelopeStatus::Dispatched));
        let any_rejected = matter
            .envelopes
            .iter()
            .any(|e| e.status == EnvelopeStatus::Rejected);

        if !any_still_pending {
            match matter.intent {
                IntentKind::MeetingCoordination => {
                    if any_rejected {
                        matter.transition_to(MatterStatus::Cancelled)?;
                    } else {
                        let slot = resolved_card.proposed_slot.clone().or_else(|| {
                            matter.envelopes.iter().find_map(|e| match &e.payload {
                                EnvelopePayload::MeetingRequest { proposed_slots, .. } => {
                                    proposed_slots.first().cloned()
                                }
                                _ => None,
                            })
                        });
                        if let Some(slot) = slot {
                            finalize_meeting_booking(
                                &mut st,
                                &self.store,
                                &self.gateway,
                                &mut matter,
                                slot,
                            )
                            .await?;
                        } else {
                            matter.transition_to(MatterStatus::Confirmed)?;
                        }
                    }
                }
                IntentKind::CrossDeptInquiry | IntentKind::ActionFollowUp => {
                    matter.transition_to(MatterStatus::Completed)?;
                    let initiator_name = find_employee(&st, &matter.initiator_employee_id)
                        .map(|e| e.name.clone())
                        .unwrap_or_default();
                    matter.action_items.push(ActionItem {
                        id: new_id("act"),
                        owner_employee_id: matter.initiator_employee_id.clone(),
                        owner_name: initiator_name,
                        description: format!("审阅「{}」跨部门汇总答复并闭环跟进", matter.title),
                        due_at: Some(Utc::now() + Duration::days(1)),
                        done: false,
                    });
                    record_audit(
                        &mut st,
                        &self.store,
                        AuditEvent::new(
                            matter.org_id.clone(),
                            actor.id.clone(),
                            Some(actor.agent_id.clone()),
                            Some(matter.id.clone()),
                            None,
                            AuditEventKind::MatterCompleted,
                            resolved_card.permission_level,
                            format!("事项「{}」所有待决策项已处理并完成汇总", matter.title),
                        ),
                    )?;
                }
            }
        }

        let emp_names = employee_name_map(&st);
        matter.summary = self.gateway.summarize_matter(&matter, &emp_names).await;
        st.matters[matter_idx] = matter.clone();
        self.store.save(&st)?;
        Ok((resolved_card, matter))
    }

    /// Leave a quick inline human note inside a Matter.
    pub async fn add_inline_note(&self, input: AddNoteInput) -> Result<Matter, EngineError> {
        if input.content.trim().is_empty() {
            return Err(EngineError::InvalidRequest("备注内容不能为空".into()));
        }
        let mut st = self.state.write().await;
        let actor = find_employee(&st, &input.actor_employee_id)?.clone();
        let idx = st
            .matters
            .iter()
            .position(|m| m.id == input.matter_id)
            .ok_or_else(|| EngineError::MatterNotFound(input.matter_id.clone()))?;

        if st.matters[idx].org_id != actor.org_id {
            return Err(EngineError::PermissionDenied("跨组织禁止访问该协作事项".into()));
        }

        let note = InlineNote {
            id: new_id("note"),
            matter_id: input.matter_id.clone(),
            author_employee_id: actor.id.clone(),
            author_name: format!("{}（{}）", actor.name, actor.department_name),
            content: input.content.trim().to_string(),
            created_at: Utc::now(),
        };
        st.matters[idx].notes.push(note);
        st.matters[idx].updated_at = Utc::now();

        record_audit(
            &mut st,
            &self.store,
            AuditEvent::new(
                actor.org_id.clone(),
                actor.id.clone(),
                None,
                Some(input.matter_id.clone()),
                None,
                AuditEventKind::InlineNoteAdded,
                PermissionLevel::Department,
                format!("{} 在事项中添加了行内说明", actor.name),
            ),
        )?;

        let updated = st.matters[idx].clone();
        self.store.save(&st)?;
        Ok(updated)
    }

    pub async fn toggle_action_item(
        &self,
        actor_employee_id: &str,
        matter_id: &str,
        action_item_id: &str,
    ) -> Result<Matter, EngineError> {
        let mut st = self.state.write().await;
        let actor = find_employee(&st, actor_employee_id)?.clone();
        let idx = st
            .matters
            .iter()
            .position(|m| m.id == matter_id)
            .ok_or_else(|| EngineError::MatterNotFound(matter_id.into()))?;
        if st.matters[idx].org_id != actor.org_id {
            return Err(EngineError::PermissionDenied("跨组织禁止操作".into()));
        }
        if let Some(item) = st.matters[idx]
            .action_items
            .iter_mut()
            .find(|a| a.id == action_item_id)
        {
            item.done = !item.done;
            st.matters[idx].updated_at = Utc::now();
        }
        let updated = st.matters[idx].clone();
        self.store.save(&st)?;
        Ok(updated)
    }

    pub async fn update_policy(
        &self,
        policy: AuthorizationPolicy,
    ) -> Result<AuthorizationPolicy, EngineError> {
        let mut st = self.state.write().await;
        let emp = find_employee(&st, &policy.employee_id)?.clone();
        st.policies.insert(emp.id.clone(), policy.clone());
        record_audit(
            &mut st,
            &self.store,
            AuditEvent::new(
                emp.org_id.clone(),
                emp.id.clone(),
                Some(emp.agent_id.clone()),
                None,
                None,
                AuditEventKind::PolicyUpdated,
                PermissionLevel::Personal,
                format!(
                    "{} 更新了个人 Agent 授权策略（跨部门自动入会={}，知识库自动回复上限={}）",
                    emp.name,
                    policy.auto_accept_cross_dept_meetings,
                    policy.kb_auto_reply_max_level.label_zh()
                ),
            ),
        )?;
        self.store.save(&st)?;
        Ok(policy)
    }

    pub async fn add_knowledge_doc(
        &self,
        input: CreateKnowledgeDocInput,
    ) -> Result<KnowledgeDoc, EngineError> {
        if input.title.trim().is_empty() || input.content.trim().is_empty() {
            return Err(EngineError::InvalidRequest("知识条目标题与内容不能为空".into()));
        }
        let mut st = self.state.write().await;
        let emp = find_employee(&st, &input.owner_employee_id)?.clone();
        let doc = KnowledgeDoc {
            id: new_id("kb"),
            org_id: emp.org_id.clone(),
            department_id: emp.department_id.clone(),
            owner_employee_id: emp.id.clone(),
            title: input.title.trim().to_string(),
            tags: input.tags,
            content: input.content.trim().to_string(),
            permission_level: input.permission_level,
            updated_at: Utc::now(),
        };
        st.knowledge_docs.insert(0, doc.clone());
        self.store.save(&st)?;
        Ok(doc)
    }

    pub async fn add_calendar_event(
        &self,
        input: CreateCalendarEventInput,
    ) -> Result<CalendarEvent, EngineError> {
        let slot = TimeSlot::new(input.start, input.end)?;
        let mut st = self.state.write().await;
        let emp = find_employee(&st, &input.owner_employee_id)?.clone();
        let ev = CalendarEvent {
            id: new_id("cal"),
            org_id: emp.org_id.clone(),
            owner_employee_id: emp.id.clone(),
            title: input.title.trim().to_string(),
            slot,
            attendees: vec![emp.id.clone()],
            matter_id: None,
            visibility: input.visibility,
            notes: input.notes.unwrap_or_default(),
        };
        st.calendar_events.push(ev.clone());
        self.store.save(&st)?;
        Ok(ev)
    }

    /// List demo employees (for the single-machine colleague perspective switcher).
    pub async fn list_org_employees(&self, org_id: &str) -> Vec<Employee> {
        let st = self.state.read().await;
        st.employees
            .iter()
            .filter(|e| e.org_id == org_id)
            .cloned()
            .collect()
    }

    /// Return the full employee-scoped workspace view honoring 3-layer permission isolation.
    pub async fn get_workspace_view(
        &self,
        employee_id: &str,
    ) -> Result<EmployeeWorkspaceView, EngineError> {
        let st = self.state.read().await;
        let emp = find_employee(&st, employee_id)?.clone();
        let org = st
            .organizations
            .iter()
            .find(|o| o.id == emp.org_id)
            .cloned()
            .ok_or_else(|| EngineError::InvalidRequest("organization not found".into()))?;

        let departments = st
            .departments
            .iter()
            .filter(|d| d.org_id == emp.org_id)
            .cloned()
            .collect();

        let colleagues = st
            .employees
            .iter()
            .filter(|e| e.org_id == emp.org_id)
            .cloned()
            .collect();

        let policy = st
            .policies
            .get(&emp.id)
            .cloned()
            .unwrap_or_else(|| AuthorizationPolicy::balanced(&emp.id));

        let pending_decisions = st
            .decision_cards
            .iter()
            .filter(|c| {
                c.recipient_employee_id == emp.id && c.status == DecisionCardStatus::Pending
            })
            .cloned()
            .collect();

        let resolved_decisions = st
            .decision_cards
            .iter()
            .filter(|c| {
                c.recipient_employee_id == emp.id && c.status != DecisionCardStatus::Pending
            })
            .cloned()
            .collect();

        let matters = st
            .matters
            .iter()
            .filter(|m| {
                m.org_id == emp.org_id && m.participant_employee_ids.contains(&emp.id)
            })
            .cloned()
            .collect();

        let mut calendar_events: Vec<CalendarEvent> = st
            .calendar_events
            .iter()
            .filter(|ev| ev.org_id == emp.org_id && ev.owner_employee_id == emp.id)
            .cloned()
            .collect();
        calendar_events.sort_by_key(|ev| ev.slot.start);

        let knowledge_docs = visible_docs_for_viewer(
            &st.knowledge_docs,
            &emp.org_id,
            &emp.department_id,
            &emp.id,
        );

        let mut audit_events: Vec<AuditEvent> = st
            .audit_events
            .iter()
            .filter(|a| a.org_id == emp.org_id)
            .cloned()
            .collect();
        audit_events.reverse();

        Ok(EmployeeWorkspaceView {
            organization: org,
            current_employee: emp,
            departments,
            colleagues,
            policy,
            pending_decisions,
            resolved_decisions,
            matters,
            calendar_events,
            knowledge_docs,
            audit_events,
            model_provider: self.gateway.provider_name().to_string(),
        })
    }
}

async fn finalize_meeting_booking(
    st: &mut WorkspaceState,
    store: &Arc<dyn PersistenceStore>,
    gateway: &Arc<dyn ModelGateway>,
    matter: &mut Matter,
    slot: TimeSlot,
) -> Result<(), EngineError> {
    matter.booked_slot = Some(slot.clone());
    matter.transition_to(MatterStatus::Confirmed)?;

    for pid in &matter.participant_employee_ids {
        let ev = CalendarEvent {
            id: new_id("cal"),
            org_id: matter.org_id.clone(),
            owner_employee_id: pid.clone(),
            title: format!("[Zenvio] {}", matter.title),
            slot: slot.clone(),
            attendees: matter.participant_employee_ids.clone(),
            matter_id: Some(matter.id.clone()),
            visibility: PermissionLevel::Department,
            notes: format!("由个人 Agent 通过 A2A 协商自动预订。议题：{}", matter.goal),
        };
        st.calendar_events.push(ev);
    }

    let participants: Vec<(EmployeeId, String)> = matter
        .participant_employee_ids
        .iter()
        .map(|id| {
            let name = st
                .employees
                .iter()
                .find(|e| &e.id == id)
                .map(|e| e.name.clone())
                .unwrap_or_else(|| id.clone());
            (id.clone(), name)
        })
        .collect();

    let (followup_summary, action_items) = gateway
        .generate_meeting_followup(&matter.title, &matter.goal, &participants)
        .await;
    matter.action_items.extend(action_items);

    let initiator_agent = st
        .employees
        .iter()
        .find(|e| e.id == matter.initiator_employee_id)
        .map(|e| e.agent_id.clone())
        .unwrap_or_else(|| "agt_system".into());

    record_audit(
        st,
        store,
        AuditEvent::new(
            matter.org_id.clone(),
            matter.initiator_employee_id.clone(),
            Some(initiator_agent),
            Some(matter.id.clone()),
            None,
            AuditEventKind::CalendarSlotBooked,
            PermissionLevel::Department,
            format!(
                "已为 {} 位参会人自动预订会议「{}」（{}）；{}",
                matter.participant_employee_ids.len(),
                matter.title,
                format_slot_cn(&slot),
                followup_summary
            ),
        ),
    )?;

    Ok(())
}

fn record_audit(
    st: &mut WorkspaceState,
    store: &Arc<dyn PersistenceStore>,
    event: AuditEvent,
) -> Result<(), EngineError> {
    store.append_audit(&event)?;
    st.audit_events.push(event);
    Ok(())
}

fn find_employee<'a>(st: &'a WorkspaceState, id: &str) -> Result<&'a Employee, EngineError> {
    st.employees
        .iter()
        .find(|e| e.id == id)
        .ok_or_else(|| EngineError::EmployeeNotFound(id.to_string()))
}

fn employee_name_map(st: &WorkspaceState) -> HashMap<EmployeeId, String> {
    st.employees
        .iter()
        .map(|e| (e.id.clone(), format!("{}（{}）", e.name, e.department_name)))
        .collect()
}

pub fn format_slot_cn(slot: &TimeSlot) -> String {
    let s = slot.start + Duration::hours(8);
    let e = slot.end + Duration::hours(8);
    format!(
        "{} {}-{} (UTC+8)",
        s.format("%Y-%m-%d"),
        s.format("%H:%M"),
        e.format("%H:%M")
    )
}

use zenvio_protocol::ActionItem;
