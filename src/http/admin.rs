use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Path, Query, RawForm, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use validator::Validate;

use crate::{
    agents::{self, AgentError},
    models::{Agent, AgentRole, TagAttribute, TagAttributeCode},
    queues::{AttributeInput, QueueError},
};

use super::{AdminSession, AppState, base_context, parse_id, redirect, render};

#[derive(Debug, Deserialize)]
struct QueueForm {
    name: String,
    #[serde(default)]
    tag_ids: Vec<i64>,
    #[serde(default)]
    agent_ids: Vec<i64>,
}

#[derive(Debug, Deserialize)]
struct TagForm {
    name: String,
    include_title: Option<String>,
    title_value: Option<String>,
    include_description: Option<String>,
    description_value: Option<String>,
    include_priority: Option<String>,
    priority_value: Option<String>,
}

#[derive(Debug, Deserialize, Validate)]
pub(crate) struct AgentForm {
    #[validate(email)]
    email: String,
    password: String,
    role: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RoleForm {
    role: String,
}

pub async fn home(AdminSession(_): AdminSession) -> Response {
    redirect("/agent/admin/queues")
}

pub async fn queues_page(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    match state.queues.list_queues().await {
        Ok(queues) => {
            let mut context = admin_context(&current_agent, "Очереди", "queues");
            context.insert("queues", &queues);
            context.insert("notice", admin_notice(&query));
            render(&state, "admin_queues.html", StatusCode::OK, &context)
        }
        Err(error) => {
            tracing::error!(%error, "list queues");
            render_admin_error(
                &state,
                &current_agent,
                "Очереди",
                "queues",
                "Не удалось загрузить очереди",
            )
        }
    }
}

pub async fn queue_new_page(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
) -> Response {
    render_queue_form(&state, &current_agent, StatusCode::OK, 0, "", &[], &[], "").await
}

pub async fn queue_edit_page(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, false, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.queues.get_queue(id).await {
        Ok(details) => {
            let tag_ids = details.tags.iter().map(|tag| tag.id).collect::<Vec<_>>();
            let agent_ids = details.agents.iter().map(|agent| agent.id).collect::<Vec<_>>();
            render_queue_form(
                &state,
                &current_agent,
                StatusCode::OK,
                id,
                &details.queue.name,
                &tag_ids,
                &agent_ids,
                "",
            )
            .await
        }
        Err(QueueError::NotFound) => redirect("/agent/admin/queues?notice=missing"),
        Err(error) => {
            tracing::error!(%error, "load queue");
            render_admin_error(
                &state,
                &current_agent,
                "Редактирование очереди",
                "queues",
                "Не удалось загрузить очередь",
            )
        }
    }
}

pub async fn queue_create(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    form: RawForm,
) -> Response {
    save_queue(state, current_agent, 0, form).await
}

pub async fn queue_update(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Path(id): Path<String>,
    form: RawForm,
) -> Response {
    let id = match parse_id(&id, false, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    save_queue(state, current_agent, id, form).await
}

async fn save_queue(state: Arc<AppState>, current_agent: Agent, id: i64, RawForm(body): RawForm) -> Response {
    let input: QueueForm = match serde_html_form::from_bytes(&body) {
        Ok(input) => input,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return render_queue_form(
            &state,
            &current_agent,
            StatusCode::UNPROCESSABLE_ENTITY,
            id,
            &name,
            &input.tag_ids,
            &input.agent_ids,
            "Введите название очереди",
        )
        .await;
    }
    match state
        .queues
        .save_queue(id, &name, &input.tag_ids, &input.agent_ids)
        .await
    {
        Ok(_) => {
            let notice = if id == 0 { "created" } else { "updated" };
            redirect(&format!("/agent/admin/queues?notice={notice}"))
        }
        Err(QueueError::NameTaken) => {
            render_queue_form(
                &state,
                &current_agent,
                StatusCode::CONFLICT,
                id,
                &name,
                &input.tag_ids,
                &input.agent_ids,
                "Очередь с таким названием уже существует",
            )
            .await
        }
        Err(error) => {
            tracing::error!(%error, "save queue");
            render_queue_form(
                &state,
                &current_agent,
                StatusCode::INTERNAL_SERVER_ERROR,
                id,
                &name,
                &input.tag_ids,
                &input.agent_ids,
                "Не удалось сохранить очередь",
            )
            .await
        }
    }
}

pub async fn queue_delete(
    State(state): State<Arc<AppState>>,
    AdminSession(_): AdminSession,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, false, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.queues.delete_queue(id).await {
        Ok(()) => redirect("/agent/admin/queues?notice=deleted"),
        Err(_) => redirect("/agent/admin/queues?notice=missing"),
    }
}

#[allow(clippy::too_many_arguments)]
async fn render_queue_form(
    state: &AppState,
    current_agent: &Agent,
    status: StatusCode,
    id: i64,
    name: &str,
    selected_tag_ids: &[i64],
    selected_agent_ids: &[i64],
    error_message: &str,
) -> Response {
    let tags = match state.queues.list_tags().await {
        Ok(tags) => tags,
        Err(error) => {
            tracing::error!(%error, "load tags for queue form");
            return render_admin_error(
                state,
                current_agent,
                "Очередь",
                "queues",
                "Не удалось загрузить теги",
            );
        }
    };
    let agents = match agents::list(&state.pool).await {
        Ok(agents) => agents,
        Err(error) => {
            tracing::error!(%error, "load agents for queue form");
            return render_admin_error(
                state,
                current_agent,
                "Очередь",
                "queues",
                "Не удалось загрузить агентов",
            );
        }
    };
    let mut context = admin_context(current_agent, "Очередь", "queues");
    context.insert("queue_id", &id);
    context.insert("name", name);
    context.insert("tags", &tags);
    context.insert("agents", &agents);
    context.insert("selected_tags", selected_tag_ids);
    context.insert("selected_agents", selected_agent_ids);
    context.insert("error", error_message);
    context.insert("is_edit", &(id != 0));
    render(state, "admin_queue_form.html", status, &context)
}

pub async fn tags_page(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    match state.queues.list_tags().await {
        Ok(tags) => {
            let mut context = admin_context(&current_agent, "Теги", "tags");
            context.insert("tags", &tags);
            context.insert("notice", admin_notice(&query));
            render(&state, "admin_tags.html", StatusCode::OK, &context)
        }
        Err(error) => {
            tracing::error!(%error, "list tags");
            render_admin_error(
                &state,
                &current_agent,
                "Теги",
                "tags",
                "Не удалось загрузить теги",
            )
        }
    }
}

pub async fn tag_new_page(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
) -> Response {
    render_tag_form(&state, &current_agent, StatusCode::OK, 0, "", &HashMap::new(), "")
}

pub async fn tag_edit_page(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, false, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.queues.get_tag(id).await {
        Ok(details) => {
            let attributes = attribute_map(&details.attributes);
            render_tag_form(
                &state,
                &current_agent,
                StatusCode::OK,
                id,
                &details.tag.name,
                &attributes,
                "",
            )
        }
        Err(QueueError::NotFound) => redirect("/agent/admin/tags?notice=missing"),
        Err(error) => {
            tracing::error!(%error, "load tag");
            render_admin_error(
                &state,
                &current_agent,
                "Редактирование тега",
                "tags",
                "Не удалось загрузить тег",
            )
        }
    }
}

pub async fn tag_create(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    form: RawForm,
) -> Response {
    save_tag(state, current_agent, 0, form).await
}

pub async fn tag_update(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Path(id): Path<String>,
    form: RawForm,
) -> Response {
    let id = match parse_id(&id, false, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    save_tag(state, current_agent, id, form).await
}

async fn save_tag(state: Arc<AppState>, current_agent: Agent, id: i64, RawForm(body): RawForm) -> Response {
    let input: TagForm = match serde_html_form::from_bytes(&body) {
        Ok(input) => input,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let name = input.name.trim().to_owned();
    let attributes = attributes_from_form(&input);
    let attribute_values = attributes
        .iter()
        .map(|attribute| (attribute.code.as_str().to_owned(), attribute.value.clone()))
        .collect::<HashMap<_, _>>();
    if name.is_empty() {
        return render_tag_form(
            &state,
            &current_agent,
            StatusCode::UNPROCESSABLE_ENTITY,
            id,
            &name,
            &attribute_values,
            "Введите название тега",
        );
    }
    let result = state.queues.save_tag(id, &name, &attributes).await;
    let error_message = match result {
        Ok(_) => {
            let notice = if id == 0 { "created" } else { "updated" };
            return redirect(&format!("/agent/admin/tags?notice={notice}"));
        }
        Err(QueueError::AttributesRequired) => "Выберите хотя бы один атрибут",
        Err(QueueError::InvalidAttribute) => "Заполните значения всех выбранных атрибутов",
        Err(QueueError::NameTaken) => "Тег с таким названием уже существует",
        Err(error) => {
            tracing::error!(%error, "save tag");
            "Не удалось сохранить тег"
        }
    };
    let status = match error_message {
        "Тег с таким названием уже существует" => StatusCode::CONFLICT,
        "Не удалось сохранить тег" => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    render_tag_form(
        &state,
        &current_agent,
        status,
        id,
        &name,
        &attribute_values,
        error_message,
    )
}

pub async fn tag_delete(
    State(state): State<Arc<AppState>>,
    AdminSession(_): AdminSession,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_id(&id, false, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.queues.delete_tag(id).await {
        Ok(()) => redirect("/agent/admin/tags?notice=deleted"),
        Err(_) => redirect("/agent/admin/tags?notice=missing"),
    }
}

fn render_tag_form(
    state: &AppState,
    current_agent: &Agent,
    status: StatusCode,
    id: i64,
    name: &str,
    attributes: &HashMap<String, String>,
    error_message: &str,
) -> Response {
    let mut context = admin_context(current_agent, "Тег", "tags");
    context.insert("tag_id", &id);
    context.insert("name", name);
    context.insert("attributes", attributes);
    context.insert("error", error_message);
    context.insert("is_edit", &(id != 0));
    render(state, "admin_tag_form.html", status, &context)
}

pub async fn agents_page(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    render_agents(
        &state,
        &current_agent,
        StatusCode::OK,
        "",
        "",
        admin_notice(&query),
    )
    .await
}

pub async fn agent_create(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Form(input): Form<AgentForm>,
) -> Response {
    let email = input.email.trim().to_owned();
    if input.validate().is_err() {
        return render_agents(
            &state,
            &current_agent,
            StatusCode::UNPROCESSABLE_ENTITY,
            &email,
            "Введите корректный email",
            "",
        )
        .await;
    }
    let role = input.role.parse::<AgentRole>();
    if input.password.len() < 8 || role.is_err() {
        return render_agents(
            &state,
            &current_agent,
            StatusCode::UNPROCESSABLE_ENTITY,
            &email,
            "Пароль должен быть не короче 8 символов, а роль — agent или admin",
            "",
        )
        .await;
    }
    match agents::register(
        &state.pool,
        &email,
        &input.password,
        role.expect("validated role"),
    )
    .await
    {
        Ok(_) => redirect("/agent/admin/agents?notice=created"),
        Err(AgentError::EmailTaken) => {
            render_agents(
                &state,
                &current_agent,
                StatusCode::CONFLICT,
                &email,
                "Агент с таким email уже существует",
                "",
            )
            .await
        }
        Err(error) => {
            tracing::error!(%error, "create agent");
            render_agents(
                &state,
                &current_agent,
                StatusCode::INTERNAL_SERVER_ERROR,
                &email,
                "Не удалось создать агента",
                "",
            )
            .await
        }
    }
}

pub async fn agent_change_role(
    State(state): State<Arc<AppState>>,
    AdminSession(current_agent): AdminSession,
    Path(id): Path<String>,
    Form(input): Form<RoleForm>,
) -> Response {
    let id = match parse_id(&id, false, true) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let Ok(role) = input.role.parse::<AgentRole>() else {
        return redirect("/agent/admin/agents?notice=error");
    };
    match agents::change_role(&state.pool, current_agent.id, id, role).await {
        Ok(_) => redirect("/agent/admin/agents?notice=role-updated"),
        Err(AgentError::CannotChangeOwnRole) => redirect("/agent/admin/agents?notice=own-role"),
        Err(_) => redirect("/agent/admin/agents?notice=error"),
    }
}

async fn render_agents(
    state: &AppState,
    current_agent: &Agent,
    status: StatusCode,
    email: &str,
    error_message: &str,
    notice: &str,
) -> Response {
    let agents = match agents::list(&state.pool).await {
        Ok(agents) => agents,
        Err(error) => {
            tracing::error!(%error, "list agents");
            return render_admin_error(
                state,
                current_agent,
                "Агенты",
                "agents",
                "Не удалось загрузить агентов",
            );
        }
    };
    let mut context = admin_context(current_agent, "Агенты", "agents");
    context.insert("agents", &agents);
    context.insert("email", email);
    context.insert("error", error_message);
    context.insert("notice", notice);
    context.insert("current_agent_id", &current_agent.id);
    render(state, "admin_agents.html", status, &context)
}

fn admin_context(agent: &Agent, title: &str, active: &str) -> tera::Context {
    let mut context = base_context(title);
    context.insert("agent", &Some(agent.clone()));
    context.insert("active", active);
    context.insert("is_admin", &true);
    context.insert("wide", &true);
    context
}

fn render_admin_error(
    state: &AppState,
    current_agent: &Agent,
    title: &str,
    active: &str,
    message: &str,
) -> Response {
    let mut context = admin_context(current_agent, title, active);
    context.insert("error", message);
    render(
        state,
        "admin_error.html",
        StatusCode::INTERNAL_SERVER_ERROR,
        &context,
    )
}

fn admin_notice(query: &HashMap<String, String>) -> &str {
    match query.get("notice").map(String::as_str) {
        Some("created") => "Создано",
        Some("updated") => "Изменения сохранены",
        Some("deleted") => "Удалено",
        Some("role-updated") => "Роль агента изменена",
        Some("own-role") => "Нельзя изменить собственную роль",
        Some("missing") => "Запись не найдена",
        Some("error") => "Не удалось выполнить операцию",
        _ => "",
    }
}

fn attributes_from_form(input: &TagForm) -> Vec<AttributeInput> {
    let mut attributes = Vec::new();
    if input.include_title.is_some() {
        attributes.push(AttributeInput {
            code: TagAttributeCode::Title,
            value: input.title_value.clone().unwrap_or_default(),
        });
    }
    if input.include_description.is_some() {
        attributes.push(AttributeInput {
            code: TagAttributeCode::Description,
            value: input.description_value.clone().unwrap_or_default(),
        });
    }
    if input.include_priority.is_some() {
        attributes.push(AttributeInput {
            code: TagAttributeCode::Priority,
            value: input.priority_value.clone().unwrap_or_default(),
        });
    }
    attributes
}

fn attribute_map(attributes: &[TagAttribute]) -> HashMap<String, String> {
    attributes
        .iter()
        .map(|attribute| (attribute.attribute.as_str().to_owned(), attribute.value.clone()))
        .collect()
}
