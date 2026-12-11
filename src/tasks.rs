use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use sqlx::{PgPool, Postgres, Transaction};
use thiserror::Error;

use crate::{
    messaging::TaskPublisher,
    models::{Task, TaskPdf, TaskPriority},
};

pub const MAX_IMAGE_SIZE: usize = 5 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum TaskError {
    #[error("task not found")]
    NotFound,
    #[error("no tasks available")]
    NoTasks,
    #[error("image is larger than 5 MB")]
    ImageTooLarge,
    #[error("image must be a valid JPEG, PNG or GIF")]
    InvalidImage,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Messaging(#[from] anyhow::Error),
    #[error(transparent)]
    Pdf(#[from] genpdf::error::Error),
    #[error(transparent)]
    Background(#[from] tokio::task::JoinError),
}

#[derive(Clone, Debug)]
pub struct TaskImage {
    pub filename: String,
    pub content: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct TaskInput {
    pub title: String,
    pub description: String,
    pub priority: TaskPriority,
    pub image_url: Option<String>,
    pub image: Option<TaskImage>,
}

#[derive(Clone)]
pub struct FileImageStore {
    directory: PathBuf,
}

impl FileImageStore {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    pub async fn save(&self, image: &TaskImage) -> Result<String, TaskError> {
        if image.content.len() > MAX_IMAGE_SIZE {
            return Err(TaskError::ImageTooLarge);
        }
        let format = image::guess_format(&image.content).map_err(|_| TaskError::InvalidImage)?;
        if !matches!(
            format,
            image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::Gif
        ) {
            return Err(TaskError::InvalidImage);
        }
        image::load_from_memory_with_format(&image.content, format).map_err(|_| TaskError::InvalidImage)?;

        let extension = Path::new(&image.filename)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_lowercase)
            .filter(|extension| matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "gif"))
            .map(|extension| format!(".{extension}"))
            .unwrap_or_else(|| ".image".to_owned());
        let filename = format!("{}{}", uuid::Uuid::new_v4().simple(), extension);
        tokio::fs::create_dir_all(&self.directory).await?;
        let destination = self.directory.join(&filename);
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
            .await?;
        if let Err(error) = tokio::io::AsyncWriteExt::write_all(&mut file, &image.content).await {
            drop(file);
            let _ = tokio::fs::remove_file(&destination).await;
            return Err(TaskError::Io(error));
        }
        Ok(format!("/uploads/{filename}"))
    }

    pub async fn remove(&self, image_url: Option<&str>) {
        let Some(filename) = image_url.and_then(|url| url.strip_prefix("/uploads/")) else {
            return;
        };
        let path = Path::new(filename);
        if filename.is_empty() || path.file_name().and_then(|name| name.to_str()) != Some(filename) {
            return;
        }
        let _ = tokio::fs::remove_file(self.directory.join(filename)).await;
    }
}

#[derive(Clone)]
pub struct TaskService {
    pub pool: PgPool,
    pub images: FileImageStore,
    pub publisher: Arc<TaskPublisher>,
}

impl TaskService {
    pub async fn list(&self, user_id: i64) -> Result<Vec<Task>, TaskError> {
        Ok(sqlx::query_as::<_, Task>(
            "SELECT id, user_id, title, done, created_at, description, image_url, priority, \
                    assigned_agent_id, assigned_at FROM tasks WHERE user_id = $1 ORDER BY id DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn list_all(&self) -> Result<Vec<Task>, TaskError> {
        Ok(sqlx::query_as::<_, Task>(
            "SELECT id, user_id, title, done, created_at, description, image_url, priority, \
                    assigned_agent_id, assigned_at FROM tasks \
             ORDER BY done, assigned_agent_id IS NOT NULL, created_at DESC, id DESC",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn get(&self, user_id: i64, id: i64) -> Result<Task, TaskError> {
        sqlx::query_as::<_, Task>(
            "SELECT id, user_id, title, done, created_at, description, image_url, priority, \
                    assigned_agent_id, assigned_at FROM tasks WHERE id = $1 AND user_id = $2",
        )
        .bind(id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(TaskError::NotFound)
    }

    pub async fn get_by_id(&self, id: i64) -> Result<Task, TaskError> {
        find_by_id(&self.pool, id).await
    }

    pub async fn create(&self, user_id: i64, input: TaskInput) -> Result<Task, TaskError> {
        let uploaded_image = match &input.image {
            Some(image) => Some(self.images.save(image).await?),
            None => None,
        };
        let image_url = uploaded_image.as_ref().or(input.image_url.as_ref());
        let mut transaction = self.pool.begin().await?;
        let created = sqlx::query_as::<_, Task>(
            "INSERT INTO tasks (user_id, title, description, image_url, priority) \
             VALUES ($1, $2, $3, $4, $5) \
             RETURNING id, user_id, title, done, created_at, description, image_url, priority, \
                       assigned_agent_id, assigned_at",
        )
        .bind(user_id)
        .bind(input.title.trim())
        .bind(input.description.trim())
        .bind(image_url)
        .bind(input.priority)
        .fetch_one(&mut *transaction)
        .await;
        let created = match created {
            Ok(task) => task,
            Err(error) => {
                self.images.remove(uploaded_image.as_deref()).await;
                return Err(TaskError::Database(error));
            }
        };
        if let Err(error) = synchronize_routing(&mut transaction, &created).await {
            self.images.remove(uploaded_image.as_deref()).await;
            return Err(error);
        }
        transaction.commit().await?;
        self.publisher.publish_task_created(created.id).await?;
        Ok(created)
    }

    pub async fn update(&self, existing: &Task, input: TaskInput) -> Result<Task, TaskError> {
        let uploaded_image = match &input.image {
            Some(image) => Some(self.images.save(image).await?),
            None => None,
        };
        let image_url = uploaded_image.as_ref().or(input.image_url.as_ref());
        let mut transaction = self.pool.begin().await?;
        let updated = sqlx::query_as::<_, Task>(
            "UPDATE tasks SET title = $3, description = $4, image_url = $5, priority = $6 \
             WHERE id = $1 AND user_id = $2 \
             RETURNING id, user_id, title, done, created_at, description, image_url, priority, \
                       assigned_agent_id, assigned_at",
        )
        .bind(existing.id)
        .bind(existing.user_id)
        .bind(input.title.trim())
        .bind(input.description.trim())
        .bind(image_url)
        .bind(input.priority)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(updated) = updated else {
            self.images.remove(uploaded_image.as_deref()).await;
            return Err(TaskError::NotFound);
        };
        if let Err(error) = synchronize_routing(&mut transaction, &updated).await {
            self.images.remove(uploaded_image.as_deref()).await;
            return Err(error);
        }
        transaction.commit().await?;
        if uploaded_image.is_some() {
            self.images.remove(existing.image_url.as_deref()).await;
        }
        Ok(updated)
    }

    pub async fn delete(&self, user_id: i64, id: i64) -> Result<(), TaskError> {
        let existing = self.get(user_id, id).await?;
        let existing_pdf = self.pdf(id).await.ok();
        let deleted = sqlx::query("DELETE FROM tasks WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if deleted == 0 {
            return Err(TaskError::NotFound);
        }
        self.images.remove(existing.image_url.as_deref()).await;
        if let Some(pdf) = existing_pdf {
            self.images.remove(Some(&pdf.pdf_url)).await;
        }
        Ok(())
    }

    pub async fn claim_next(&self, agent_id: i64) -> Result<Task, TaskError> {
        sqlx::query_as::<_, Task>(
            "WITH next_task AS ( \
                 SELECT tasks.id FROM tasks \
                 WHERE tasks.done = FALSE AND tasks.assigned_agent_id IS NULL \
                   AND EXISTS ( \
                       SELECT 1 FROM task_queues \
                       JOIN queue_agents ON queue_agents.queue_id = task_queues.queue_id \
                       WHERE task_queues.task_id = tasks.id AND queue_agents.agent_id = $1 \
                   ) \
                 ORDER BY CASE tasks.priority WHEN 'high' THEN 1 WHEN 'medium' THEN 2 WHEN 'low' THEN 3 END, \
                          tasks.created_at, tasks.id \
                 FOR UPDATE SKIP LOCKED LIMIT 1 \
             ) \
             UPDATE tasks SET assigned_agent_id = $1, assigned_at = now() \
             FROM next_task WHERE tasks.id = next_task.id \
             RETURNING tasks.id, tasks.user_id, tasks.title, tasks.done, tasks.created_at, \
                       tasks.description, tasks.image_url, tasks.priority, tasks.assigned_agent_id, tasks.assigned_at"
        )
        .bind(agent_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(TaskError::NoTasks)
    }

    pub async fn complete(&self, agent_id: i64, id: i64) -> Result<Task, TaskError> {
        sqlx::query_as::<_, Task>(
            "UPDATE tasks SET done = TRUE WHERE id = $1 AND assigned_agent_id = $2 AND done = FALSE \
             RETURNING id, user_id, title, done, created_at, description, image_url, priority, \
                       assigned_agent_id, assigned_at",
        )
        .bind(id)
        .bind(agent_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(TaskError::NotFound)
    }

    pub async fn save_pdf(&self, task_id: i64, pdf_url: &str) -> Result<TaskPdf, TaskError> {
        store_pdf(&self.pool, task_id, pdf_url).await
    }

    pub async fn pdf(&self, task_id: i64) -> Result<TaskPdf, TaskError> {
        sqlx::query_as::<_, TaskPdf>(
            "SELECT id, task_id, pdf_url, created_at FROM task_pdfs WHERE task_id = $1",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(TaskError::NotFound)
    }

    pub async fn pdf_urls(&self, user_id: i64) -> Result<HashMap<i64, String>, TaskError> {
        let rows = sqlx::query_as::<_, (i64, String)>(
            "SELECT task_pdfs.task_id, task_pdfs.pdf_url FROM task_pdfs \
             JOIN tasks ON tasks.id = task_pdfs.task_id WHERE tasks.user_id = $1",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().collect())
    }
}

pub async fn find_by_id(pool: &PgPool, id: i64) -> Result<Task, TaskError> {
    sqlx::query_as::<_, Task>(
        "SELECT id, user_id, title, done, created_at, description, image_url, priority, \
               assigned_agent_id, assigned_at FROM tasks WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or(TaskError::NotFound)
}

pub async fn store_pdf(pool: &PgPool, task_id: i64, pdf_url: &str) -> Result<TaskPdf, TaskError> {
    sqlx::query_as::<_, TaskPdf>(
        "INSERT INTO task_pdfs (task_id, pdf_url) VALUES ($1, $2) \
         ON CONFLICT (task_id) DO UPDATE SET pdf_url = EXCLUDED.pdf_url \
         RETURNING id, task_id, pdf_url, created_at",
    )
    .bind(task_id)
    .bind(pdf_url)
    .fetch_one(pool)
    .await
    .map_err(|error| {
        if error
            .as_database_error()
            .and_then(|database_error| database_error.code())
            .is_some_and(|code| code == "23503")
        {
            TaskError::NotFound
        } else {
            TaskError::Database(error)
        }
    })
}

async fn synchronize_routing(
    transaction: &mut Transaction<'_, Postgres>,
    task: &Task,
) -> Result<(), TaskError> {
    sqlx::query("DELETE FROM task_tags WHERE task_id = $1")
        .bind(task.id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query(
        "WITH attributes AS ( \
             SELECT tag_id, \
                    MAX(value) FILTER (WHERE attribute = 'title') AS title, \
                    MAX(value) FILTER (WHERE attribute = 'description') AS description, \
                    MAX(value) FILTER (WHERE attribute = 'priority') AS priority \
             FROM tag_attributes GROUP BY tag_id \
         ) \
         INSERT INTO task_tags (task_id, tag_id) \
         SELECT $1::BIGINT, tag_id FROM attributes \
         WHERE (title IS NULL OR title = $2::TEXT) \
           AND (description IS NULL OR description = $3::TEXT) \
           AND (priority IS NULL OR priority = $4::TEXT) \
         ON CONFLICT DO NOTHING",
    )
    .bind(task.id)
    .bind(&task.title)
    .bind(&task.description)
    .bind(task.priority.as_str())
    .execute(&mut **transaction)
    .await?;
    sqlx::query("DELETE FROM task_queues WHERE task_id = $1")
        .bind(task.id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query(
        "INSERT INTO task_queues (task_id, queue_id) \
         SELECT DISTINCT $1::BIGINT, queue_tags.queue_id FROM task_tags \
         JOIN queue_tags ON queue_tags.tag_id = task_tags.tag_id \
         WHERE task_tags.task_id = $1::BIGINT ON CONFLICT DO NOTHING",
    )
    .bind(task.id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}
