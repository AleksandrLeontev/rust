mod admin;
mod agents;
mod auth_handlers;
mod pages;
mod task_handlers;

use std::{any::Any, sync::Arc};

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequestParts, Request},
    http::{StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use sqlx::PgPool;
use tera::{Context, Tera};
use tower_cookies::{
    CookieManagerLayer, Cookies,
    cookie::{Cookie, SameSite, time::Duration as CookieDuration},
};
use tower_http::{
    catch_panic::CatchPanicLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    services::ServeDir,
};

use crate::{
    agents as agent_store,
    auth::{AGENT_PRINCIPAL, AuthService, USER_PRINCIPAL},
    configuration::Configuration,
    messaging::TaskPublisher,
    models::Agent,
    queues::QueueService,
    tasks::{MAX_IMAGE_SIZE, TaskService},
};

pub struct AppState {
    pub configuration: Configuration,
    pub pool: PgPool,
    pub tasks: TaskService,
    pub queues: QueueService,
    pub auth: AuthService,
    pub templates: Tera,
    pub session_key: tower_cookies::Key,
}

impl AppState {
    pub fn new(
        configuration: Configuration,
        pool: PgPool,
        publisher: Arc<TaskPublisher>,
    ) -> Result<Arc<Self>> {
        let templates = Tera::new("web/templates/*.html")?;
        let session_key = tower_cookies::Key::from(&Sha512::digest(configuration.session_secret.as_bytes()));
        Ok(Arc::new(Self {
            tasks: TaskService {
                pool: pool.clone(),
                images: crate::tasks::FileImageStore::new(&configuration.upload_directory),
                publisher,
            },
            queues: QueueService { pool: pool.clone() },
            auth: AuthService::new(&configuration.jwt_secret, pool.clone()),
            session_key,
            configuration,
            pool,
            templates,
        }))
    }
}

pub async fn run(configuration: Configuration, pool: PgPool, publisher: Arc<TaskPublisher>) -> Result<()> {
    let address = format!("0.0.0.0:{}", configuration.port);
    let state = AppState::new(configuration, pool, publisher)?;
    let listener = tokio::net::TcpListener::bind(&address).await?;
    tracing::info!(address = %format!("http://localhost:{}", listener.local_addr()?.port()), "listening");
    axum::serve(listener, router(state).into_make_service())
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(pages::home))
        .route(
            "/register",
            get(auth_handlers::register_page).post(auth_handlers::register_submit),
        )
        .route(
            "/login",
            get(auth_handlers::login_page).post(auth_handlers::login_submit),
        )
        .route("/logout", post(auth_handlers::logout_submit))
        .route("/agent/login", get(agents::login_page).post(agents::login_submit))
        .route("/agent/logout", post(agents::logout_submit))
        .route(
            "/tasks",
            get(task_handlers::tasks_page).post(task_handlers::create_form),
        )
        .route("/tasks/{id}/delete", post(task_handlers::delete_form))
        .route("/agent/tasks", get(agents::tasks_page))
        .route("/agent/tasks/get", post(agents::get_task_form))
        .route("/agent/tasks/{id}/complete", post(agents::complete_task_form))
        .route("/agent/admin", get(admin::home))
        .route(
            "/agent/admin/queues",
            get(admin::queues_page).post(admin::queue_create),
        )
        .route("/agent/admin/queues/new", get(admin::queue_new_page))
        .route("/agent/admin/queues/{id}/edit", get(admin::queue_edit_page))
        .route("/agent/admin/queues/{id}", post(admin::queue_update))
        .route("/agent/admin/queues/{id}/delete", post(admin::queue_delete))
        .route("/agent/admin/tags", get(admin::tags_page).post(admin::tag_create))
        .route("/agent/admin/tags/new", get(admin::tag_new_page))
        .route("/agent/admin/tags/{id}/edit", get(admin::tag_edit_page))
        .route("/agent/admin/tags/{id}", post(admin::tag_update))
        .route("/agent/admin/tags/{id}/delete", post(admin::tag_delete))
        .route(
            "/agent/admin/agents",
            get(admin::agents_page).post(admin::agent_create),
        )
        .route("/agent/admin/agents/{id}/role", post(admin::agent_change_role))
        .route("/auth/register", post(auth_handlers::api_register))
        .route("/auth/login", post(auth_handlers::api_login))
        .route("/auth/refresh", post(auth_handlers::api_refresh))
        .route("/auth/logout", post(auth_handlers::api_logout))
        .route("/api/me", get(auth_handlers::api_me))
        .route(
            "/api/tasks",
            get(task_handlers::api_list).post(task_handlers::api_create),
        )
        .route(
            "/api/tasks/{id}",
            get(task_handlers::api_get)
                .put(task_handlers::api_update)
                .delete(task_handlers::api_delete),
        )
        .route("/agent/auth/login", post(agents::api_login))
        .route("/agent/auth/refresh", post(agents::api_refresh))
        .route("/agent/auth/logout", post(agents::api_logout))
        .route("/agent/api/me", get(agents::api_me))
        .route("/agent/api/tasks", get(agents::api_list_tasks))
        .route("/agent/api/tasks/get", post(agents::api_get_task))
        .route("/agent/api/tasks/{id}/complete", post(agents::api_complete_task))
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status": "ok"})) }),
        )
        .nest_service("/static", ServeDir::new("web/static"))
        .nest_service("/uploads", ServeDir::new(&state.configuration.upload_directory))
        .layer(DefaultBodyLimit::max(MAX_IMAGE_SIZE + 1024 * 1024))
        .layer(CookieManagerLayer::new())
        .layer(middleware::from_fn(log_requests))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(CatchPanicLayer::custom(handle_panic))
        .with_state(state)
}

async fn log_requests(request: Request, next: Next) -> Response {
    if request.uri().path() == "/health" {
        return next.run(request).await;
    }
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let started = std::time::Instant::now();
    let response = next.run(request).await;
    tracing::info!(
        request.method = %method,
        request.path = path,
        response.status = response.status().as_u16(),
        duration_ms = started.elapsed().as_secs_f64() * 1000.0,
        "HTTP request"
    );
    response
}

fn handle_panic(error: Box<dyn Any + Send + 'static>) -> Response {
    tracing::error!(?error, "panic recovered");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = terminate.recv() => {},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

pub(crate) fn base_context(title: &str) -> Context {
    let mut context = Context::new();
    context.insert("title", title);
    context.insert("user", &Option::<crate::models::User>::None);
    context.insert("agent", &Option::<Agent>::None);
    context.insert("is_admin", &false);
    context.insert("wide", &false);
    context.insert("active", "");
    context.insert("error", "");
    context.insert("notice", "");
    context
}

pub(crate) fn render(state: &AppState, template: &str, status: StatusCode, context: &Context) -> Response {
    match state.templates.render(template, context) {
        Ok(html) => (status, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response(),
        Err(error) => {
            tracing::error!(%error, template, "render template");
            (StatusCode::INTERNAL_SERVER_ERROR, "Template rendering failed").into_response()
        }
    }
}

pub(crate) fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({"error": message}))).into_response()
}

pub(crate) fn redirect(location: &str) -> Response {
    Redirect::to(location).into_response()
}

pub(crate) fn parse_id(value: &str, api: bool, agent: bool) -> Result<i64, Response> {
    match value.parse::<i64>() {
        Ok(id) if id > 0 => Ok(id),
        _ if api => Err(json_error(StatusCode::BAD_REQUEST, "invalid id")),
        _ if agent => Err(redirect("/agent/tasks")),
        _ => Err(redirect("/tasks")),
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct SessionData {
    pub user_id: Option<i64>,
    pub agent_id: Option<i64>,
}

pub(crate) fn read_session(cookies: &Cookies, state: &AppState) -> SessionData {
    cookies
        .signed(&state.session_key)
        .get("golang")
        .and_then(|cookie| serde_json::from_str(cookie.value()).ok())
        .unwrap_or_default()
}

pub(crate) fn write_session(cookies: &Cookies, state: &AppState, session: SessionData) {
    let value = serde_json::to_string(&session).unwrap_or_else(|_| "{}".to_owned());
    let cookie = Cookie::build(("golang", value))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .max_age(CookieDuration::days(7))
        .build();
    cookies.signed(&state.session_key).add(cookie);
}

pub(crate) struct UserSession(pub i64);
pub(crate) struct AgentSession(pub i64);
pub(crate) struct AdminSession(pub Agent);
pub(crate) struct AuthenticatedUser(pub i64);
pub(crate) struct AuthenticatedAgent(pub i64);

impl FromRequestParts<Arc<AppState>> for UserSession {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let cookies = parts
            .extensions
            .get::<Cookies>()
            .ok_or_else(|| redirect("/login"))?;
        read_session(cookies, state)
            .user_id
            .map(Self)
            .ok_or_else(|| redirect("/login"))
    }
}

impl FromRequestParts<Arc<AppState>> for AgentSession {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let cookies = parts
            .extensions
            .get::<Cookies>()
            .ok_or_else(|| redirect("/agent/login"))?;
        read_session(cookies, state)
            .agent_id
            .map(Self)
            .ok_or_else(|| redirect("/agent/login"))
    }
}

impl FromRequestParts<Arc<AppState>> for AdminSession {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let AgentSession(agent_id) = AgentSession::from_request_parts(parts, state).await?;
        let agent = agent_store::by_id(&state.pool, agent_id)
            .await
            .map_err(|_| redirect("/agent/login"))?;
        if agent.role != crate::models::AgentRole::Admin {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        Ok(Self(agent))
    }
}

impl FromRequestParts<Arc<AppState>> for AuthenticatedUser {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let claims = authenticate_bearer(parts, state)?;
        if claims.principal != USER_PRINCIPAL {
            return Err(json_error(StatusCode::UNAUTHORIZED, "invalid or expired token"));
        }
        claims
            .user_id
            .map(Self)
            .ok_or_else(|| json_error(StatusCode::UNAUTHORIZED, "invalid or expired token"))
    }
}

impl FromRequestParts<Arc<AppState>> for AuthenticatedAgent {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let claims = authenticate_bearer(parts, state)?;
        if claims.principal != AGENT_PRINCIPAL {
            return Err(json_error(StatusCode::UNAUTHORIZED, "invalid or expired token"));
        }
        claims
            .agent_id
            .map(Self)
            .ok_or_else(|| json_error(StatusCode::UNAUTHORIZED, "invalid or expired token"))
    }
}

fn authenticate_bearer(parts: &Parts, state: &AppState) -> Result<crate::auth::Claims, Response> {
    let token = parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| json_error(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    state
        .auth
        .parse_access(token)
        .map_err(|_| json_error(StatusCode::UNAUTHORIZED, "invalid or expired token"))
}
