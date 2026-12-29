//! Multi-tenant Organization / Department / Employee / Personal Agent directory models.

use serde::{Deserialize, Serialize};
use zenvio_protocol::{AgentId, DepartmentId, EmployeeId, OrgId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Organization {
    pub id: OrgId,
    pub name: String,
    pub domain: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Department {
    pub id: DepartmentId,
    pub org_id: OrgId,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalAgent {
    pub id: AgentId,
    pub org_id: OrgId,
    pub owner_employee_id: EmployeeId,
    pub display_name: String,
    pub persona: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Employee {
    pub id: EmployeeId,
    pub org_id: OrgId,
    pub department_id: DepartmentId,
    pub department_name: String,
    pub name: String,
    pub role: String,
    pub email: String,
    pub agent_id: AgentId,
    pub agent_name: String,
    pub avatar_initials: String,
}
