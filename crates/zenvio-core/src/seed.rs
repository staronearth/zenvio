//! Pre-seeded realistic demo company (星云智造科技 Nebula Tech) + an isolated external org
//! so single-machine testing demonstrates real multi-employee A2A collaboration and 3-layer isolation.

use chrono::{DateTime, Duration, TimeZone, Utc};
use std::collections::HashMap;
use zenvio_protocol::{
    AuthorizationPolicy, CalendarEvent, KnowledgeDoc, PermissionLevel, TimeSlot,
};

use crate::directory::{Department, Employee, Organization, PersonalAgent};
use crate::persistence::WorkspaceState;

/// Compute the next workday's 09:00 Asia/Shanghai (01:00 UTC) as the deterministic demo anchor.
pub fn demo_day_start_utc() -> DateTime<Utc> {
    let now = Utc::now();
    let tomorrow = (now + Duration::days(1)).date_naive();
    Utc.from_utc_datetime(&tomorrow.and_hms_opt(1, 0, 0).expect("valid hms"))
}

pub fn seed_demo_state() -> WorkspaceState {
    let day = demo_day_start_utc(); // 09:00 UTC+8 tomorrow
    let now = Utc::now();

    let organizations = vec![
        Organization {
            id: "org_nebula".into(),
            name: "星云智造科技（Nebula Tech）".into(),
            domain: "nebula.example".into(),
        },
        Organization {
            id: "org_external".into(),
            name: "外部合作租户（External Corp）".into(),
            domain: "external.example".into(),
        },
    ];

    let departments = vec![
        Department {
            id: "dept_product".into(),
            org_id: "org_nebula".into(),
            name: "产品部".into(),
            description: "负责产品规划、路线图与客户体验".into(),
        },
        Department {
            id: "dept_eng".into(),
            org_id: "org_nebula".into(),
            name: "研发部".into(),
            description: "负责 Rust 核心引擎、Tauri 跨端与私有化部署".into(),
        },
        Department {
            id: "dept_ops".into(),
            org_id: "org_nebula".into(),
            name: "运营部".into(),
            description: "负责增长运营、客户成功与活跃留存".into(),
        },
        Department {
            id: "dept_finance".into(),
            org_id: "org_nebula".into(),
            name: "财务部".into(),
            description: "负责商业分析、预算与毛利核算".into(),
        },
        Department {
            id: "dept_ext_sales".into(),
            org_id: "org_external".into(),
            name: "外部销售部".into(),
            description: "用于验证跨组织隔离边界".into(),
        },
    ];

    let employees = vec![
        Employee {
            id: "emp_lin".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_product".into(),
            department_name: "产品部".into(),
            name: "林知微".into(),
            role: "产品负责人".into(),
            email: "lin.zhiwei@nebula.example".into(),
            agent_id: "agt_lin".into(),
            agent_name: "静使·知微".into(),
            avatar_initials: "知微".into(),
        },
        Employee {
            id: "emp_chen".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_eng".into(),
            department_name: "研发部".into(),
            name: "陈墨".into(),
            role: "研发架构师".into(),
            email: "chen.mo@nebula.example".into(),
            agent_id: "agt_chen".into(),
            agent_name: "静使·陈墨".into(),
            avatar_initials: "陈墨".into(),
        },
        Employee {
            id: "emp_su".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_ops".into(),
            department_name: "运营部".into(),
            name: "苏晚晴".into(),
            role: "增长运营经理".into(),
            email: "su.wanqing@nebula.example".into(),
            agent_id: "agt_su".into(),
            agent_name: "静使·晚晴".into(),
            avatar_initials: "晚晴".into(),
        },
        Employee {
            id: "emp_zhou".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_finance".into(),
            department_name: "财务部".into(),
            name: "周明远".into(),
            role: "财务 BP".into(),
            email: "zhou.mingyuan@nebula.example".into(),
            agent_id: "agt_zhou".into(),
            agent_name: "静使·明远".into(),
            avatar_initials: "明远".into(),
        },
        Employee {
            id: "emp_ext_wu".into(),
            org_id: "org_external".into(),
            department_id: "dept_ext_sales".into(),
            department_name: "外部销售部".into(),
            name: "吴外部".into(),
            role: "外部联系人".into(),
            email: "wu@external.example".into(),
            agent_id: "agt_ext_wu".into(),
            agent_name: "External Agent".into(),
            avatar_initials: "外部".into(),
        },
    ];

    let agents: Vec<PersonalAgent> = employees
        .iter()
        .map(|e| PersonalAgent {
            id: e.agent_id.clone(),
            org_id: e.org_id.clone(),
            owner_employee_id: e.id.clone(),
            display_name: e.agent_name.clone(),
            persona: format!("{}（{}）的专属个人代理，严格遵循三层权限策略。", e.name, e.role),
        })
        .collect();

    let mut policies = HashMap::new();

    // 林知微: balanced default
    let mut p_lin = AuthorizationPolicy::balanced("emp_lin");
    p_lin.auto_accept_cross_dept_meetings = true;
    policies.insert("emp_lin".into(), p_lin);

    // 陈墨（研发）: allows short cross-dept sync meetings (<=45m) automatically & Department KB auto-reply
    let mut p_chen = AuthorizationPolicy::balanced("emp_chen");
    p_chen.auto_accept_cross_dept_meetings = true;
    p_chen.max_auto_meeting_minutes = 45;
    p_chen.kb_auto_reply_max_level = PermissionLevel::Department;
    p_chen.allow_cross_dept_department_kb = true;
    policies.insert("emp_chen".into(), p_chen);

    // 苏晚晴（运营）: cross-dept meetings require human confirmation; OrgPublic/Department KB auto-reply; Sensitive escalates
    let mut p_su = AuthorizationPolicy::balanced("emp_su");
    p_su.auto_accept_cross_dept_meetings = false;
    p_su.kb_auto_reply_max_level = PermissionLevel::Department;
    p_su.allow_cross_dept_department_kb = true;
    policies.insert("emp_su".into(), p_su);

    // 周明远（财务）: strict finance guard — cross-dept meetings & non-OrgPublic KB require human confirmation
    let mut p_zhou = AuthorizationPolicy::balanced("emp_zhou");
    p_zhou.auto_accept_cross_dept_meetings = false;
    p_zhou.kb_auto_reply_max_level = PermissionLevel::OrgPublic;
    p_zhou.allow_cross_dept_department_kb = false;
    policies.insert("emp_zhou".into(), p_zhou);

    // External org policy
    policies.insert("emp_ext_wu".into(), AuthorizationPolicy::balanced("emp_ext_wu"));

    // Built-in calendars for tomorrow (UTC+8):
    // 09:00 = day + 0h, 10:00 = day + 1h, 11:00 = day + 2h, 14:00 = day + 5h, 15:00 = day + 6h
    // Common free slots for Lin + Chen + Su tomorrow: 11:00-12:00 (day+2h..day+3h) and 15:00-17:00 (day+6h..day+8h)!
    let calendar_events = vec![
        CalendarEvent {
            id: "cal_lin_1".into(),
            org_id: "org_nebula".into(),
            owner_employee_id: "emp_lin".into(),
            title: "产品需求早会".into(),
            slot: TimeSlot::new(day, day + Duration::minutes(60)).unwrap(), // 09:00-10:00
            attendees: vec!["emp_lin".into()],
            matter_id: None,
            visibility: PermissionLevel::Department,
            notes: "每周例会".into(),
        },
        CalendarEvent {
            id: "cal_chen_1".into(),
            org_id: "org_nebula".into(),
            owner_employee_id: "emp_chen".into(),
            title: "Rust 核心架构深度编码".into(),
            slot: TimeSlot::new(day + Duration::hours(1), day + Duration::hours(2)).unwrap(), // 10:00-11:00
            attendees: vec!["emp_chen".into()],
            matter_id: None,
            visibility: PermissionLevel::Personal,
            notes: "免打扰专注块".into(),
        },
        CalendarEvent {
            id: "cal_chen_2".into(),
            org_id: "org_nebula".into(),
            owner_employee_id: "emp_chen".into(),
            title: "CI 流水线排查".into(),
            slot: TimeSlot::new(day + Duration::hours(5), day + Duration::hours(6)).unwrap(), // 14:00-15:00
            attendees: vec!["emp_chen".into()],
            matter_id: None,
            visibility: PermissionLevel::Department,
            notes: "研发内部排障".into(),
        },
        CalendarEvent {
            id: "cal_su_1".into(),
            org_id: "org_nebula".into(),
            owner_employee_id: "emp_su".into(),
            title: "渠道增长周复盘".into(),
            slot: TimeSlot::new(day + Duration::minutes(30), day + Duration::hours(2)).unwrap(), // 09:30-11:00
            attendees: vec!["emp_su".into()],
            matter_id: None,
            visibility: PermissionLevel::Department,
            notes: "运营例会".into(),
        },
        CalendarEvent {
            id: "cal_zhou_1".into(),
            org_id: "org_nebula".into(),
            owner_employee_id: "emp_zhou".into(),
            title: "月度结账与对账".into(),
            slot: TimeSlot::new(day, day + Duration::hours(2)).unwrap(), // 09:00-11:00
            attendees: vec!["emp_zhou".into()],
            matter_id: None,
            visibility: PermissionLevel::Department,
            notes: "财务闭账".into(),
        },
    ];

    let knowledge_docs = vec![
        // Product (Lin)
        KnowledgeDoc {
            id: "kb_lin_roadmap".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_product".into(),
            owner_employee_id: "emp_lin".into(),
            title: "Zenvio Q2 产品路线图与里程碑".into(),
            tags: vec!["路线图".into(), "Q2".into(), "产品".into(), "里程碑".into()],
            content: "Q2 聚焦两大 MVP 场景：1) 会议与日程 A2A 自动协调；2) 跨部门查数与决策收件箱闭环。预计 5 月中旬完成内测，6 月初支持私有化试点。".into(),
            permission_level: PermissionLevel::OrgPublic,
            updated_at: now,
        },
        // Engineering (Chen) — Department auto-replyable
        KnowledgeDoc {
            id: "kb_chen_progress".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_eng".into(),
            owner_employee_id: "emp_chen".into(),
            title: "Q2 Tauri v2 客户端与后端联调进度".into(),
            tags: vec!["研发进度".into(), "联调".into(), "进度".into(), "Tauri".into(), "上线".into(), "Q2".into()],
            content: "截至本周：zenvio-protocol 与 zenvio-core 引擎完成度 90%；Tauri v2 桌面端已完成联调，移动端响应式适配完成 80%，预计本周五完成端到端回归测试，无阻塞风险。".into(),
            permission_level: PermissionLevel::Department,
            updated_at: now,
        },
        // Engineering (Chen) — Sensitive
        KnowledgeDoc {
            id: "kb_chen_security".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_eng".into(),
            owner_employee_id: "emp_chen".into(),
            title: "私有化主密钥轮换与灾备审计凭据".into(),
            tags: vec!["密钥".into(), "安全".into(), "灾备".into(), "凭据".into()],
            content: "主密钥采用每 90 天双人分段轮换，灾备冷库位于独立隔离网段，访问需架构师与安全官双审批。".into(),
            permission_level: PermissionLevel::Sensitive,
            updated_at: now,
        },
        // Operations (Su) — OrgPublic auto-replyable
        KnowledgeDoc {
            id: "kb_su_growth".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_ops".into(),
            owner_employee_id: "emp_su".into(),
            title: "Q2 内测活跃留存与运营周报".into(),
            tags: vec!["运营".into(), "留存".into(), "周报".into(), "进度".into(), "活跃".into(), "Q2".into()],
            content: "本周内测活跃团队 18 个，7 日留存率 78.5%，A2A 静默自动回复占比达 67%，平均减少团队日常群消息打断 54%。".into(),
            permission_level: PermissionLevel::OrgPublic,
            updated_at: now,
        },
        // Operations (Su) — Sensitive
        KnowledgeDoc {
            id: "kb_su_vip_clients".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_ops".into(),
            owner_employee_id: "emp_su".into(),
            title: "华东区头部客户名单与续约报价底线".into(),
            tags: vec!["客户名单".into(), "报价".into(), "大客户".into(), "续约".into()],
            content: "华东区 Top 3 意向私有化客户：星海能源（年框 68 万）、远景智算（年框 52 万）、明辰制造（年框 45 万），最低折扣底线 85 折。".into(),
            permission_level: PermissionLevel::Sensitive,
            updated_at: now,
        },
        // Finance (Zhou) — OrgPublic auto-replyable
        KnowledgeDoc {
            id: "kb_zhou_policy".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_finance".into(),
            owner_employee_id: "emp_zhou".into(),
            title: "差旅报销与常规采购审批流程".into(),
            tags: vec!["报销".into(), "采购".into(), "财务流程".into()],
            content: "5000 元以下常规研发工具采购由部门负责人线上审批即可，每月 25 日前提交发票进入当月结算批次。".into(),
            permission_level: PermissionLevel::OrgPublic,
            updated_at: now,
        },
        // Finance (Zhou) — Sensitive
        KnowledgeDoc {
            id: "kb_zhou_budget".into(),
            org_id: "org_nebula".into(),
            department_id: "dept_finance".into(),
            owner_employee_id: "emp_zhou".into(),
            title: "2026 Q2 区域毛利率与部门预算剩余明细".into(),
            tags: vec!["预算".into(), "毛利".into(), "财务".into(), "Q2".into(), "成本".into()],
            content: "2026 Q2 整体预计毛利率 46.2%（私有化交付 51.0%，云托管 39.5%）；产品研发联合预算当前剩余 128 万元，其中算力采购预留 40 万元。".into(),
            permission_level: PermissionLevel::Sensitive,
            updated_at: now,
        },
        // External Org doc (must NEVER be accessible from org_nebula)
        KnowledgeDoc {
            id: "kb_ext_secret".into(),
            org_id: "org_external".into(),
            department_id: "dept_ext_sales".into(),
            owner_employee_id: "emp_ext_wu".into(),
            title: "外部租户公开进度".into(),
            tags: vec!["进度".into(), "Q2".into()],
            content: "外部租户内部资料，绝不可被星云智造科技检索。".into(),
            permission_level: PermissionLevel::OrgPublic,
            updated_at: now,
        },
    ];

    WorkspaceState {
        organizations,
        departments,
        employees,
        agents,
        policies,
        calendar_events,
        knowledge_docs,
        matters: Vec::new(),
        decision_cards: Vec::new(),
        audit_events: Vec::new(),
    }
}
