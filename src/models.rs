use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, sqlx::Type, PartialEq, Eq)]
#[sqlx(type_name = "task_priority", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum TaskPriority {
    Low,
    #[default]
    Medium,
    High,
}

impl TaskPriority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

impl FromStr for TaskPriority {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            _ => Err("priority must be low, medium or high".to_owned()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, sqlx::Type, PartialEq, Eq)]
#[sqlx(type_name = "agent_role", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum AgentRole {
    #[default]
    Agent,
    Admin,
}

impl AgentRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Admin => "admin",
        }
    }
}

impl FromStr for AgentRole {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "agent" => Ok(Self::Agent),
            "admin" => Ok(Self::Admin),
            _ => Err("role must be agent or admin".to_owned()),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, sqlx::Type, PartialEq, Eq, Hash)]
#[sqlx(type_name = "tag_attribute_code", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum TagAttributeCode {
    Priority,
    Description,
    Title,
}

impl TagAttributeCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Priority => "priority",
            Self::Description => "description",
            Self::Title => "title",
        }
    }
}

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct User {
    pub id: i64,
    pub email: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct Agent {
    pub id: i64,
    pub email: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub created_at: DateTime<Utc>,
    pub role: AgentRole,
}

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct Task {
    pub id: i64,
    #[serde(skip_serializing)]
    pub user_id: i64,
    pub title: String,
    pub done: bool,
    pub created_at: DateTime<Utc>,
    pub description: String,
    pub image_url: Option<String>,
    pub priority: TaskPriority,
    pub assigned_agent_id: Option<i64>,
    pub assigned_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct TaskPdf {
    pub id: i64,
    pub task_id: i64,
    pub pdf_url: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct TagAttribute {
    pub id: i64,
    pub tag_id: i64,
    pub attribute: TagAttributeCode,
    pub value: String,
}

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct Queue {
    pub id: i64,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, FromRow)]
pub struct QueueTag {
    pub queue_id: i64,
    pub tag_id: i64,
}

#[derive(Clone, Debug, FromRow)]
pub struct QueueAgent {
    pub queue_id: i64,
    pub agent_id: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct TagDetails {
    pub tag: Tag,
    pub attributes: Vec<TagAttribute>,
}

#[derive(Clone, Debug, Serialize)]
pub struct QueueDetails {
    pub queue: Queue,
    pub tags: Vec<Tag>,
    pub agents: Vec<Agent>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentTaskView {
    #[serde(flatten)]
    pub task: Task,
    pub status: String,
    pub can_complete: bool,
}
