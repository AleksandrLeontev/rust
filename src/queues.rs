use std::collections::{HashMap, HashSet};

use sqlx::{PgPool, Postgres, Transaction};
use thiserror::Error;

use crate::{
    agents,
    models::{
        Agent, Queue, QueueAgent, QueueDetails, QueueTag, Tag, TagAttribute, TagAttributeCode, TagDetails,
        TaskPriority,
    },
};

#[derive(Debug, Error)]
pub enum QueueError {
    #[error("queue system entity not found")]
    NotFound,
    #[error("name already exists")]
    NameTaken,
    #[error("at least one attribute is required")]
    AttributesRequired,
    #[error("invalid tag attribute")]
    InvalidAttribute,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Agent(#[from] agents::AgentError),
}

#[derive(Clone, Debug)]
pub struct AttributeInput {
    pub code: TagAttributeCode,
    pub value: String,
}

#[derive(Clone)]
pub struct QueueService {
    pub pool: PgPool,
}

impl QueueService {
    pub async fn list_tags(&self) -> Result<Vec<TagDetails>, QueueError> {
        let tags = sqlx::query_as::<_, Tag>("SELECT id, name, created_at FROM tags ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        let attributes = sqlx::query_as::<_, TagAttribute>(
            "SELECT id, tag_id, attribute, value FROM tag_attributes ORDER BY tag_id, attribute",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut attributes_by_tag: HashMap<i64, Vec<TagAttribute>> = HashMap::new();
        for attribute in attributes {
            attributes_by_tag
                .entry(attribute.tag_id)
                .or_default()
                .push(attribute);
        }
        Ok(tags
            .into_iter()
            .map(|tag| TagDetails {
                attributes: attributes_by_tag.remove(&tag.id).unwrap_or_default(),
                tag,
            })
            .collect())
    }

    pub async fn get_tag(&self, id: i64) -> Result<TagDetails, QueueError> {
        let tag = sqlx::query_as::<_, Tag>("SELECT id, name, created_at FROM tags WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(QueueError::NotFound)?;
        let attributes = sqlx::query_as::<_, TagAttribute>(
            "SELECT id, tag_id, attribute, value FROM tag_attributes WHERE tag_id = $1 ORDER BY attribute",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        Ok(TagDetails { tag, attributes })
    }

    pub async fn save_tag(
        &self,
        id: i64,
        name: &str,
        attributes: &[AttributeInput],
    ) -> Result<TagDetails, QueueError> {
        if attributes.is_empty() {
            return Err(QueueError::AttributesRequired);
        }
        let mut seen_codes = HashSet::new();
        for attribute in attributes {
            if !valid_attribute(attribute) || !seen_codes.insert(attribute.code) {
                return Err(QueueError::InvalidAttribute);
            }
        }

        let mut transaction = self.pool.begin().await?;
        let result = if id == 0 {
            sqlx::query_as::<_, Tag>("INSERT INTO tags (name) VALUES ($1) RETURNING id, name, created_at")
                .bind(name.trim())
                .fetch_optional(&mut *transaction)
                .await
        } else {
            sqlx::query_as::<_, Tag>("UPDATE tags SET name = $2 WHERE id = $1 RETURNING id, name, created_at")
                .bind(id)
                .bind(name.trim())
                .fetch_optional(&mut *transaction)
                .await
        };
        let tag = match result {
            Ok(Some(tag)) => tag,
            Ok(None) => return Err(QueueError::NotFound),
            Err(error) => return Err(map_name_error(error)),
        };
        sqlx::query("DELETE FROM tag_attributes WHERE tag_id = $1")
            .bind(tag.id)
            .execute(&mut *transaction)
            .await?;
        for attribute in attributes {
            sqlx::query("INSERT INTO tag_attributes (tag_id, attribute, value) VALUES ($1, $2, $3)")
                .bind(tag.id)
                .bind(attribute.code)
                .bind(attribute.value.trim())
                .execute(&mut *transaction)
                .await?;
        }
        rebuild_task_tags(&mut transaction).await?;
        rebuild_task_queues(&mut transaction).await?;
        transaction.commit().await?;
        self.get_tag(tag.id).await
    }

    pub async fn delete_tag(&self, id: i64) -> Result<(), QueueError> {
        let mut transaction = self.pool.begin().await?;
        let deleted = sqlx::query("DELETE FROM tags WHERE id = $1")
            .bind(id)
            .execute(&mut *transaction)
            .await?
            .rows_affected();
        if deleted == 0 {
            return Err(QueueError::NotFound);
        }
        rebuild_task_tags(&mut transaction).await?;
        rebuild_task_queues(&mut transaction).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn list_queues(&self) -> Result<Vec<QueueDetails>, QueueError> {
        let queues = sqlx::query_as::<_, Queue>("SELECT id, name, created_at FROM queues ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        let tags = sqlx::query_as::<_, Tag>("SELECT id, name, created_at FROM tags ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        let agents = agents::list(&self.pool).await?;
        let tag_relations = sqlx::query_as::<_, QueueTag>(
            "SELECT queue_id, tag_id FROM queue_tags ORDER BY queue_id, tag_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let agent_relations = sqlx::query_as::<_, QueueAgent>(
            "SELECT queue_id, agent_id FROM queue_agents ORDER BY queue_id, agent_id",
        )
        .fetch_all(&self.pool)
        .await?;

        let tags_by_id: HashMap<i64, Tag> = tags.into_iter().map(|tag| (tag.id, tag)).collect();
        let agents_by_id: HashMap<i64, Agent> = agents.into_iter().map(|agent| (agent.id, agent)).collect();
        let mut tags_by_queue: HashMap<i64, Vec<Tag>> = HashMap::new();
        for relation in tag_relations {
            if let Some(tag) = tags_by_id.get(&relation.tag_id) {
                tags_by_queue
                    .entry(relation.queue_id)
                    .or_default()
                    .push(tag.clone());
            }
        }
        let mut agents_by_queue: HashMap<i64, Vec<Agent>> = HashMap::new();
        for relation in agent_relations {
            if let Some(agent) = agents_by_id.get(&relation.agent_id) {
                agents_by_queue
                    .entry(relation.queue_id)
                    .or_default()
                    .push(agent.clone());
            }
        }
        Ok(queues
            .into_iter()
            .map(|queue| QueueDetails {
                tags: tags_by_queue.remove(&queue.id).unwrap_or_default(),
                agents: agents_by_queue.remove(&queue.id).unwrap_or_default(),
                queue,
            })
            .collect())
    }

    pub async fn get_queue(&self, id: i64) -> Result<QueueDetails, QueueError> {
        let queue = sqlx::query_as::<_, Queue>("SELECT id, name, created_at FROM queues WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(QueueError::NotFound)?;
        let tags = sqlx::query_as::<_, Tag>(
            "SELECT tags.id, tags.name, tags.created_at FROM tags \
             JOIN queue_tags ON queue_tags.tag_id = tags.id \
             WHERE queue_tags.queue_id = $1 ORDER BY tags.id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let agents = sqlx::query_as::<_, Agent>(
            "SELECT agents.id, agents.email, agents.password_hash, agents.created_at, agents.role \
             FROM agents JOIN queue_agents ON queue_agents.agent_id = agents.id \
             WHERE queue_agents.queue_id = $1 ORDER BY agents.id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        Ok(QueueDetails { queue, tags, agents })
    }

    pub async fn save_queue(
        &self,
        id: i64,
        name: &str,
        tag_ids: &[i64],
        agent_ids: &[i64],
    ) -> Result<QueueDetails, QueueError> {
        let mut transaction = self.pool.begin().await?;
        let result = if id == 0 {
            sqlx::query_as::<_, Queue>("INSERT INTO queues (name) VALUES ($1) RETURNING id, name, created_at")
                .bind(name.trim())
                .fetch_optional(&mut *transaction)
                .await
        } else {
            sqlx::query_as::<_, Queue>(
                "UPDATE queues SET name = $2 WHERE id = $1 RETURNING id, name, created_at",
            )
            .bind(id)
            .bind(name.trim())
            .fetch_optional(&mut *transaction)
            .await
        };
        let queue = match result {
            Ok(Some(queue)) => queue,
            Ok(None) => return Err(QueueError::NotFound),
            Err(error) => return Err(map_name_error(error)),
        };
        sqlx::query("DELETE FROM queue_tags WHERE queue_id = $1")
            .bind(queue.id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM queue_agents WHERE queue_id = $1")
            .bind(queue.id)
            .execute(&mut *transaction)
            .await?;
        for tag_id in unique_ids(tag_ids) {
            sqlx::query("INSERT INTO queue_tags (queue_id, tag_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(queue.id)
                .bind(tag_id)
                .execute(&mut *transaction)
                .await?;
        }
        for agent_id in unique_ids(agent_ids) {
            sqlx::query(
                "INSERT INTO queue_agents (queue_id, agent_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            )
            .bind(queue.id)
            .bind(agent_id)
            .execute(&mut *transaction)
            .await?;
        }
        rebuild_task_queues(&mut transaction).await?;
        transaction.commit().await?;
        self.get_queue(queue.id).await
    }

    pub async fn delete_queue(&self, id: i64) -> Result<(), QueueError> {
        let deleted = sqlx::query("DELETE FROM queues WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if deleted == 0 {
            return Err(QueueError::NotFound);
        }
        Ok(())
    }
}

pub async fn rebuild_task_tags(transaction: &mut Transaction<'_, Postgres>) -> Result<(), QueueError> {
    sqlx::query(
        "WITH attributes AS ( \
             SELECT tag_id, \
                    MAX(value) FILTER (WHERE attribute = 'title') AS title, \
                    MAX(value) FILTER (WHERE attribute = 'description') AS description, \
                    MAX(value) FILTER (WHERE attribute = 'priority') AS priority \
             FROM tag_attributes GROUP BY tag_id \
         ), deleted AS (DELETE FROM task_tags) \
         INSERT INTO task_tags (task_id, tag_id) \
         SELECT tasks.id, attributes.tag_id FROM tasks JOIN attributes ON \
             (attributes.title IS NULL OR attributes.title = tasks.title) \
             AND (attributes.description IS NULL OR attributes.description = tasks.description) \
             AND (attributes.priority IS NULL OR attributes.priority = tasks.priority::TEXT) \
         ON CONFLICT DO NOTHING",
    )
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

pub async fn rebuild_task_queues(transaction: &mut Transaction<'_, Postgres>) -> Result<(), QueueError> {
    sqlx::query(
        "WITH deleted AS (DELETE FROM task_queues) \
         INSERT INTO task_queues (task_id, queue_id) \
         SELECT DISTINCT task_tags.task_id, queue_tags.queue_id FROM task_tags \
         JOIN queue_tags ON queue_tags.tag_id = task_tags.tag_id ON CONFLICT DO NOTHING",
    )
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

fn valid_attribute(attribute: &AttributeInput) -> bool {
    if attribute.value.trim().is_empty() {
        return false;
    }
    match attribute.code {
        TagAttributeCode::Title | TagAttributeCode::Description => true,
        TagAttributeCode::Priority => attribute.value.parse::<TaskPriority>().is_ok(),
    }
}

fn unique_ids(ids: &[i64]) -> Vec<i64> {
    let mut seen = HashSet::new();
    ids.iter()
        .copied()
        .filter(|id| *id > 0 && seen.insert(*id))
        .collect()
}

fn map_name_error(error: sqlx::Error) -> QueueError {
    if error
        .as_database_error()
        .and_then(|database_error| database_error.code())
        .is_some_and(|code| code == "23505")
    {
        QueueError::NameTaken
    } else {
        QueueError::Database(error)
    }
}
