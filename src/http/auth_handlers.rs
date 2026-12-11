use std::sync::Arc;

use axum::{
    Form, Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use tower_cookies::Cookies;
use validator::Validate;

use crate::{
    auth::ACCESS_LIFETIME_SECONDS,
    users::{self, UserError},
};

use super::{
    AppState, AuthenticatedUser, base_context, json_error, read_session, redirect, render, write_session,
};

#[derive(Debug, Deserialize, Validate)]
pub(crate) struct Credentials {
    #[validate(email)]
    pub email: String,
    #[validate(length(min = 8))]
    pub password: String,
}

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

#[derive(Debug, Deserialize)]
pub(crate) struct CredentialsForm {
    pub email: String,
    pub password: String,
}

pub async fn api_register(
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
    match users::register(&state.pool, &input.email, &input.password).await {
        Ok(user) => (StatusCode::CREATED, Json(user)).into_response(),
        Err(UserError::EmailTaken) => json_error(StatusCode::CONFLICT, "email already registered"),
        Err(error) => {
            tracing::error!(%error, "create user");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to create user")
        }
    }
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
    match users::authenticate(&state.pool, &input.email, &input.password).await {
        Ok(user) => respond_with_tokens(&state, user.id).await,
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
    match state.auth.rotate_user_refresh(&input.refresh_token).await {
        Ok((user_id, refresh_token)) => match state.auth.issue_user_access(user_id) {
            Ok(access_token) => (
                StatusCode::OK,
                Json(TokenResponse::new(access_token, refresh_token)),
            )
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
    let _ = state.auth.revoke_user_refresh(&input.refresh_token).await;
    StatusCode::NO_CONTENT.into_response()
}

pub async fn api_me(
    State(state): State<Arc<AppState>>,
    AuthenticatedUser(user_id): AuthenticatedUser,
) -> Response {
    match users::by_id(&state.pool, user_id).await {
        Ok(user) => Json(user).into_response(),
        Err(_) => json_error(StatusCode::NOT_FOUND, "user not found"),
    }
}

pub async fn register_page(State(state): State<Arc<AppState>>) -> Response {
    render(
        &state,
        "register.html",
        StatusCode::OK,
        &base_context("Регистрация"),
    )
}

pub async fn register_submit(
    State(state): State<Arc<AppState>>,
    cookies: Cookies,
    Form(input): Form<CredentialsForm>,
) -> Response {
    let email = input.email.trim().to_owned();
    if input.password.len() < 8 {
        return render_register(
            &state,
            StatusCode::UNPROCESSABLE_ENTITY,
            &email,
            "Пароль должен быть не короче 8 символов",
        );
    }
    match users::register(&state.pool, &email, &input.password).await {
        Ok(user) => {
            let mut session = read_session(&cookies, &state);
            session.user_id = Some(user.id);
            write_session(&cookies, &state, session);
            redirect("/tasks")
        }
        Err(UserError::EmailTaken) => render_register(
            &state,
            StatusCode::CONFLICT,
            &email,
            "Этот email уже зарегистрирован",
        ),
        Err(error) => {
            tracing::error!(%error, "register user from HTML form");
            render_register(
                &state,
                StatusCode::INTERNAL_SERVER_ERROR,
                &email,
                "Что-то пошло не так, попробуйте позже",
            )
        }
    }
}

pub async fn login_page(State(state): State<Arc<AppState>>) -> Response {
    render(&state, "login.html", StatusCode::OK, &base_context("Вход"))
}

pub async fn login_submit(
    State(state): State<Arc<AppState>>,
    cookies: Cookies,
    Form(input): Form<CredentialsForm>,
) -> Response {
    let email = input.email.trim().to_owned();
    match users::authenticate(&state.pool, &email, &input.password).await {
        Ok(user) => {
            let mut session = read_session(&cookies, &state);
            session.user_id = Some(user.id);
            write_session(&cookies, &state, session);
            redirect("/tasks")
        }
        Err(_) => render_login(
            &state,
            StatusCode::UNAUTHORIZED,
            &email,
            "Неверный email или пароль",
        ),
    }
}

pub async fn logout_submit(State(state): State<Arc<AppState>>, cookies: Cookies) -> Response {
    let mut session = read_session(&cookies, &state);
    session.user_id = None;
    write_session(&cookies, &state, session);
    redirect("/")
}

fn render_register(state: &AppState, status: StatusCode, email: &str, error: &str) -> Response {
    let mut context = base_context("Регистрация");
    context.insert("email", email);
    context.insert("error", error);
    render(state, "register.html", status, &context)
}

fn render_login(state: &AppState, status: StatusCode, email: &str, error: &str) -> Response {
    let mut context = base_context("Вход");
    context.insert("email", email);
    context.insert("error", error);
    render(state, "login.html", status, &context)
}

async fn respond_with_tokens(state: &AppState, user_id: i64) -> Response {
    let access_token = match state.auth.issue_user_access(user_id) {
        Ok(token) => token,
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to issue token"),
    };
    let refresh_token = match state.auth.issue_user_refresh(user_id).await {
        Ok(token) => token,
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to issue token"),
    };
    Json(TokenResponse::new(access_token, refresh_token)).into_response()
}

impl TokenResponse {
    fn new(access_token: String, refresh_token: String) -> Self {
        Self {
            access_token,
            refresh_token,
            expires_in: ACCESS_LIFETIME_SECONDS,
            token_type: "Bearer",
        }
    }
}
