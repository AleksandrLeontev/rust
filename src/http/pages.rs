use std::sync::Arc;

use axum::{extract::State, http::StatusCode, response::Response};
use tower_cookies::Cookies;

use crate::{agents, models::AgentRole, users};

use super::{AppState, base_context, read_session, render};

pub async fn home(State(state): State<Arc<AppState>>, cookies: Cookies) -> Response {
    let session = read_session(&cookies, &state);
    let mut context = base_context("Главная");
    if let Some(user_id) = session.user_id
        && let Ok(user) = users::by_id(&state.pool, user_id).await
    {
        context.insert("user", &Some(user));
    }
    if let Some(agent_id) = session.agent_id
        && let Ok(agent) = agents::by_id(&state.pool, agent_id).await
    {
        context.insert("is_admin", &(agent.role == AgentRole::Admin));
        context.insert("agent", &Some(agent));
    }
    render(&state, "home.html", StatusCode::OK, &context)
}
