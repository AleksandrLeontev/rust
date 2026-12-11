use std::sync::Arc;

use axum::{
    Json,
    extract::{FromRequest, Multipart, Path, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    models::{Task, TaskPriority},
    tasks::{MAX_IMAGE_SIZE, TaskError, TaskImage, TaskInput},
    users,
};

use super::{AppState, AuthenticatedUser, UserSession, base_context, json_error, parse_id, redirect, render};

#[derive(Debug, Deserialize)]
struct TaskPayload {
    title: Option<String>,
    description: Option<String>,
    priority: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_field")]
    image_url: Option<Option<String>>,
}

#[derive(Debug, Serialize)]
struct TaskPageItem {
    #[serde(flatten)]
    task: Task,
    pdf_url: Option<String>,
}

pub async fn api_list(
    State(state): State<Arc<AppState>>,
    AuthenticatedUser(user_id): AuthenticatedUser,
) -> Response {
    match state.tasks.list(user_id).await {
        Ok(tasks) => Json(tasks).into_response(),
        Err(error) => {
            tracing::error!(%error, "list tasks");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to list tasks")
        }
    }
}

pub async fn api_get(
    State(state): State<Arc<AppState>>,
    AuthenticatedUser(user_id): AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, true, false) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.tasks.get(user_id, id).await {
        Ok(task) => Json(task).into_response(),
        Err(_) => json_error(StatusCode::NOT_FOUND, "task not found"),
    }
}

pub async fn api_create(
    State(state): State<Arc<AppState>>,
    AuthenticatedUser(user_id): AuthenticatedUser,
    request: Request,
) -> Response {
    let input = match parse_api_input(request, None).await {
        Ok(input) => input,
        Err(response) => return response,
    };
    if input.title.len() < 3 {
        return json_error(
            StatusCode::BAD_REQUEST,
            "title is required and must contain at least 3 characters",
        );
    }
    match state.tasks.create(user_id, input).await {
        Ok(task) => (StatusCode::CREATED, Json(task)).into_response(),
        Err(error) => task_error(error, "failed to create task"),
    }
}

pub async fn api_update(
    State(state): State<Arc<AppState>>,
    AuthenticatedUser(user_id): AuthenticatedUser,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let id = match parse_id(&id, true, false) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let existing = match state.tasks.get(user_id, id).await {
        Ok(task) => task,
        Err(TaskError::NotFound) => return json_error(StatusCode::NOT_FOUND, "task not found"),
        Err(error) => {
            tracing::error!(%error, "get task for update");
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to get task");
        }
    };
    let input = match parse_api_input(request, Some(&existing)).await {
        Ok(input) => input,
        Err(response) => return response,
    };
    match state.tasks.update(&existing, input).await {
        Ok(task) => Json(task).into_response(),
        Err(error) => task_error(error, "failed to update task"),
    }
}

pub async fn api_delete(
    State(state): State<Arc<AppState>>,
    AuthenticatedUser(user_id): AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, true, false) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.tasks.delete(user_id, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(TaskError::NotFound) => json_error(StatusCode::NOT_FOUND, "task not found"),
        Err(error) => {
            tracing::error!(%error, "delete task");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to delete task")
        }
    }
}

pub async fn tasks_page(State(state): State<Arc<AppState>>, UserSession(user_id): UserSession) -> Response {
    render_tasks(&state, user_id, StatusCode::OK, "").await
}

pub async fn create_form(
    State(state): State<Arc<AppState>>,
    UserSession(user_id): UserSession,
    multipart: Multipart,
) -> Response {
    let input = match read_multipart(multipart, None, true).await {
        Ok(input) => input,
        Err(response) => {
            let message = match response.status() {
                StatusCode::PAYLOAD_TOO_LARGE => "Изображение должно быть не больше 5 МБ",
                StatusCode::BAD_REQUEST => "Введите название от 3 символов и корректный приоритет",
                _ => "Допускаются только корректные JPEG, PNG и GIF",
            };
            return render_tasks(&state, user_id, response.status(), message).await;
        }
    };
    if input.title.trim().len() < 3 {
        return render_tasks(
            &state,
            user_id,
            StatusCode::UNPROCESSABLE_ENTITY,
            "Введите название от 3 символов и корректный приоритет",
        )
        .await;
    }
    match state.tasks.create(user_id, input).await {
        Ok(_) => redirect("/tasks"),
        Err(TaskError::ImageTooLarge) => {
            render_tasks(
                &state,
                user_id,
                StatusCode::PAYLOAD_TOO_LARGE,
                "Изображение должно быть не больше 5 МБ",
            )
            .await
        }
        Err(TaskError::InvalidImage) => {
            render_tasks(
                &state,
                user_id,
                StatusCode::UNPROCESSABLE_ENTITY,
                "Допускаются только корректные JPEG, PNG и GIF",
            )
            .await
        }
        Err(error) => {
            tracing::error!(%error, "create task from HTML form");
            render_tasks(
                &state,
                user_id,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Не удалось создать задачу",
            )
            .await
        }
    }
}

pub async fn delete_form(
    State(state): State<Arc<AppState>>,
    UserSession(user_id): UserSession,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, false, false) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let _ = state.tasks.delete(user_id, id).await;
    redirect("/tasks")
}

async fn render_tasks(state: &AppState, user_id: i64, status: StatusCode, error_message: &str) -> Response {
    let tasks = match state.tasks.list(user_id).await {
        Ok(tasks) => tasks,
        Err(error) => {
            tracing::error!(%error, "load tasks page");
            let mut context = base_context("Задачи");
            context.insert("error", "Не удалось загрузить задачи");
            return render(state, "tasks.html", StatusCode::INTERNAL_SERVER_ERROR, &context);
        }
    };
    let mut pdf_urls = match state.tasks.pdf_urls(user_id).await {
        Ok(urls) => urls,
        Err(error) => {
            tracing::error!(%error, "load task PDF URLs");
            let mut context = base_context("Задачи");
            context.insert("error", "Не удалось загрузить PDF задач");
            return render(state, "tasks.html", StatusCode::INTERNAL_SERVER_ERROR, &context);
        }
    };
    let items = tasks
        .into_iter()
        .map(|task| TaskPageItem {
            pdf_url: pdf_urls.remove(&task.id),
            task,
        })
        .collect::<Vec<_>>();
    let mut context = base_context("Задачи");
    context.insert("tasks", &items);
    context.insert("error", error_message);
    context.insert("wide", &true);
    if let Ok(user) = users::by_id(&state.pool, user_id).await {
        context.insert("user", &Some(user));
    }
    render(state, "tasks.html", status, &context)
}

async fn parse_api_input(request: Request, existing: Option<&Task>) -> Result<TaskInput, Response> {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    if content_type.starts_with("application/json") {
        let body = axum::body::to_bytes(request.into_body(), MAX_IMAGE_SIZE + 1024 * 1024)
            .await
            .map_err(|error| json_error(StatusCode::BAD_REQUEST, &error.to_string()))?;
        let payload: TaskPayload = serde_json::from_slice(&body)
            .map_err(|error| json_error(StatusCode::BAD_REQUEST, &error.to_string()))?;
        return input_from_payload(payload, existing);
    }
    if content_type.starts_with("application/x-www-form-urlencoded") {
        let body = axum::body::to_bytes(request.into_body(), MAX_IMAGE_SIZE + 1024 * 1024)
            .await
            .map_err(|error| json_error(StatusCode::BAD_REQUEST, &error.to_string()))?;
        let payload: TaskPayload = serde_html_form::from_bytes(&body)
            .map_err(|error| json_error(StatusCode::BAD_REQUEST, &error.to_string()))?;
        return input_from_payload(payload, existing);
    }
    let multipart = Multipart::from_request(request, &())
        .await
        .map_err(|error| json_error(StatusCode::BAD_REQUEST, &error.to_string()))?;
    read_multipart(multipart, existing, false).await
}

fn input_from_payload(payload: TaskPayload, existing: Option<&Task>) -> Result<TaskInput, Response> {
    let title = payload
        .title
        .or_else(|| existing.map(|task| task.title.clone()))
        .unwrap_or_default()
        .trim()
        .to_owned();
    if title.len() < 3 {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "title is required and must contain at least 3 characters",
        ));
    }
    let priority = payload
        .priority
        .or_else(|| existing.map(|task| task.priority.as_str().to_owned()))
        .unwrap_or_else(|| "medium".to_owned())
        .parse::<TaskPriority>()
        .map_err(|message| json_error(StatusCode::UNPROCESSABLE_ENTITY, &message))?;
    let image_url = match payload.image_url {
        Some(value) => value,
        None => existing.and_then(|task| task.image_url.clone()),
    };
    Ok(TaskInput {
        title,
        description: payload
            .description
            .or_else(|| existing.map(|task| task.description.clone()))
            .unwrap_or_default()
            .trim()
            .to_owned(),
        priority,
        image_url,
        image: None,
    })
}

async fn read_multipart(
    mut multipart: Multipart,
    existing: Option<&Task>,
    html: bool,
) -> Result<TaskInput, Response> {
    let mut title = existing.map(|task| task.title.clone());
    let mut description = existing.map(|task| task.description.clone());
    let mut priority = existing.map(|task| task.priority.as_str().to_owned());
    let mut image_url = existing.and_then(|task| task.image_url.clone());
    let mut image = None;
    loop {
        let field = multipart.next_field().await.map_err(|error| {
            let status = if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            (status, Json(json!({"error": error.to_string()}))).into_response()
        })?;
        let Some(field) = field else { break };
        let name = field.name().unwrap_or_default().to_owned();
        if name == "image" {
            let filename = field.file_name().unwrap_or_default().to_owned();
            let content = field.bytes().await.map_err(|_| {
                json_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Допускаются только корректные JPEG, PNG и GIF",
                )
            })?;
            if !filename.is_empty() && !content.is_empty() {
                if content.len() > MAX_IMAGE_SIZE {
                    return Err(json_error(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "Изображение должно быть не больше 5 МБ",
                    ));
                }
                image = Some(TaskImage {
                    filename,
                    content: content.to_vec(),
                });
            }
            continue;
        }
        let value = field
            .text()
            .await
            .map_err(|error| json_error(StatusCode::BAD_REQUEST, &error.to_string()))?;
        match name.as_str() {
            "title" => title = Some(value),
            "description" => description = Some(value),
            "priority" => priority = Some(value),
            "image_url" => image_url = if value.is_empty() { None } else { Some(value) },
            _ => {}
        }
    }
    let title = title.unwrap_or_default().trim().to_owned();
    if title.len() < 3 && !html {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "title is required and must contain at least 3 characters",
        ));
    }
    let priority = priority
        .unwrap_or_else(|| "medium".to_owned())
        .parse::<TaskPriority>()
        .map_err(|message| {
            if html {
                (StatusCode::BAD_REQUEST, Json(json!({"error": message}))).into_response()
            } else {
                json_error(StatusCode::UNPROCESSABLE_ENTITY, &message)
            }
        })?;
    Ok(TaskInput {
        title,
        description: description.unwrap_or_default().trim().to_owned(),
        priority,
        image_url,
        image,
    })
}

fn task_error(error: TaskError, fallback: &str) -> Response {
    match error {
        TaskError::ImageTooLarge => json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Изображение должно быть не больше 5 МБ",
        ),
        TaskError::InvalidImage => json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Допускаются только корректные JPEG, PNG и GIF",
        ),
        TaskError::NotFound => json_error(StatusCode::NOT_FOUND, "task not found"),
        error => {
            tracing::error!(%error, "task operation");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, fallback)
        }
    }
}

fn deserialize_optional_field<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}
