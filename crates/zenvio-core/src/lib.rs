//! Core collaboration engine for **Zenvio（静使）**.

pub mod calendar;
pub mod directory;
pub mod engine;
pub mod kb;
pub mod llm;
pub mod persistence;
pub mod seed;

pub use directory::{Department, Employee, Organization, PersonalAgent};
pub use engine::{
    AddNoteInput, AgentCommandInput, AgentCommandResult, CreateCalendarEventInput,
    CreateKnowledgeDocInput, EmployeeWorkspaceView, EngineError, InquiryRequestInput,
    MeetingRequestInput, ResolveDecisionInput, ZenvioEngine,
};
pub use llm::{
    build_default_gateway, GatewayConfig, LocalDeterministicGateway, ModelGateway,
    OpenAiCompatibleGateway, ParsedInstruction,
};
pub use persistence::{FileStore, MemoryStore, PersistenceError, PersistenceStore, WorkspaceState};
pub use seed::{demo_day_start_utc, seed_demo_state};

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use zenvio_protocol::{
        AuditEventKind, DecisionAction, DecisionCardStatus, EnvelopeStatus, IntentKind,
        MatterStatus, PermissionLevel,
    };

    #[tokio::test]
    async fn scenario1_meeting_auto_books_when_all_policies_allow() {
        let engine = ZenvioEngine::new_demo_in_memory();

        // Lin (Product) schedules 30-min sync with Chen (Eng, auto_accept_cross_dept_meetings = true, <=45m)
        let matter = engine
            .coordinate_meeting(MeetingRequestInput {
                initiator_employee_id: "emp_lin".into(),
                attendee_employee_ids: vec!["emp_chen".into()],
                title: "Tauri v2 架构对齐会".into(),
                agenda: "确认移动端与桌面端共享内核接口".into(),
                duration_minutes: 30,
                window_start: None,
                window_end: None,
            })
            .await
            .unwrap();

        assert_eq!(matter.intent, IntentKind::MeetingCoordination);
        assert_eq!(matter.status, MatterStatus::Confirmed);
        assert!(matter.booked_slot.is_some());
        assert_eq!(matter.envelopes.len(), 1);
        assert_eq!(matter.envelopes[0].status, EnvelopeStatus::Completed);
        assert!(!matter.action_items.is_empty());

        // Both Lin and Chen now have the booked event on their built-in calendars
        let lin_view = engine.get_workspace_view("emp_lin").await.unwrap();
        let chen_view = engine.get_workspace_view("emp_chen").await.unwrap();
        assert!(lin_view
            .calendar_events
            .iter()
            .any(|e| e.matter_id.as_deref() == Some(&matter.id)));
        assert!(chen_view
            .calendar_events
            .iter()
            .any(|e| e.matter_id.as_deref() == Some(&matter.id)));
        assert!(lin_view
            .audit_events
            .iter()
            .any(|a| a.kind == AuditEventKind::CalendarSlotBooked));
    }

    #[tokio::test]
    async fn scenario1_meeting_escalates_and_books_after_human_confirmation() {
        let engine = ZenvioEngine::new_demo_in_memory();

        // Lin schedules with Chen (auto-accept) AND Su (Ops: auto_accept_cross_dept_meetings = false)
        let matter = engine
            .coordinate_meeting(MeetingRequestInput {
                initiator_employee_id: "emp_lin".into(),
                attendee_employee_ids: vec!["emp_chen".into(), "emp_su".into()],
                title: "Q2 内测发布三方评审会".into(),
                agenda: "对齐产品、研发与运营上线节奏".into(),
                duration_minutes: 30,
                window_start: None,
                window_end: None,
            })
            .await
            .unwrap();

        assert_eq!(matter.status, MatterStatus::WaitingHumanDecision);
        assert!(matter.booked_slot.is_none());

        // Su has 1 pending Decision Card; Chen has 0 (auto-replied!)
        let chen_view = engine.get_workspace_view("emp_chen").await.unwrap();
        let su_view = engine.get_workspace_view("emp_su").await.unwrap();
        assert_eq!(chen_view.pending_decisions.len(), 0);
        assert_eq!(su_view.pending_decisions.len(), 1);

        let card_id = su_view.pending_decisions[0].id.clone();
        let (resolved_card, updated_matter) = engine
            .resolve_decision(ResolveDecisionInput {
                actor_employee_id: "emp_su".into(),
                decision_card_id: card_id,
                action: DecisionAction::Approve,
                reply: Some("时间合适，准时参加".into()),
            })
            .await
            .unwrap();

        assert_eq!(resolved_card.status, DecisionCardStatus::Approved);
        assert_eq!(updated_matter.status, MatterStatus::Confirmed);
        assert!(updated_matter.booked_slot.is_some());

        // Verify all 3 calendars received the booked slot
        for emp_id in ["emp_lin", "emp_chen", "emp_su"] {
            let view = engine.get_workspace_view(emp_id).await.unwrap();
            assert!(view
                .calendar_events
                .iter()
                .any(|e| e.matter_id.as_deref() == Some(&matter.id)));
        }
    }

    #[tokio::test]
    async fn scenario2_cross_dept_inquiry_auto_reply_and_sensitive_escalation_with_aggregation() {
        let engine = ZenvioEngine::new_demo_in_memory();

        // 1) Pure authorized KB auto-reply: Lin asks Chen & Su about Q2 进度
        let auto_matter = engine
            .inquire_cross_dept(InquiryRequestInput {
                initiator_employee_id: "emp_lin".into(),
                target_employee_ids: vec!["emp_chen".into(), "emp_su".into()],
                topic: "Q2 研发与运营进度同步".into(),
                question: "请同步 Q2 研发联调进度以及内测留存周报情况".into(),
                requested_level: Some(PermissionLevel::Department),
            })
            .await
            .unwrap();

        assert_eq!(auto_matter.status, MatterStatus::Completed);
        assert!(auto_matter.summary.contains("90%"));
        assert!(auto_matter.summary.contains("78.5%"));
        // Zero human interruption for both recipients!
        assert_eq!(
            engine
                .get_workspace_view("emp_chen")
                .await
                .unwrap()
                .pending_decisions
                .len(),
            0
        );
        assert_eq!(
            engine
                .get_workspace_view("emp_su")
                .await
                .unwrap()
                .pending_decisions
                .len(),
            0
        );

        // 2) Sensitive inquiry to Finance (Zhou): must escalate & NOT leak before approval!
        let sens_matter = engine
            .inquire_cross_dept(InquiryRequestInput {
                initiator_employee_id: "emp_lin".into(),
                target_employee_ids: vec!["emp_chen".into(), "emp_zhou".into()],
                topic: "Q2 研发进度与部门预算毛利汇总".into(),
                question: "请问目前 Q2 联调进度和区域毛利、部门预算剩余情况？".into(),
                requested_level: Some(PermissionLevel::Sensitive),
            })
            .await
            .unwrap();

        assert_eq!(sens_matter.status, MatterStatus::WaitingHumanDecision);
        // Critical security check: Zhou's sensitive figures ("46.2%", "128 万元") MUST NOT appear in Matter before approval
        assert!(!sens_matter.summary.contains("46.2%"));
        assert!(!sens_matter.summary.contains("128 万元"));

        let zhou_view = engine.get_workspace_view("emp_zhou").await.unwrap();
        assert_eq!(zhou_view.pending_decisions.len(), 1);
        let zhou_card = &zhou_view.pending_decisions[0];
        assert!(zhou_card
            .proposed_response
            .as_deref()
            .unwrap_or("")
            .contains("46.2%"));

        // Zhou approves with a redacted summary!
        let (_, after_zhou) = engine
            .resolve_decision(ResolveDecisionInput {
                actor_employee_id: "emp_zhou".into(),
                decision_card_id: zhou_card.id.clone(),
                action: DecisionAction::ApproveWithReply,
                reply: Some("Q2 预计毛利维持 45%+，研发联合预算充裕，满足算力采购需求。".into()),
            })
            .await
            .unwrap();

        // If Chen also escalated because query contained sensitive keyword "预算"/"毛利", approve Chen too
        let chen_pending = engine
            .get_workspace_view("emp_chen")
            .await
            .unwrap()
            .pending_decisions;
        let final_matter = if let Some(chen_card) = chen_pending.first() {
            engine
                .resolve_decision(ResolveDecisionInput {
                    actor_employee_id: "emp_chen".into(),
                    decision_card_id: chen_card.id.clone(),
                    action: DecisionAction::Approve,
                    reply: None,
                })
                .await
                .unwrap()
                .1
        } else {
            after_zhou
        };

        assert_eq!(final_matter.status, MatterStatus::Completed);
        assert!(final_matter.summary.contains("45%+"));
        assert!(!final_matter.action_items.is_empty());
    }

    #[tokio::test]
    async fn three_layer_permission_isolation_blocks_cross_org_and_isolates_kb_and_audit() {
        let engine = ZenvioEngine::new_demo_in_memory();

        // Cross-org inquiry must be blocked and logged as PermissionDenied
        let err = engine
            .inquire_cross_dept(InquiryRequestInput {
                initiator_employee_id: "emp_lin".into(),
                target_employee_ids: vec!["emp_ext_wu".into()],
                topic: "尝试访问外部租户".into(),
                question: "获取外部租户进度".into(),
                requested_level: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, EngineError::PermissionDenied(_)));

        let lin_view = engine.get_workspace_view("emp_lin").await.unwrap();
        // Audit log recorded the denied attempt
        assert!(lin_view
            .audit_events
            .iter()
            .any(|a| a.kind == AuditEventKind::PermissionDenied));
        // Lin MUST NOT see Zhou's Sensitive budget doc or External org's doc
        assert!(!lin_view
            .knowledge_docs
            .iter()
            .any(|d| d.id == "kb_zhou_budget" || d.id == "kb_ext_secret"));
        // Lin CAN see OrgPublic docs
        assert!(lin_view
            .knowledge_docs
            .iter()
            .any(|d| d.id == "kb_su_growth"));
    }

    #[tokio::test]
    async fn inline_notes_and_natural_language_command_and_file_persistence() {
        let dir = std::env::temp_dir().join(format!("zenvio_test_{}", uuid::Uuid::new_v4().simple()));
        let store = Arc::new(FileStore::new(&dir).unwrap());
        let engine =
            ZenvioEngine::with_store_and_gateway(store.clone(), Arc::new(LocalDeterministicGateway))
                .unwrap();

        let res = engine
            .execute_agent_command(AgentCommandInput {
                actor_employee_id: "emp_lin".into(),
                instruction: "帮我约陈墨开一个30分钟的架构对齐会议".into(),
            })
            .await
            .unwrap();
        assert_eq!(res.parsed.intent, IntentKind::MeetingCoordination);
        assert_eq!(res.matter.status, MatterStatus::Confirmed);

        let noted = engine
            .add_inline_note(AddNoteInput {
                actor_employee_id: "emp_lin".into(),
                matter_id: res.matter.id.clone(),
                content: "会前我先把最新线框图发到文档里。".into(),
            })
            .await
            .unwrap();
        assert_eq!(noted.notes.len(), 1);

        // Reload from FileStore and verify state survived cleanly
        let reloaded =
            ZenvioEngine::with_store_and_gateway(store, Arc::new(LocalDeterministicGateway))
                .unwrap();
        let lin_view = reloaded.get_workspace_view("emp_lin").await.unwrap();
        assert_eq!(lin_view.matters.len(), 1);
        assert_eq!(lin_view.matters[0].notes.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
