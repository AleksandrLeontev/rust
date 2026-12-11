use sqlx::PgPool;
use thiserror::Error;

use crate::models::User;

#[derive(Debug, Error)]
pub enum UserError {
    #[error("user not found")]
    NotFound,
    #[error("email already registered")]
    EmailTaken,
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Password(#[from] bcrypt::BcryptError),
}

pub async fn create(pool: &PgPool, email: &str, password_hash: &str) -> Result<User, UserError> {
    sqlx::query_as::<_, User>(
        "INSERT INTO users (email, password_hash) VALUES ($1, $2)  \
         RETURNING id, email, password_hash, created_at",
    )
    .bind(email)
    .bind(password_hash)
    .fetch_one(pool)
    .await
    .map_err(|error| {
        if error
            .as_database_error()
            .and_then(|database_error| database_error.code())
            .is_some_and(|code| code == "23505")
        {
            UserError::EmailTaken
        } else {
            UserError::Database(error)
        }
    })
}

pub async fn by_email(pool: &PgPool, email: &str) -> Result<User, UserError> {
    sqlx::query_as::<_, User>("SELECT id, email, password_hash, created_at FROM users WHERE email = $1")
        .bind(email)
        .fetch_optional(pool)
        .await?
        .ok_or(UserError::NotFound)
}

pub async fn by_id(pool: &PgPool, id: i64) -> Result<User, UserError> {
    sqlx::query_as::<_, User>("SELECT id, email, password_hash, created_at FROM users WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(UserError::NotFound)
}

pub async fn register(pool: &PgPool, email: &str, password: &str) -> Result<User, UserError> {
    let password_hash = bcrypt::hash(password, bcrypt::DEFAULT_COST)?;
    create(pool, email, &password_hash).await
}

pub async fn authenticate(pool: &PgPool, email: &str, password: &str) -> Result<User, UserError> {
    match by_email(pool, email).await {
        Ok(user) if bcrypt::verify(password, &user.password_hash).unwrap_or(false) => Ok(user),
        _ => Err(UserError::InvalidCredentials),
    }
}
