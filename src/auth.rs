use chrono::{Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use thiserror::Error;

const ACCESS_LIFETIME_MINUTES: i64 = 15;
const REFRESH_LIFETIME_DAYS: i64 = 7;
pub const ACCESS_LIFETIME_SECONDS: u64 = ACCESS_LIFETIME_MINUTES as u64 * 60;
pub const USER_PRINCIPAL: &str = "user";
pub const AGENT_PRINCIPAL: &str = "agent";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Claims {
    #[serde(rename = "uid", skip_serializing_if = "Option::is_none")]
    pub user_id: Option<i64>,
    #[serde(rename = "aid", skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<i64>,
    pub principal: String,
    pub exp: usize,
    pub iat: usize,
    pub iss: String,
}

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("invalid or expired refresh token")]
    InvalidRefreshToken,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Jwt(#[from] jsonwebtoken::errors::Error),
}

#[derive(Clone)]
pub struct AuthService {
    secret: Vec<u8>,
    pool: PgPool,
}

impl AuthService {
    pub fn new(secret: &str, pool: PgPool) -> Self {
        Self {
            secret: secret.as_bytes().to_vec(),
            pool,
        }
    }

    pub fn issue_user_access(&self, user_id: i64) -> Result<String, AuthError> {
        self.issue_access(Some(user_id), None, USER_PRINCIPAL)
    }

    pub fn issue_agent_access(&self, agent_id: i64) -> Result<String, AuthError> {
        self.issue_access(None, Some(agent_id), AGENT_PRINCIPAL)
    }

    fn issue_access(
        &self,
        user_id: Option<i64>,
        agent_id: Option<i64>,
        principal: &str,
    ) -> Result<String, AuthError> {
        let now = Utc::now();
        let claims = Claims {
            user_id,
            agent_id,
            principal: principal.to_owned(),
            exp: (now + Duration::minutes(ACCESS_LIFETIME_MINUTES)).timestamp() as usize,
            iat: now.timestamp() as usize,
            iss: "golang".to_owned(),
        };
        Ok(encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(&self.secret)?,
        )?)
    }

    pub fn parse_access(&self, token: &str) -> Result<Claims, AuthError> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&["golang"]);
        Ok(decode::<Claims>(token, &DecodingKey::from_secret(&self.secret)?, &validation)?.claims)
    }

    pub async fn issue_user_refresh(&self, user_id: i64) -> Result<String, AuthError> {
        let token = random_token();
        sqlx::query("INSERT INTO refresh_tokens (token, user_id, expires_at) VALUES ($1, $2, $3)")
            .bind(&token)
            .bind(user_id)
            .bind(Utc::now() + Duration::days(REFRESH_LIFETIME_DAYS))
            .execute(&self.pool)
            .await?;
        Ok(token)
    }

    pub async fn issue_agent_refresh(&self, agent_id: i64) -> Result<String, AuthError> {
        let token = random_token();
        sqlx::query("INSERT INTO agent_refresh_tokens (token, agent_id, expires_at) VALUES ($1, $2, $3)")
            .bind(&token)
            .bind(agent_id)
            .bind(Utc::now() + Duration::days(REFRESH_LIFETIME_DAYS))
            .execute(&self.pool)
            .await?;
        Ok(token)
    }

    pub async fn rotate_user_refresh(&self, old_token: &str) -> Result<(i64, String), AuthError> {
        let mut transaction = self.pool.begin().await?;
        let user_id = sqlx::query_scalar::<_, i64>(
            "DELETE FROM refresh_tokens WHERE token = $1 AND expires_at > now() RETURNING user_id",
        )
        .bind(old_token)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AuthError::InvalidRefreshToken)?;
        let new_token = random_token();
        sqlx::query("INSERT INTO refresh_tokens (token, user_id, expires_at) VALUES ($1, $2, $3)")
            .bind(&new_token)
            .bind(user_id)
            .bind(Utc::now() + Duration::days(REFRESH_LIFETIME_DAYS))
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok((user_id, new_token))
    }

    pub async fn rotate_agent_refresh(&self, old_token: &str) -> Result<(i64, String), AuthError> {
        let mut transaction = self.pool.begin().await?;
        let agent_id = sqlx::query_scalar::<_, i64>(
            "DELETE FROM agent_refresh_tokens WHERE token = $1 AND expires_at > now() RETURNING agent_id",
        )
        .bind(old_token)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AuthError::InvalidRefreshToken)?;
        let new_token = random_token();
        sqlx::query("INSERT INTO agent_refresh_tokens (token, agent_id, expires_at) VALUES ($1, $2, $3)")
            .bind(&new_token)
            .bind(agent_id)
            .bind(Utc::now() + Duration::days(REFRESH_LIFETIME_DAYS))
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok((agent_id, new_token))
    }

    pub async fn revoke_user_refresh(&self, token: &str) -> Result<(), AuthError> {
        sqlx::query("DELETE FROM refresh_tokens WHERE token = $1")
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn revoke_agent_refresh(&self, token: &str) -> Result<(), AuthError> {
        sqlx::query("DELETE FROM agent_refresh_tokens WHERE token = $1")
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}
