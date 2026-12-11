use std::path::PathBuf;

use genpdf::{Element as _, elements, fonts, style};
use sqlx::PgPool;

use crate::{
    models::Task,
    tasks::{self, TaskError},
};

pub struct PdfGenerator {
    pool: PgPool,
    directory: PathBuf,
}

impl PdfGenerator {
    pub fn new(pool: PgPool, directory: impl Into<PathBuf>) -> Self {
        Self {
            pool,
            directory: directory.into(),
        }
    }

    pub async fn generate(&self, task_id: i64) -> Result<(), TaskError> {
        let task = tasks::find_by_id(&self.pool, task_id).await?;
        let filename = format!("task-{task_id}.pdf");
        let pdf_url = format!("/uploads/{filename}");
        let directory = self.directory.clone();
        let output_task = task.clone();
        let output_filename = filename.clone();
        tokio::task::spawn_blocking(move || write_pdf(&output_task, &directory, &output_filename)).await??;
        if let Err(error) = tasks::store_pdf(&self.pool, task_id, &pdf_url).await {
            if matches!(error, TaskError::NotFound) {
                let _ = tokio::fs::remove_file(self.directory.join(filename)).await;
            }
            return Err(error);
        }
        Ok(())
    }
}

fn write_pdf(task: &Task, directory: &PathBuf, filename: &str) -> Result<(), TaskError> {
    std::fs::create_dir_all(directory)?;
    let font = fonts::FontData::new(
        include_bytes!("pdf_generator_assets/DejaVuSans.ttf").to_vec(),
        None,
    )?;
    let font_family = fonts::FontFamily {
        regular: font.clone(),
        bold: font.clone(),
        italic: font.clone(),
        bold_italic: font,
    };
    let mut document = genpdf::Document::new(font_family);
    document.set_title(format!("Task #{}", task.id));
    let mut decorator = genpdf::SimplePageDecorator::new();
    decorator.set_margins(20);
    document.set_page_decorator(decorator);
    document.push(elements::Paragraph::new(&task.title).styled(style::Style::new().with_font_size(16)));
    document.push(elements::Break::new(4));

    push_field(&mut document, "ID", task.id.to_string());
    push_field(&mut document, "User ID", task.user_id.to_string());
    push_field(&mut document, "Title", task.title.clone());
    push_field(&mut document, "Done", task.done.to_string());
    push_field(&mut document, "Created at", task.created_at.to_rfc3339());
    push_field(&mut document, "Description", task.description.clone());
    push_field(
        &mut document,
        "Image URL",
        task.image_url.clone().unwrap_or_else(|| "—".to_owned()),
    );
    push_field(&mut document, "Priority", task.priority.as_str().to_owned());
    push_field(
        &mut document,
        "Assigned agent ID",
        task.assigned_agent_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "—".to_owned()),
    );
    push_field(
        &mut document,
        "Assigned at",
        task.assigned_at
            .map(|date| date.to_rfc3339())
            .unwrap_or_else(|| "—".to_owned()),
    );

    let temporary = tempfile::NamedTempFile::new_in(directory)?;
    let output_path = directory.join(filename);
    document.render(tempfile::NamedTempFile::reopen(&temporary)?)?;
    temporary
        .persist(&output_path)
        .map_err(|error| TaskError::Io(error.error))?;
    Ok(())
}

fn push_field(document: &mut genpdf::Document, label: &str, value: String) {
    document.push(elements::Paragraph::new(label).styled(style::Style::new().with_font_size(10)));
    document.push(
        elements::Paragraph::new(if value.is_empty() { "—".to_owned() } else { value })
            .styled(style::Style::new().with_font_size(11)),
    );
    document.push(elements::Break::new(2));
}
