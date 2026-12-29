//! Strongly-typed A2A protocol models, authorization policies, and Matter state machines
//! for **Zenvio（静使）**.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub type OrgId = String;
pub type DepartmentId = String;
pub type EmployeeId = String;
pub type AgentId = String;
pub type MatterId = String;
pub type EnvelopeId = String;
pub type DecisionCardId = String;
pub type CalendarEventId = String;
pub type KnowledgeDocId = String;
pub type AuditEventId = String;

/// Generate a prefixed unique identifier (e.g. `env_<uuid>`).
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4().simple())
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("invalid matter transition from {from:?} to {to:?}")]
    InvalidMatterTransition {
        from: MatterStatus,
        to: MatterStatus,
    },
    #[error("invalid envelope transition from {from:?} to {to:?}")]
    InvalidEnvelopeTransition {
        from: EnvelopeStatus,
        to: EnvelopeStatus,
    },
    #[error("decision card {card_id} is already resolved with status {status:?}")]
    DecisionAlreadyResolved {
        card_id: DecisionCardId,
        status: DecisionCardStatus,
    },
    #[error("invalid time slot: start ({start}) must be before end ({end})")]
    InvalidTimeSlot {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    },
    #[error("cross-organization access denied: requester org {requester_org} != target org {target_org}")]
    CrossOrgDenied {
        requester_org: OrgId,
        target_org: OrgId,
    },
}

/// Three-layer + sensitivity permission boundary for Zenvio data and A2A actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    /// Visible across the entire organization; safe for agent auto-reply.
    OrgPublic,
    /// Visible within the owning department; cross-department requests follow policy.
    Department,
    /// Owned by an individual employee; normally requires human confirmation.
    Personal,
    /// High-sensitivity business/financial/HR/customer data; always requires human confirmation.
    Sensitive,
}

impl PermissionLevel {
    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::OrgPublic => "组织公开",
            Self::Department => "部门受权",
            Self::Personal => "员工个人",
            Self::Sensitive => "敏感机密",
        }
    }
}

/// Whether a personal Agent may act silently or must escalate to the human Decision Inbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorizationMode {
    AutoReply,
    NeedsHumanConfirmation,
}

/// Per-employee authorization policy governing their personal Agent proxy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizationPolicy {
    pub employee_id: EmployeeId,
    pub auto_accept_same_dept_meetings: bool,
    pub auto_accept_cross_dept_meetings: bool,
    pub max_auto_meeting_minutes: u32,
    pub kb_auto_reply_max_level: PermissionLevel,
    pub allow_cross_dept_department_kb: bool,
    pub cross_org_allowed: bool,
    pub require_confirmation_keywords: Vec<String>,
}

impl AuthorizationPolicy {
    pub fn balanced(employee_id: impl Into<EmployeeId>) -> Self {
        Self {
            employee_id: employee_id.into(),
            auto_accept_same_dept_meetings: true,
            auto_accept_cross_dept_meetings: false,
            max_auto_meeting_minutes: 60,
            kb_auto_reply_max_level: PermissionLevel::Department,
            allow_cross_dept_department_kb: true,
            cross_org_allowed: false,
            require_confirmation_keywords: vec![
                "预算".to_string(),
                "薪资".to_string(),
                "报价".to_string(),
                "合同金额".to_string(),
                "客户名单".to_string(),
                "毛利".to_string(),
                "revenue".to_string(),
                "salary".to_string(),
                "budget".to_string(),
            ],
        }
    }

    /// Evaluate whether a meeting request can be auto-accepted by the personal Agent.
    pub fn evaluate_meeting_request(
        &self,
        same_org: bool,
        same_department: bool,
        duration_minutes: u32,
        has_conflict: bool,
        agenda: &str,
    ) -> Result<(AuthorizationMode, String), ProtocolError> {
        if !same_org && !self.cross_org_allowed {
            return Err(ProtocolError::CrossOrgDenied {
                requester_org: "external".into(),
                target_org: "local".into(),
            });
        }
        if has_conflict {
            return Ok((
                AuthorizationMode::NeedsHumanConfirmation,
                "目标时间窗口内存在日历冲突，需人工确认是否改期或调整".into(),
            ));
        }
        if let Some(kw) = self.matched_sensitive_keyword(agenda) {
            return Ok((
                AuthorizationMode::NeedsHumanConfirmation,
                format!("议题触发敏感词「{kw}」，需本人确认"),
            ));
        }
        if duration_minutes > self.max_auto_meeting_minutes {
            return Ok((
                AuthorizationMode::NeedsHumanConfirmation,
                format!(
                    "会议时长 {} 分钟超过自动确认上限（{} 分钟）",
                    duration_minutes, self.max_auto_meeting_minutes
                ),
            ));
        }
        if same_department && self.auto_accept_same_dept_meetings {
            return Ok((
                AuthorizationMode::AutoReply,
                "同部门常规会议且日历空闲，个人 Agent 自动确认".into(),
            ));
        }
        if !same_department && self.auto_accept_cross_dept_meetings {
            return Ok((
                AuthorizationMode::AutoReply,
                "已授权跨部门常规会议自动确认且日历空闲".into(),
            ));
        }
        Ok((
            AuthorizationMode::NeedsHumanConfirmation,
            "跨部门会议需经本人确认日程安排".into(),
        ))
    }

    /// Evaluate whether a knowledge item can be auto-replied to a requester.
    pub fn evaluate_knowledge_share(
        &self,
        same_org: bool,
        same_department: bool,
        doc_level: PermissionLevel,
        query_text: &str,
    ) -> Result<(AuthorizationMode, String), ProtocolError> {
        if !same_org && !self.cross_org_allowed {
            return Err(ProtocolError::CrossOrgDenied {
                requester_org: "external".into(),
                target_org: "local".into(),
            });
        }

        if doc_level == PermissionLevel::Sensitive {
            return Ok((
                AuthorizationMode::NeedsHumanConfirmation,
                "命中敏感机密（Sensitive）知识条目，必须经本人审批后方可共享".into(),
            ));
        }

        if let Some(kw) = self.matched_sensitive_keyword(query_text) {
            return Ok((
                AuthorizationMode::NeedsHumanConfirmation,
                format!("问询包含敏感关键词「{kw}」，已升级至决策收件箱"),
            ));
        }

        if doc_level == PermissionLevel::Personal {
            return Ok((
                AuthorizationMode::NeedsHumanConfirmation,
                "属于员工个人（Personal）知识条目，需经本人确认披露范围".into(),
            ));
        }

        if doc_level == PermissionLevel::Department
            && !same_department
            && !self.allow_cross_dept_department_kb
        {
            return Ok((
                AuthorizationMode::NeedsHumanConfirmation,
                "跨部门请求访问部门内部（Department）知识条目，需本人确认".into(),
            ));
        }

        if doc_level <= self.kb_auto_reply_max_level {
            return Ok((
                AuthorizationMode::AutoReply,
                format!("命中「{}」受权知识库，个人 Agent 静默自动回复", doc_level.label_zh()),
            ));
        }

        Ok((
            AuthorizationMode::NeedsHumanConfirmation,
            format!(
                "条目密级（{}）高于自动回复上限（{}），转入决策收件箱",
                doc_level.label_zh(),
                self.kb_auto_reply_max_level.label_zh()
            ),
        ))
    }

    pub fn matched_sensitive_keyword<'a>(&'a self, text: &str) -> Option<&'a str> {
        let lower = text.to_lowercase();
        self.require_confirmation_keywords
            .iter()
            .find(|kw| !kw.is_empty() && lower.contains(&kw.to_lowercase()))
            .map(String::as_str)
    }
}

/// Core MVP intent kinds carried by Agent Envelopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentKind {
    MeetingCoordination,
    CrossDeptInquiry,
    ActionFollowUp,
}

impl IntentKind {
    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::MeetingCoordination => "会议与日程协调",
            Self::CrossDeptInquiry => "跨部门查数与进度同步",
            Self::ActionFollowUp => "纪要与行动项跟进",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedAction {
    ProposeTimeSlots,
    ConfirmMeeting,
    ProvideDataOrStatus,
    ApproveSensitiveShare,
    AcknowledgeFollowUp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvelopeStatus {
    Draft,
    Dispatched,
    AutoReplied,
    EscalatedToHuman,
    Approved,
    Rejected,
    Completed,
    Expired,
}

impl EnvelopeStatus {
    pub fn can_transition_to(self, next: EnvelopeStatus) -> bool {
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (Self::Draft, Self::Dispatched)
                | (Self::Dispatched, Self::AutoReplied)
                | (Self::Dispatched, Self::EscalatedToHuman)
                | (Self::Dispatched, Self::Rejected)
                | (Self::Dispatched, Self::Expired)
                | (Self::AutoReplied, Self::Completed)
                | (Self::EscalatedToHuman, Self::Approved)
                | (Self::EscalatedToHuman, Self::Rejected)
                | (Self::EscalatedToHuman, Self::Expired)
                | (Self::Approved, Self::Completed)
        )
    }
}

/// A UTC time interval `[start, end)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSlot {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl TimeSlot {
    pub fn new(start: DateTime<Utc>, end: DateTime<Utc>) -> Result<Self, ProtocolError> {
        if start >= end {
            return Err(ProtocolError::InvalidTimeSlot { start, end });
        }
        Ok(Self { start, end })
    }

    pub fn overlaps(&self, other: &TimeSlot) -> bool {
        self.start < other.end && other.start < self.end
    }

    pub fn duration_minutes(&self) -> i64 {
        (self.end - self.start).num_minutes()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionItem {
    pub id: String,
    pub owner_employee_id: EmployeeId,
    pub owner_name: String,
    pub description: String,
    pub due_at: Option<DateTime<Utc>>,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EnvelopePayload {
    MeetingRequest {
        title: String,
        duration_minutes: u32,
        window_start: DateTime<Utc>,
        window_end: DateTime<Utc>,
        agenda: String,
        proposed_slots: Vec<TimeSlot>,
        required_attendees: Vec<EmployeeId>,
    },
    MeetingProposal {
        available_slots: Vec<TimeSlot>,
        selected_slot: Option<TimeSlot>,
        booked_event_id: Option<CalendarEventId>,
        note: String,
    },
    DataInquiry {
        topic: String,
        question: String,
        requested_level: PermissionLevel,
        target_departments: Vec<DepartmentId>,
    },
    DataResponse {
        answer: String,
        source_doc_ids: Vec<KnowledgeDocId>,
        shared_level: PermissionLevel,
        auto_replied: bool,
        redacted: bool,
    },
    FollowUp {
        summary: String,
        action_items: Vec<ActionItem>,
    },
}

/// The fundamental A2A communication unit in Zenvio replacing chat bubbles and emails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub id: EnvelopeId,
    pub matter_id: MatterId,
    pub org_id: OrgId,
    pub from_employee_id: EmployeeId,
    pub from_agent_id: AgentId,
    pub to_employee_id: EmployeeId,
    pub to_agent_id: AgentId,
    pub intent: IntentKind,
    pub goal: String,
    pub context_summary: String,
    pub deadline: Option<DateTime<Utc>>,
    pub expected_action: ExpectedAction,
    pub permission_level: PermissionLevel,
    pub authorization_mode: AuthorizationMode,
    pub status: EnvelopeStatus,
    pub payload: EnvelopePayload,
    pub response_summary: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Envelope {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        matter_id: MatterId,
        org_id: OrgId,
        from_employee_id: EmployeeId,
        from_agent_id: AgentId,
        to_employee_id: EmployeeId,
        to_agent_id: AgentId,
        intent: IntentKind,
        goal: impl Into<String>,
        context_summary: impl Into<String>,
        deadline: Option<DateTime<Utc>>,
        expected_action: ExpectedAction,
        permission_level: PermissionLevel,
        payload: EnvelopePayload,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: new_id("env"),
            matter_id,
            org_id,
            from_employee_id,
            from_agent_id,
            to_employee_id,
            to_agent_id,
            intent,
            goal: goal.into(),
            context_summary: context_summary.into(),
            deadline,
            expected_action,
            permission_level,
            authorization_mode: AuthorizationMode::AutoReply,
            status: EnvelopeStatus::Draft,
            payload,
            response_summary: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn transition_to(&mut self, next: EnvelopeStatus) -> Result<(), ProtocolError> {
        if !self.status.can_transition_to(next) {
            return Err(ProtocolError::InvalidEnvelopeTransition {
                from: self.status,
                to: next,
            });
        }
        self.status = next;
        self.updated_at = Utc::now();
        Ok(())
    }
}

/// Lifecycle status of a collaborative Matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatterStatus {
    Open,
    Negotiating,
    WaitingHumanDecision,
    Confirmed,
    Completed,
    Cancelled,
}

impl MatterStatus {
    pub fn can_transition_to(self, next: MatterStatus) -> bool {
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (Self::Open, Self::Negotiating)
                | (Self::Open, Self::Cancelled)
                | (Self::Negotiating, Self::WaitingHumanDecision)
                | (Self::Negotiating, Self::Confirmed)
                | (Self::Negotiating, Self::Completed)
                | (Self::Negotiating, Self::Cancelled)
                | (Self::WaitingHumanDecision, Self::Negotiating)
                | (Self::WaitingHumanDecision, Self::Confirmed)
                | (Self::WaitingHumanDecision, Self::Completed)
                | (Self::WaitingHumanDecision, Self::Cancelled)
                | (Self::Confirmed, Self::Completed)
                | (Self::Confirmed, Self::Cancelled)
        )
    }

    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::Open => "已发起",
            Self::Negotiating => "Agent 协商中",
            Self::WaitingHumanDecision => "待人类决策",
            Self::Confirmed => "已确认",
            Self::Completed => "已完成",
            Self::Cancelled => "已取消",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineNote {
    pub id: String,
    pub matter_id: MatterId,
    pub author_employee_id: EmployeeId,
    pub author_name: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

/// A structured collaboration thread that groups A2A envelopes, decisions, and inline human notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Matter {
    pub id: MatterId,
    pub org_id: OrgId,
    pub title: String,
    pub intent: IntentKind,
    pub goal: String,
    pub initiator_employee_id: EmployeeId,
    pub participant_employee_ids: Vec<EmployeeId>,
    pub status: MatterStatus,
    pub summary: String,
    pub envelopes: Vec<Envelope>,
    pub notes: Vec<InlineNote>,
    pub action_items: Vec<ActionItem>,
    pub booked_slot: Option<TimeSlot>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Matter {
    pub fn new(
        org_id: OrgId,
        title: impl Into<String>,
        intent: IntentKind,
        goal: impl Into<String>,
        initiator_employee_id: EmployeeId,
        participant_employee_ids: Vec<EmployeeId>,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: new_id("mat"),
            org_id,
            title: title.into(),
            intent,
            goal: goal.into(),
            initiator_employee_id,
            participant_employee_ids,
            status: MatterStatus::Open,
            summary: String::new(),
            envelopes: Vec::new(),
            notes: Vec::new(),
            action_items: Vec::new(),
            booked_slot: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn transition_to(&mut self, next: MatterStatus) -> Result<(), ProtocolError> {
        if !self.status.can_transition_to(next) {
            return Err(ProtocolError::InvalidMatterTransition {
                from: self.status,
                to: next,
            });
        }
        self.status = next;
        self.updated_at = Utc::now();
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionCardStatus {
    Pending,
    Approved,
    ApprovedWithEdit,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionAction {
    Approve,
    ApproveWithReply,
    Reject,
}

/// Concise human-facing card surfaced into the recipient's Decision Inbox ("Needs You").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionCard {
    pub id: DecisionCardId,
    pub org_id: OrgId,
    pub matter_id: MatterId,
    pub envelope_id: EnvelopeId,
    pub recipient_employee_id: EmployeeId,
    pub requester_employee_id: EmployeeId,
    pub requester_name: String,
    pub intent: IntentKind,
    pub title: String,
    pub summary: String,
    pub reason_for_escalation: String,
    pub proposed_response: Option<String>,
    pub proposed_slot: Option<TimeSlot>,
    pub permission_level: PermissionLevel,
    pub status: DecisionCardStatus,
    pub human_reply: Option<String>,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
}

impl DecisionCard {
    pub fn resolve(
        &mut self,
        action: DecisionAction,
        human_reply: Option<String>,
    ) -> Result<(), ProtocolError> {
        if self.status != DecisionCardStatus::Pending {
            return Err(ProtocolError::DecisionAlreadyResolved {
                card_id: self.id.clone(),
                status: self.status,
            });
        }
        self.status = match action {
            DecisionAction::Approve => DecisionCardStatus::Approved,
            DecisionAction::ApproveWithReply => DecisionCardStatus::ApprovedWithEdit,
            DecisionAction::Reject => DecisionCardStatus::Rejected,
        };
        self.human_reply = human_reply;
        self.resolved_at = Some(Utc::now());
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub id: CalendarEventId,
    pub org_id: OrgId,
    pub owner_employee_id: EmployeeId,
    pub title: String,
    pub slot: TimeSlot,
    pub attendees: Vec<EmployeeId>,
    pub matter_id: Option<MatterId>,
    pub visibility: PermissionLevel,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeDoc {
    pub id: KnowledgeDocId,
    pub org_id: OrgId,
    pub department_id: DepartmentId,
    pub owner_employee_id: EmployeeId,
    pub title: String,
    pub tags: Vec<String>,
    pub content: String,
    pub permission_level: PermissionLevel,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditEventKind {
    EnvelopeDispatched,
    AutoReplyExecuted,
    EscalatedToDecisionInbox,
    DecisionResolved,
    CalendarSlotBooked,
    KnowledgeAccessed,
    PermissionDenied,
    InlineNoteAdded,
    PolicyUpdated,
    MatterCompleted,
    FollowUpCreated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: AuditEventId,
    pub org_id: OrgId,
    pub actor_employee_id: EmployeeId,
    pub actor_agent_id: Option<AgentId>,
    pub matter_id: Option<MatterId>,
    pub envelope_id: Option<EnvelopeId>,
    pub kind: AuditEventKind,
    pub permission_level: PermissionLevel,
    pub summary: String,
    pub timestamp: DateTime<Utc>,
}

impl AuditEvent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        org_id: OrgId,
        actor_employee_id: EmployeeId,
        actor_agent_id: Option<AgentId>,
        matter_id: Option<MatterId>,
        envelope_id: Option<EnvelopeId>,
        kind: AuditEventKind,
        permission_level: PermissionLevel,
        summary: impl Into<String>,
    ) -> Self {
        Self {
            id: new_id("aud"),
            org_id,
            actor_employee_id,
            actor_agent_id,
            matter_id,
            envelope_id,
            kind,
            permission_level,
            summary: summary.into(),
            timestamp: Utc::now(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn matter_state_machine_allows_valid_and_rejects_invalid_transitions() {
        let mut matter = Matter::new(
            "org_demo".into(),
            "Q2 产品评审会",
            IntentKind::MeetingCoordination,
            "协调产品与研发 45 分钟评审会",
            "emp_lin".into(),
            vec!["emp_lin".into(), "emp_chen".into()],
        );
        assert_eq!(matter.status, MatterStatus::Open);

        // Cannot jump directly from Open -> Completed
        let err = matter.transition_to(MatterStatus::Completed).unwrap_err();
        assert!(matches!(err, ProtocolError::InvalidMatterTransition { .. }));

        // Valid path: Open -> Negotiating -> WaitingHumanDecision -> Confirmed -> Completed
        matter.transition_to(MatterStatus::Negotiating).unwrap();
        matter.transition_to(MatterStatus::WaitingHumanDecision).unwrap();
        matter.transition_to(MatterStatus::Confirmed).unwrap();
        matter.transition_to(MatterStatus::Completed).unwrap();

        // Completed is terminal (except idempotent Completed -> Completed)
        assert!(matter.transition_to(MatterStatus::Negotiating).is_err());
        assert!(matter.transition_to(MatterStatus::Cancelled).is_err());
        assert!(matter.transition_to(MatterStatus::Completed).is_ok());
    }

    #[test]
    fn envelope_state_machine_enforces_lifecycle() {
        let now = Utc::now();
        let mut env = Envelope::new(
            "mat_1".into(),
            "org_demo".into(),
            "emp_a".into(),
            "agt_a".into(),
            "emp_b".into(),
            "agt_b".into(),
            IntentKind::CrossDeptInquiry,
            "查询 Q2 上线进度",
            "需要同步前端与后端联调状态",
            Some(now + Duration::hours(4)),
            ExpectedAction::ProvideDataOrStatus,
            PermissionLevel::Department,
            EnvelopePayload::DataInquiry {
                topic: "Q2 发布".into(),
                question: "联调目前完成度多少？".into(),
                requested_level: PermissionLevel::Department,
                target_departments: vec!["dept_eng".into()],
            },
        );

        assert!(env.transition_to(EnvelopeStatus::Completed).is_err());
        env.transition_to(EnvelopeStatus::Dispatched).unwrap();
        env.transition_to(EnvelopeStatus::EscalatedToHuman).unwrap();
        env.transition_to(EnvelopeStatus::Approved).unwrap();
        env.transition_to(EnvelopeStatus::Completed).unwrap();

        assert!(env.transition_to(EnvelopeStatus::Rejected).is_err());
    }

    #[test]
    fn decision_card_cannot_be_resolved_twice() {
        let mut card = DecisionCard {
            id: new_id("dec"),
            org_id: "org_demo".into(),
            matter_id: "mat_1".into(),
            envelope_id: "env_1".into(),
            recipient_employee_id: "emp_b".into(),
            requester_employee_id: "emp_a".into(),
            requester_name: "林知微".into(),
            intent: IntentKind::CrossDeptInquiry,
            title: "敏感数据审批".into(),
            summary: "请求获取 Q2 区域毛利".into(),
            reason_for_escalation: "命中敏感条目".into(),
            proposed_response: Some("Q2 预计毛利 42%".into()),
            proposed_slot: None,
            permission_level: PermissionLevel::Sensitive,
            status: DecisionCardStatus::Pending,
            human_reply: None,
            created_at: Utc::now(),
            resolved_at: None,
        };

        card.resolve(DecisionAction::ApproveWithReply, Some("可共享区间 40%-45%".into()))
            .unwrap();
        assert_eq!(card.status, DecisionCardStatus::ApprovedWithEdit);
        assert!(card.resolved_at.is_some());

        let err = card.resolve(DecisionAction::Reject, None).unwrap_err();
        assert!(matches!(err, ProtocolError::DecisionAlreadyResolved { .. }));
    }

    #[test]
    fn authorization_policy_enforces_three_layer_and_keyword_boundaries() {
        let policy = AuthorizationPolicy::balanced("emp_chen");

        // OrgPublic & Department auto-reply within same org
        let (mode, _) = policy
            .evaluate_knowledge_share(true, false, PermissionLevel::OrgPublic, "版本进度")
            .unwrap();
        assert_eq!(mode, AuthorizationMode::AutoReply);

        let (mode, _) = policy
            .evaluate_knowledge_share(true, false, PermissionLevel::Department, "联调进度")
            .unwrap();
        assert_eq!(mode, AuthorizationMode::AutoReply);

        // Sensitive always escalates
        let (mode, _) = policy
            .evaluate_knowledge_share(true, true, PermissionLevel::Sensitive, "常规同步")
            .unwrap();
        assert_eq!(mode, AuthorizationMode::NeedsHumanConfirmation);

        // Sensitive keyword in query escalates even on OrgPublic doc
        let (mode, _) = policy
            .evaluate_knowledge_share(true, true, PermissionLevel::OrgPublic, "Q2 预算和毛利")
            .unwrap();
        assert_eq!(mode, AuthorizationMode::NeedsHumanConfirmation);

        // Cross-org denied by default
        let err = policy
            .evaluate_knowledge_share(false, false, PermissionLevel::OrgPublic, "公开资料")
            .unwrap_err();
        assert!(matches!(err, ProtocolError::CrossOrgDenied { .. }));
    }

    #[test]
    fn time_slot_validation_and_overlap_logic() {
        let base = Utc::now();
        assert!(TimeSlot::new(base, base).is_err());
        let s1 = TimeSlot::new(base, base + Duration::minutes(60)).unwrap();
        let s2 = TimeSlot::new(base + Duration::minutes(30), base + Duration::minutes(90)).unwrap();
        let s3 = TimeSlot::new(base + Duration::minutes(60), base + Duration::minutes(120)).unwrap();
        assert!(s1.overlaps(&s2));
        assert!(!s1.overlaps(&s3));
        assert_eq!(s1.duration_minutes(), 60);
    }

    #[test]
    fn envelope_roundtrips_via_serde_json() {
        let now = Utc::now();
        let env = Envelope::new(
            "mat_42".into(),
            "org_demo".into(),
            "emp_lin".into(),
            "agt_lin".into(),
            "emp_chen".into(),
            "agt_chen".into(),
            IntentKind::MeetingCoordination,
            "对齐移动端发布时间",
            "产品和研发确认发版窗口",
            None,
            ExpectedAction::ConfirmMeeting,
            PermissionLevel::Department,
            EnvelopePayload::MeetingRequest {
                title: "移动端发布对齐会".into(),
                duration_minutes: 30,
                window_start: now,
                window_end: now + Duration::hours(8),
                agenda: "确认 Tauri v2 移动端联调节点".into(),
                proposed_slots: vec![TimeSlot::new(now + Duration::hours(1), now + Duration::hours(2)).unwrap()],
                required_attendees: vec!["emp_lin".into(), "emp_chen".into()],
            },
        );

        let raw = serde_json::to_string(&env).unwrap();
        let decoded: Envelope = serde_json::from_str(&raw).unwrap();
        assert_eq!(env, decoded);
    }
}
