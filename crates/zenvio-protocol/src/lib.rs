pub mod a2a;
pub mod approval;
pub mod domain;
pub mod sync;
pub mod workbench;

pub use a2a::*;
pub use approval::*;
pub use domain::*;
pub use sync::*;
pub use workbench::*;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_dual_entity_principals() {
        let human = Principal {
            id: "human_lin".to_string(),
            kind: PrincipalKind::Human,
            owner_human_id: None,
            display_name: "林岚".to_string(),
            handle: "@linlan".to_string(),
            avatar_url: None,
            workspace_id: "ws_zenvio".to_string(),
            status: PrincipalStatus::Online,
            created_at: "2026-12-27T09:00:00Z".to_string(),
            updated_at: "2026-12-27T09:00:00Z".to_string(),
        };
        let agent = Principal {
            id: "agent_lin".to_string(),
            kind: PrincipalKind::PersonalAgent,
            owner_human_id: Some(human.id.clone()),
            display_name: "静使 · 林岚".to_string(),
            handle: "@agent.linlan".to_string(),
            avatar_url: None,
            workspace_id: "ws_zenvio".to_string(),
            status: PrincipalStatus::Online,
            created_at: "2026-12-27T09:00:00Z".to_string(),
            updated_at: "2026-12-27T09:00:00Z".to_string(),
        };

        let serialized = serde_json::to_string(&agent).expect("serialize agent");
        assert!(serialized.contains("\"kind\":\"personal_agent\""));
        assert!(serialized.contains("\"ownerHumanId\":\"human_lin\""));

        let decoded: Principal = serde_json::from_str(&serialized).expect("deserialize agent");
        assert_eq!(decoded, agent);
    }

    #[test]
    fn round_trips_ws_frames_and_approval_request() {
        let frame = WsClientFrame::MessageSend {
            client_msg_id: "cmsg_1".to_string(),
            conversation_id: "conv_1".to_string(),
            sender_principal_id: "human_lin".to_string(),
            on_behalf_of_human_id: None,
            reply_to_message_id: None,
            msg_type: MessageType::Text,
            content: json!({ "text": "你好，静使" }),
        };
        let raw = serde_json::to_string(&frame).expect("serialize frame");
        assert!(raw.contains("\"type\":\"message.send\""));
        let parsed: WsClientFrame = serde_json::from_str(&raw).expect("deserialize frame");
        assert_eq!(parsed, frame);

        let approval = ApprovalRequest {
            id: "appr_1".to_string(),
            conversation_id: "conv_1".to_string(),
            message_id: Some("msg_1".to_string()),
            agent_principal_id: "agent_lin".to_string(),
            action_type: ApprovalActionType::SendMessage,
            target_summary: "产品研发协同群".to_string(),
            payload: json!({ "text": "已整理本周同步结论，请查收。" }),
            edited_payload: None,
            execution_result: None,
            rationale: "对外发送群消息默认需要主人审批".to_string(),
            status: ApprovalStatus::Pending,
            matched_rule_id: None,
            decided_at: None,
            created_at: "2026-12-27T09:10:00Z".to_string(),
        };
        let encoded = serde_json::to_string(&approval).expect("serialize approval");
        let decoded: ApprovalRequest = serde_json::from_str(&encoded).expect("deserialize approval");
        assert_eq!(decoded, approval);
    }

    #[test]
    fn round_trips_a2a_task_and_capability_card() {
        let card = AgentCapabilityCard {
            agent_id: "agent_lin".to_string(),
            name: "静使 · 林岚".to_string(),
            description: "负责信息摘要、日程协调与审批起草".to_string(),
            capabilities: vec!["summarize".to_string(), "schedule_coordinate".to_string()],
            protocol_version: "0.1".to_string(),
            local_only: true,
        };
        let task = A2aTask {
            id: "a2a_1".to_string(),
            initiator_principal_id: "agent_lin".to_string(),
            target_agent_id: "agent_chen".to_string(),
            conversation_id: Some("conv_group_rnd".to_string()),
            title: "协调周三评审时间".to_string(),
            status: A2aTaskStatus::WaitingApproval,
            summary: Some("等待主人确认群通知草稿".to_string()),
            approval_request_id: Some("appr_1".to_string()),
            created_at: "2026-12-27T09:15:00Z".to_string(),
            updated_at: "2026-12-27T09:15:00Z".to_string(),
        };

        let card_json = serde_json::to_string(&card).expect("serialize card");
        let task_json = serde_json::to_string(&task).expect("serialize task");
        assert_eq!(
            serde_json::from_str::<AgentCapabilityCard>(&card_json).expect("decode card"),
            card
        );
        assert_eq!(
            serde_json::from_str::<A2aTask>(&task_json).expect("decode task"),
            task
        );
    }
}
