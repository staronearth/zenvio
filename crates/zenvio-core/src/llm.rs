//! Unified OpenAI-compatible Model Gateway with zero-API-key deterministic local fallback.

use async_trait::async_trait;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zenvio_protocol::{
    new_id, ActionItem, EmployeeId, EnvelopeStatus, IntentKind, Matter, PermissionLevel,
};

use crate::directory::Employee;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedInstruction {
    pub intent: IntentKind,
    pub title: String,
    pub goal: String,
    pub target_employee_ids: Vec<EmployeeId>,
    pub duration_minutes: u32,
    pub requested_permission: PermissionLevel,
    pub provider_used: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: String,
}

impl GatewayConfig {
    pub fn from_env() -> Self {
        let base_url = std::env::var("ZENVIO_LLM_BASE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let api_key = std::env::var("ZENVIO_LLM_API_KEY")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let model = std::env::var("ZENVIO_LLM_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "gpt-4o-mini".to_string());
        Self {
            base_url,
            api_key,
            model,
        }
    }

    pub fn is_remote_enabled(&self) -> bool {
        self.base_url.is_some()
    }
}

#[async_trait]
pub trait ModelGateway: Send + Sync {
    fn provider_name(&self) -> &str;

    async fn parse_instruction(
        &self,
        actor: &Employee,
        instruction: &str,
        org_employees: &[Employee],
    ) -> ParsedInstruction;

    async fn summarize_matter(
        &self,
        matter: &Matter,
        employee_names: &HashMap<EmployeeId, String>,
    ) -> String;

    async fn generate_meeting_followup(
        &self,
        title: &str,
        agenda: &str,
        participants: &[(EmployeeId, String)],
    ) -> (String, Vec<ActionItem>);
}

/// Deterministic zero-key local model gateway so tests and offline demos work immediately.
#[derive(Debug, Default, Clone)]
pub struct LocalDeterministicGateway;

impl LocalDeterministicGateway {
    pub fn parse_deterministic(
        actor: &Employee,
        instruction: &str,
        org_employees: &[Employee],
    ) -> ParsedInstruction {
        let lower = instruction.to_lowercase();
        let is_meeting = [
            "约",
            "会议",
            "开会",
            "评审",
            "对齐会",
            "日程",
            "排期会",
            "同步会",
            "meeting",
            "schedule",
            "sync",
        ]
        .iter()
        .any(|kw| lower.contains(kw));

        let intent = if is_meeting {
            IntentKind::MeetingCoordination
        } else {
            IntentKind::CrossDeptInquiry
        };

        // Match target colleagues by name or department keyword
        let mut targets: Vec<EmployeeId> = Vec::new();
        for emp in org_employees {
            if emp.id == actor.id {
                continue;
            }
            let dept_short = emp.department_name.trim_end_matches('部');
            let matched = instruction.contains(&emp.name)
                || instruction.contains(&emp.department_name)
                || (!dept_short.is_empty() && instruction.contains(dept_short))
                || lower.contains(&emp.email.to_lowercase());
            if matched && !targets.contains(&emp.id) {
                targets.push(emp.id.clone());
            }
        }

        // Fallback: pick colleagues from other departments if none explicitly mentioned
        if targets.is_empty() {
            for emp in org_employees {
                if emp.id != actor.id && emp.department_id != actor.department_id {
                    targets.push(emp.id.clone());
                }
            }
            if targets.is_empty() {
                for emp in org_employees {
                    if emp.id != actor.id {
                        targets.push(emp.id.clone());
                    }
                }
            }
            targets.truncate(2);
        }

        let duration_minutes = extract_duration_minutes(instruction).unwrap_or(30);

        let requested_permission = if ["预算", "毛利", "客户名单", "报价", "薪资", "敏感", "机密", "budget", "margin"]
            .iter()
            .any(|kw| lower.contains(kw))
        {
            PermissionLevel::Sensitive
        } else {
            PermissionLevel::Department
        };

        let title = if is_meeting {
            build_meeting_title(instruction)
        } else {
            build_inquiry_title(instruction)
        };

        ParsedInstruction {
            intent,
            title,
            goal: instruction.trim().to_string(),
            target_employee_ids: targets,
            duration_minutes,
            requested_permission,
            provider_used: "local-deterministic".to_string(),
        }
    }

    pub fn summarize_deterministic(
        matter: &Matter,
        employee_names: &HashMap<EmployeeId, String>,
    ) -> String {
        let mut lines = Vec::new();
        let total = matter.envelopes.len();
        let auto_count = matter
            .envelopes
            .iter()
            .filter(|e| {
                matches!(
                    e.status,
                    EnvelopeStatus::AutoReplied | EnvelopeStatus::Completed
                ) && e.authorization_mode == zenvio_protocol::AuthorizationMode::AutoReply
            })
            .count();
        let waiting_count = matter
            .envelopes
            .iter()
            .filter(|e| e.status == EnvelopeStatus::EscalatedToHuman)
            .count();
        let approved_count = matter
            .envelopes
            .iter()
            .filter(|e| {
                matches!(e.status, EnvelopeStatus::Approved | EnvelopeStatus::Completed)
                    && e.authorization_mode
                        == zenvio_protocol::AuthorizationMode::NeedsHumanConfirmation
            })
            .count();
        let rejected_count = matter
            .envelopes
            .iter()
            .filter(|e| e.status == EnvelopeStatus::Rejected)
            .count();

        lines.push(format!(
            "协作概况：共发出 {} 封 A2A 信封（{} 封 Agent 静默完成，{} 封人类审批通过，{} 封待决策，{} 封已拒绝）。",
            total, auto_count, approved_count, waiting_count, rejected_count
        ));

        if let Some(slot) = &matter.booked_slot {
            let cn_start = slot.start + Duration::hours(8);
            let cn_end = slot.end + Duration::hours(8);
            lines.push(format!(
                "已锁定日程：{} {} - {} (UTC+8)",
                cn_start.format("%Y-%m-%d"),
                cn_start.format("%H:%M"),
                cn_end.format("%H:%M")
            ));
        }

        for env in &matter.envelopes {
            let name = employee_names
                .get(&env.to_employee_id)
                .cloned()
                .unwrap_or_else(|| env.to_employee_id.clone());
            if let Some(resp) = &env.response_summary {
                lines.push(format!("• {}：{}", name, resp));
            }
        }

        lines.join("\n")
    }
}

#[async_trait]
impl ModelGateway for LocalDeterministicGateway {
    fn provider_name(&self) -> &str {
        "local-deterministic"
    }

    async fn parse_instruction(
        &self,
        actor: &Employee,
        instruction: &str,
        org_employees: &[Employee],
    ) -> ParsedInstruction {
        Self::parse_deterministic(actor, instruction, org_employees)
    }

    async fn summarize_matter(
        &self,
        matter: &Matter,
        employee_names: &HashMap<EmployeeId, String>,
    ) -> String {
        Self::summarize_deterministic(matter, employee_names)
    }

    async fn generate_meeting_followup(
        &self,
        title: &str,
        agenda: &str,
        participants: &[(EmployeeId, String)],
    ) -> (String, Vec<ActionItem>) {
        let due = Some(Utc::now() + Duration::days(2));
        let mut items = Vec::new();
        for (idx, (emp_id, emp_name)) in participants.iter().enumerate() {
            let desc = if idx == 0 {
                format!("整理「{}」会议纪要并确认结论归档", title)
            } else {
                format!("围绕「{}」同步本部门关键行动项与里程碑", agenda)
            };
            items.push(ActionItem {
                id: new_id("act"),
                owner_employee_id: emp_id.clone(),
                owner_name: emp_name.clone(),
                description: desc,
                due_at: due,
                done: false,
            });
        }
        let summary = format!(
            "会议「{}」已通过 A2A 协商完成排期，已生成 {} 条会后跟进行动项。",
            title,
            items.len()
        );
        (summary, items)
    }
}

/// Optional OpenAI-compatible HTTP gateway (works with OpenAI, vLLM, Ollama, LiteLLM, etc.)
/// with seamless automatic fallback to `LocalDeterministicGateway`.
pub struct OpenAiCompatibleGateway {
    config: GatewayConfig,
    client: reqwest::Client,
    fallback: LocalDeterministicGateway,
}

impl OpenAiCompatibleGateway {
    pub fn new(config: GatewayConfig) -> Self {
        Self {
            config,
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            fallback: LocalDeterministicGateway,
        }
    }

    async fn chat_completion(&self, system_prompt: &str, user_prompt: &str) -> Option<String> {
        let base_url = self.config.base_url.as_ref()?;
        let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
        let body = serde_json::json!({
            "model": self.config.model,
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        });

        let mut req = self.client.post(&endpoint).json(&body);
        if let Some(key) = &self.config.api_key {
            req = req.bearer_auth(key);
        }

        let resp = req.send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val: serde_json::Value = resp.json().await.ok()?;
        val.pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }
}

#[async_trait]
impl ModelGateway for OpenAiCompatibleGateway {
    fn provider_name(&self) -> &str {
        if self.config.is_remote_enabled() {
            "openai-compatible"
        } else {
            "local-deterministic"
        }
    }

    async fn parse_instruction(
        &self,
        actor: &Employee,
        instruction: &str,
        org_employees: &[Employee],
    ) -> ParsedInstruction {
        // Always compute deterministic baseline first, then optionally refine via remote model.
        let mut baseline = self
            .fallback
            .parse_instruction(actor, instruction, org_employees)
            .await;

        if !self.config.is_remote_enabled() {
            return baseline;
        }

        let directory_desc = org_employees
            .iter()
            .map(|e| format!("{} ({}, {})", e.id, e.name, e.department_name))
            .collect::<Vec<_>>()
            .join("; ");

        let sys = "You are Zenvio's A2A intent router. Return ONLY strict JSON with keys: intent ('meeting_coordination' or 'cross_dept_inquiry'), title (short Chinese string), duration_minutes (integer), target_employee_ids (array of ids from directory).";
        let usr = format!(
            "Actor: {} ({})\nDirectory: {}\nInstruction: {}",
            actor.name, actor.id, directory_desc, instruction
        );

        if let Some(content) = self.chat_completion(sys, &usr).await {
            let cleaned = content
                .trim()
                .trim_start_matches("```json")
                .trim_start_matches("```")
                .trim_end_matches("```")
                .trim();
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(cleaned) {
                if let Some(intent_str) = val.get("intent").and_then(|v| v.as_str()) {
                    baseline.intent = match intent_str {
                        "meeting_coordination" => IntentKind::MeetingCoordination,
                        _ => IntentKind::CrossDeptInquiry,
                    };
                }
                if let Some(title) = val.get("title").and_then(|v| v.as_str()) {
                    if !title.is_empty() {
                        baseline.title = title.to_string();
                    }
                }
                if let Some(dur) = val.get("duration_minutes").and_then(|v| v.as_u64()) {
                    if (15..=240).contains(&dur) {
                        baseline.duration_minutes = dur as u32;
                    }
                }
                if let Some(arr) = val.get("target_employee_ids").and_then(|v| v.as_array()) {
                    let valid: Vec<String> = arr
                        .iter()
                        .filter_map(|v| v.as_str())
                        .filter(|id| {
                            *id != actor.id && org_employees.iter().any(|e| e.id == *id)
                        })
                        .map(String::from)
                        .collect();
                    if !valid.is_empty() {
                        baseline.target_employee_ids = valid;
                    }
                }
                baseline.provider_used = format!("openai-compatible:{}", self.config.model);
            }
        }

        baseline
    }

    async fn summarize_matter(
        &self,
        matter: &Matter,
        employee_names: &HashMap<EmployeeId, String>,
    ) -> String {
        let baseline = self
            .fallback
            .summarize_matter(matter, employee_names)
            .await;
        if !self.config.is_remote_enabled() {
            return baseline;
        }
        let sys = "你是企业协作平台 Zenvio（静使）的个人 Agent 摘要助手。请用简洁清晰的中文汇总以下协作事项进展，不超过 180 字，不要虚构任何事实。";
        if let Some(summary) = self.chat_completion(sys, &baseline).await {
            return summary;
        }
        baseline
    }

    async fn generate_meeting_followup(
        &self,
        title: &str,
        agenda: &str,
        participants: &[(EmployeeId, String)],
    ) -> (String, Vec<ActionItem>) {
        self.fallback
            .generate_meeting_followup(title, agenda, participants)
            .await
    }
}

/// Build the default gateway from environment variables (defaults to zero-key local engine).
pub fn build_default_gateway() -> std::sync::Arc<dyn ModelGateway> {
    let cfg = GatewayConfig::from_env();
    if cfg.is_remote_enabled() {
        std::sync::Arc::new(OpenAiCompatibleGateway::new(cfg))
    } else {
        std::sync::Arc::new(LocalDeterministicGateway)
    }
}

fn extract_duration_minutes(text: &str) -> Option<u32> {
    for (pat, mins) in [
        ("90分钟", 90),
        ("60分钟", 60),
        ("45分钟", 45),
        ("30分钟", 30),
        ("15分钟", 15),
        ("1.5小时", 90),
        ("1小时", 60),
        ("半小时", 30),
        ("90 min", 90),
        ("60 min", 60),
        ("45 min", 45),
        ("30 min", 30),
    ] {
        if text.to_lowercase().contains(pat) {
            return Some(mins);
        }
    }
    None
}

fn build_meeting_title(instruction: &str) -> String {
    let trimmed = instruction.trim();
    if trimmed.chars().count() <= 22 {
        return trimmed.to_string();
    }
    let short: String = trimmed.chars().take(20).collect();
    format!("{short}…")
}

fn build_inquiry_title(instruction: &str) -> String {
    let trimmed = instruction.trim();
    if trimmed.chars().count() <= 24 {
        return trimmed.to_string();
    }
    let short: String = trimmed.chars().take(22).collect();
    format!("{short}…")
}
