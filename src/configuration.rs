use std::env;

use anyhow::{Context, Result};
use url::Url;

#[derive(Clone, Debug)]
pub struct Configuration {
    pub port: u16,
    pub database_url: String,
    pub jwt_secret: String,
    pub session_secret: String,
    pub upload_directory: String,
    pub pdf_directory: String,
    pub amqp_url: String,
    pub environment: String,
    pub log_level: String,
}

#[derive(Clone, Debug)]
pub struct DatabaseConfiguration {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub name: String,
    pub ssl_mode: String,
}

impl Configuration {
    pub fn load() -> Result<Self> {
        let _ = dotenvy::dotenv();
        let database = DatabaseConfiguration::load()?;
        let upload_directory = variable("UPLOAD_DIR", "var/uploads/tasks");
        Ok(Self {
            port: parse_variable("PORT", 8080)?,
            database_url: variable("DATABASE_URL", &database.url(&database.name)),
            jwt_secret: variable("JWT_SECRET", "dev-jwt-secret-change-me"),
            session_secret: variable("SESSION_SECRET", "dev-session-secret-change-me"),
            pdf_directory: variable("PDF_DIR", &upload_directory),
            upload_directory,
            amqp_url: normalize_amqp_url(variable("AMQP_URL", "amqp://guest:guest@localhost:5672/")),
            environment: variable("APP_ENV", &variable("GIN_MODE", "debug")),
            log_level: variable("LOG_LEVEL", ""),
        })
    }
}

impl DatabaseConfiguration {
    pub fn load() -> Result<Self> {
        let _ = dotenvy::dotenv();
        Ok(Self {
            host: variable("DB_HOST", "localhost"),
            port: parse_variable("DB_PORT", 5432)?,
            user: variable("DB_USER", ""),
            password: variable("DB_PASSWORD", ""),
            name: variable("DB_NAME", "rust"),
            ssl_mode: variable("DB_SSLMODE", "disable"),
        })
    }

    pub fn url(&self, database_name: &str) -> String {
        let mut url = Url::parse("postgres://localhost").expect("base PostgreSQL URL is valid");
        url.set_host(Some(&self.host)).expect("database host is valid");
        url.set_port(Some(self.port)).expect("database port is valid");
        url.set_path(database_name);
        if !self.user.is_empty() {
            url.set_username(&self.user)
                .expect("database URL accepts a username");
            if !self.password.is_empty() {
                url.set_password(Some(&self.password))
                    .expect("database URL accepts a password");
            }
        }
        url.query_pairs_mut().append_pair("sslmode", &self.ssl_mode);
        url.into()
    }
}

fn normalize_amqp_url(value: String) -> String {
    match Url::parse(&value) {
        Ok(mut url) if url.path() == "/" => {
            url.set_path("%2f");
            url.into()
        }
        _ => value,
    }
}

fn variable(name: &str, fallback: &str) -> String {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

fn parse_variable<T>(name: &str, fallback: T) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    match env::var(name) {
        Ok(value) if !value.is_empty() => value.parse().with_context(|| format!("parse {name}")),
        _ => Ok(fallback),
    }
}
