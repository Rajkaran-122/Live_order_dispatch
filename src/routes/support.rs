use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    core::{
        delay::DelayClassification,
        support::{answer_support_query, ToolTrace},
    },
    error::AppResult,
    state::AppState,
};

#[derive(Deserialize, ToSchema)]
pub struct SupportAskRequest {
    pub order_id: Option<Uuid>,
    pub question: String,
}

#[derive(Serialize, ToSchema)]
pub struct SupportAskResponse {
    pub answer: String,
    pub order_id: Option<Uuid>,
    pub delay_classification: Option<DelayClassification>,
    pub tool_traces: Vec<ToolTrace>,
    pub used_llm: bool,
}

#[utoipa::path(
    post,
    path = "/api/support/ask",
    request_body = SupportAskRequest,
    responses((status = 200, body = SupportAskResponse))
)]
pub async fn ask(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<SupportAskRequest>,
) -> AppResult<Json<SupportAskResponse>> {
    let res = answer_support_query(&state, &user, req.order_id, &req.question).await?;
    Ok(Json(SupportAskResponse {
        answer: res.answer,
        order_id: res.order_id,
        delay_classification: res.delay_classification,
        tool_traces: res.tool_traces,
        used_llm: res.used_llm,
    }))
}
