use std::time::Duration;

use anyhow::{Context, Result};
use sqlx::{Connection, PgConnection, PgPool, postgres::PgPoolOptions};

use crate::{
    agents,
    configuration::DatabaseConfiguration,
    models::{Agent, AgentRole, Tag, TagAttributeCode, TaskPriority},
    queues, users,
};

const MAINTENANCE_DATABASE: &str = "postgres";

pub async fn connect(database_url: &str) -> Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await
        .with_context(|| "connect to PostgreSQL; run `cargo run --bin database -- setup` first")?;
    Ok(pool)
}

pub async fn ensure_database(configuration: &DatabaseConfiguration) -> Result<bool> {
    let mut connection = PgConnection::connect(&configuration.url(MAINTENANCE_DATABASE))
        .await
        .context("connect to maintenance database")?;
    let exists = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM pg_database WHERE datname = $1)")
        .bind(&configuration.name)
        .fetch_one(&mut connection)
        .await?;
    if exists {
        return Ok(false);
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE DATABASE {}",
        quote_identifier(&configuration.name)
    )))
    .execute(&mut connection)
    .await?;
    Ok(true)
}

pub async fn drop_database(configuration: &DatabaseConfiguration) -> Result<()> {
    let mut connection = PgConnection::connect(&configuration.url(MAINTENANCE_DATABASE))
        .await
        .context("connect to maintenance database")?;
    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = $1 AND pid <> pg_backend_pid()",
    )
    .bind(&configuration.name)
    .execute(&mut connection)
    .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {}",
        quote_identifier(&configuration.name)
    )))
    .execute(&mut connection)
    .await?;
    Ok(())
}

pub async fn migrate(pool: &PgPool) -> Result<()> {
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}

pub async fn seed(pool: &PgPool) -> Result<()> {
    seed_users_and_tasks(pool).await?;
    seed_agents_and_routing(pool).await
}

async fn seed_users_and_tasks(pool: &PgPool) -> Result<()> {
    let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await?;
    if count > 0 {
        tracing::info!("seed: users already exist, skipping");
        return Ok(());
    }
    let seeds = [
        (
            "demo@example.com",
            vec!["Изучить основы Go", "Разобраться с Gin", "Сравнить с Rails"],
        ),
        (
            "alex@example.com",
            vec!["Настроить окружение", "Написать первый endpoint"],
        ),
    ];
    for (email, task_titles) in seeds {
        let user = users::register(pool, email, "password123").await?;
        for title in &task_titles {
            sqlx::query(
                "INSERT INTO tasks (user_id, title, description, priority) VALUES ($1, $2, $3, 'medium')",
            )
            .bind(user.id)
            .bind(title)
            .bind("Демонстрационная задача")
            .execute(pool)
            .await?;
        }
        tracing::info!(
            email,
            tasks = task_titles.len(),
            "seed: user created with password password123"
        );
    }
    Ok(())
}

async fn seed_agents_and_routing(pool: &PgPool) -> Result<()> {
    let agent = ensure_agent(pool, "agent@example.com", AgentRole::Admin).await?;
    ensure_agent(pool, "admin@example.com", AgentRole::Admin).await?;
    let queue = sqlx::query_as::<_, (i64,)>(
        "INSERT INTO queues (name) VALUES ('default') \
         ON CONFLICT (name) DO UPDATE SET name = EXCLUDED.name RETURNING id",
    )
    .fetch_one(pool)
    .await?
    .0;
    for priority in [TaskPriority::High, TaskPriority::Medium, TaskPriority::Low] {
        let tag = sqlx::query_as::<_, Tag>(
            "INSERT INTO tags (name) VALUES ($1) \
             ON CONFLICT (name) DO UPDATE SET name = EXCLUDED.name RETURNING id, name, created_at",
        )
        .bind(format!("priority-{}", priority.as_str()))
        .fetch_one(pool)
        .await?;
        sqlx::query(
            "INSERT INTO tag_attributes (tag_id, attribute, value) VALUES ($1, $2, $3) \
             ON CONFLICT (tag_id, attribute) DO UPDATE SET value = EXCLUDED.value",
        )
        .bind(tag.id)
        .bind(TagAttributeCode::Priority)
        .bind(priority.as_str())
        .execute(pool)
        .await?;
        sqlx::query("INSERT INTO queue_tags (queue_id, tag_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(queue)
            .bind(tag.id)
            .execute(pool)
            .await?;
    }
    sqlx::query("INSERT INTO queue_agents (queue_id, agent_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(queue)
        .bind(agent.id)
        .execute(pool)
        .await?;
    let mut transaction = pool.begin().await?;
    queues::rebuild_task_tags(&mut transaction).await?;
    queues::rebuild_task_queues(&mut transaction).await?;
    transaction.commit().await?;
    tracing::info!("seed: default queue, priority tags and agent assignment are ready");
    Ok(())
}

async fn ensure_agent(pool: &PgPool, email: &str, role: AgentRole) -> Result<Agent> {
    match agents::by_email(pool, email).await {
        Ok(agent) if agent.role == role => Ok(agent),
        Ok(agent) => Ok(agents::change_role(pool, 0, agent.id, role).await?),
        Err(agents::AgentError::NotFound) => {
            let agent = agents::register(pool, email, "password123", role).await?;
            tracing::info!(
                email,
                role = role.as_str(),
                "seed: agent created with password password123"
            );
            Ok(agent)
        }
        Err(error) => Err(error.into()),
    }
}

fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}
