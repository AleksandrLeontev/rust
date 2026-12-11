use sqlx::PgPool;
use thiserror::Error;

use crate::models::{Agent, AgentRole};

#[derive(Debug, Error)]
pub enum AgentError {
    #[error("agent not found")]
    NotFound,
    #[error("email already registered")]
    EmailTaken,
    #[error("cannot change own role")]
    CannotChangeOwnRole,
    #[error("invalid agent role")]
    InvalidRole,
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Password(#[from] bcrypt::BcryptError),
}

pub async fn create(
    pool: &PgPool,
    email: &str,
    password_hash: &str,
    role: AgentRole,
) -> Result<Agent, AgentError> {
    sqlx::query_as::<_, Agent>(
        "INSERT INTO agents (email, password_hash, role) VALUES ($1, $2, $3) \
         RETURNING id, email, password_hash, created_at, role",
    )
    .bind(email)
    .bind(password_hash)
    .bind(role)
    .fetch_one(pool)
    .await
    .map_err(|error| {
        if error
            .as_database_error()
            .and_then(|database_error| database_error.code())
            .is_some_and(|code| code == "23505")
        {
            AgentError::EmailTaken
        } else {
            AgentError::Database(error)
        }
    })
}

pub async fn by_email(pool: &PgPool, email: &str) -> Result<Agent, AgentError> {
    sqlx::query_as::<_, Agent>(
        "SELECT id, email, password_hash, created_at, role FROM agents WHERE email = $1",
    )
    .bind(email)
    .fetch_optional(pool)
    .await?
    .ok_or(AgentError::NotFound)
}

pub async fn by_id(pool: &PgPool, id: i64) -> Result<Agent, AgentError> {
    sqlx::query_as::<_, Agent>("SELECT id, email, password_hash, created_at, role FROM agents WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(AgentError::NotFound)
}

pub async fn list(pool: &PgPool) -> Result<Vec<Agent>, AgentError> {
    Ok(sqlx::query_as::<_, Agent>(
        "SELECT id, email, password_hash, created_at, role FROM agents ORDER BY email",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn change_role(
    pool: &PgPool,
    requester_id: i64,
    agent_id: i64,
    role: AgentRole,
) -> Result<Agent, AgentError> {
    if requester_id == agent_id {
        return Err(AgentError::CannotChangeOwnRole);
    }
    sqlx::query_as::<_, Agent>(
        "UPDATE agents SET role = $2 WHERE id = $1 \
         RETURNING id, email, password_hash, created_at, role",
    )
    .bind(agent_id)
    .bind(role)
    .fetch_optional(pool)
    .await?
    .ok_or(AgentError::NotFound)
}

pub async fn register(
    pool: &PgPool,
    email: &str,
    password: &str,
    role: AgentRole,
) -> Result<Agent, AgentError> {
    let password_hash = bcrypt::hash(password, bcrypt::DEFAULT_COST)?;
    create(pool, email, &password_hash, role).await
}

pub async fn authenticate(pool: &PgPool, email: &str, password: &str) -> Result<Agent, AgentError> {
    match by_email(pool, email).await {
        Ok(agent) if bcrypt::verify(password, &agent.password_hash).unwrap_or(false) => Ok(agent),
        _ => Err(AgentError::InvalidCredentials),
    }
}
