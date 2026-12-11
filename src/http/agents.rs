use std::{collections::HashMap, sync::Arc};

use axum::{
    Form, Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower_cookies::Cookies;
use validator::Validate;

use crate::{
    agents,
    auth::ACCESS_LIFETIME_SECONDS,
    models::{AgentRole, AgentTaskView},
    tasks::TaskError,
};

use super::auth_handlers::Credentials;
use super::{
    AgentSession, AppState, AuthenticatedAgent, base_context, json_error, parse_id, read_session, redirect,
    render, write_session,
};

#[derive(Debug, Deserialize)]
pub(crate) struct RefreshInput {
    refresh_token: String,
}

#[derive(Debug, Serialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    token_type: &'static str,
}

pub async fn api_login(
    State(state): State<Arc<AppState>>,
    input: Result<Json<Credentials>, JsonRejection>,
) -> Response {
    let Json(input) = match input {
        Ok(input) => input,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    if let Err(error) = input.validate() {
        return json_error(StatusCode::BAD_REQUEST, &error.to_string());
    }
    match agents::authenticate(&state.pool, &input.email, &input.password).await {
        Ok(agent) => respond_with_tokens(&state, agent.id).await,
        Err(_) => json_error(StatusCode::UNAUTHORIZED, "invalid email or password"),
    }
}

pub async fn api_refresh(
    State(state): State<Arc<AppState>>,
    input: Result<Json<RefreshInput>, JsonRejection>,
) -> Response {
    let Json(input) = match input {
        Ok(input) if !input.refresh_token.is_empty() => input,
        Ok(_) => return json_error(StatusCode::BAD_REQUEST, "refresh_token is required"),
        Err(error) => return json_error(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    match state.auth.rotate_agent_refresh(&input.refresh_token).await {
        Ok((agent_id, refresh_token)) => match state.auth.issue_agent_access(agent_id) {
            Ok(access_token) => Json(TokenResponse {
                access_token,
                refresh_token,
                expires_in: ACCESS_LIFETIME_SECONDS,
                token_type: "Bearer",
            })
            .into_response(),
            Err(_) => json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to issue token"),
        },
        Err(_) => json_error(StatusCode::UNAUTHORIZED, "invalid refresh token"),
    }
}

pub async fn api_logout(
    State(state): State<Arc<AppState>>,
    input: Result<Json<RefreshInput>, JsonRejection>,
) -> Response {
    let Json(input) = match input {
        Ok(input) if !input.refresh_token.is_empty() => input,
        Ok(_) => return json_error(StatusCode::BAD_REQUEST, "refresh_token is required"),
        Err(error) => return json_error(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    let _ = state.auth.revoke_agent_refresh(&input.refresh_token).await;
    StatusCode::NO_CONTENT.into_response()
}

pub async fn api_me(
    State(state): State<Arc<AppState>>,
    AuthenticatedAgent(agent_id): AuthenticatedAgent,
) -> Response {
    match agents::by_id(&state.pool, agent_id).await {
        Ok(agent) => Json(agent).into_response(),
        Err(_) => json_error(StatusCode::NOT_FOUND, "agent not found"),
    }
}

pub async fn api_list_tasks(
    State(state): State<Arc<AppState>>,
    AuthenticatedAgent(_): AuthenticatedAgent,
) -> Response {
    match state.tasks.list_all().await {
        Ok(tasks) => Json(tasks).into_response(),
        Err(error) => {
            tracing::error!(%error, "agent list tasks");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to list tasks")
        }
    }
}

pub async fn api_get_task(
    State(state): State<Arc<AppState>>,
    AuthenticatedAgent(agent_id): AuthenticatedAgent,
) -> Response {
    match state.tasks.claim_next(agent_id).await {
        Ok(task) => Json(task).into_response(),
        Err(TaskError::NoTasks) => json_error(StatusCode::NOT_FOUND, "no tasks available in your queues"),
        Err(error) => {
            tracing::error!(%error, "agent claim task");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to get task")
        }
    }
}

pub async fn api_complete_task(
    State(state): State<Arc<AppState>>,
    AuthenticatedAgent(agent_id): AuthenticatedAgent,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, true, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.tasks.complete(agent_id, id).await {
        Ok(task) => Json(task).into_response(),
        Err(TaskError::NotFound) => json_error(StatusCode::NOT_FOUND, "task is not assigned to you"),
        Err(error) => {
            tracing::error!(%error, "agent complete task");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to complete task")
        }
    }
}

pub async fn login_page(State(state): State<Arc<AppState>>) -> Response {
    render(
        &state,
        "agent_login.html",
        StatusCode::OK,
        &base_context("Вход для агентов"),
    )
}

pub async fn login_submit(
    State(state): State<Arc<AppState>>,
    cookies: Cookies,
    Form(input): Form<super::auth_handlers::CredentialsForm>,
) -> Response {
    let email = input.email.trim().to_owned();
    match agents::authenticate(&state.pool, &email, &input.password).await {
        Ok(agent) => {
            let mut session = read_session(&cookies, &state);
            session.agent_id = Some(agent.id);
            write_session(&cookies, &state, session);
            redirect("/agent/tasks")
        }
        Err(_) => {
            let mut context = base_context("Вход для агентов");
            context.insert("email", &email);
            context.insert("error", "Неверный email или пароль");
            render(&state, "agent_login.html", StatusCode::UNAUTHORIZED, &context)
        }
    }
}

pub async fn logout_submit(State(state): State<Arc<AppState>>, cookies: Cookies) -> Response {
    let mut session = read_session(&cookies, &state);
    session.agent_id = None;
    write_session(&cookies, &state, session);
    redirect("/agent/login")
}

pub async fn tasks_page(
    State(state): State<Arc<AppState>>,
    AgentSession(agent_id): AgentSession,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let current_agent = match agents::by_id(&state.pool, agent_id).await {
        Ok(agent) => agent,
        Err(_) => return redirect("/agent/login"),
    };
    let mut context = base_context("Задачи агента");
    context.insert("is_admin", &(current_agent.role == AgentRole::Admin));
    context.insert("wide", &true);
    context.insert("agent", &Some(current_agent));
    let tasks = match state.tasks.list_all().await {
        Ok(tasks) => tasks,
        Err(error) => {
            tracing::error!(%error, "load agent tasks page");
            context.insert("error", "Не удалось загрузить задачи");
            return render(
                &state,
                "agent_tasks.html",
                StatusCode::INTERNAL_SERVER_ERROR,
                &context,
            );
        }
    };
    let views = tasks
        .into_iter()
        .map(|task| {
            let mut status = "Ожидает агента";
            let mut can_complete = false;
            if task.done {
                status = "Выполнена";
            } else if let Some(assigned_agent_id) = task.assigned_agent_id {
                status = "В работе";
                if assigned_agent_id == agent_id {
                    status = "В работе у вас";
                    can_complete = true;
                }
            }
            AgentTaskView {
                task,
                status: status.to_owned(),
                can_complete,
            }
        })
        .collect::<Vec<_>>();
    context.insert("tasks", &views);
    let notice = match query.get("status").map(String::as_str) {
        Some("claimed") => "Задача назначена вам",
        Some("empty") => "В ваших очередях сейчас нет доступных задач",
        Some("completed") => "Задача отмечена выполненной",
        Some("unavailable") => "Эта задача не назначена вам или уже выполнена",
        _ => "",
    };
    context.insert("notice", notice);
    render(&state, "agent_tasks.html", StatusCode::OK, &context)
}

pub async fn get_task_form(
    State(state): State<Arc<AppState>>,
    AgentSession(agent_id): AgentSession,
) -> Response {
    match state.tasks.claim_next(agent_id).await {
        Ok(_) => redirect("/agent/tasks?status=claimed"),
        Err(_) => redirect("/agent/tasks?status=empty"),
    }
}

pub async fn complete_task_form(
    State(state): State<Arc<AppState>>,
    AgentSession(agent_id): AgentSession,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, false, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.tasks.complete(agent_id, id).await {
        Ok(_) => redirect("/agent/tasks?status=completed"),
        Err(_) => redirect("/agent/tasks?status=unavailable"),
    }
}

async fn respond_with_tokens(state: &AppState, agent_id: i64) -> Response {
    let access_token = match state.auth.issue_agent_access(agent_id) {
        Ok(token) => token,
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to issue token"),
    };
    let refresh_token = match state.auth.issue_agent_refresh(agent_id).await {
        Ok(token) => token,
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to issue token"),
    };
    Json(json!({
        "access_token": access_token,
        "refresh_token": refresh_token,
        "expires_in": ACCESS_LIFETIME_SECONDS,
        "token_type": "Bearer",
    }))
    .into_response()
}
