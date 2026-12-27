use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    core::delay::{classify_delay, DelayClassification},
    error::{AppError, AppResult},
    state::AppState,
    types::Role,
};

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ToolTrace {
    pub tool: String,
    pub output: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct SupportResponse {
    pub answer: String,
    pub order_id: Option<Uuid>,
    pub delay_classification: Option<DelayClassification>,
    pub tool_traces: Vec<ToolTrace>,
    pub used_llm: bool,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<Choice>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    content: Option<String>,
    tool_calls: Option<Vec<ToolCall>>,
}

#[derive(Debug, Deserialize)]
struct ToolCall {
    id: String,
    function: FunctionCall,
}

#[derive(Debug, Deserialize)]
struct FunctionCall {
    name: String,
    arguments: String,
}

pub async fn answer_support_query(
    state: &AppState,
    user: &AuthUser,
    order_id: Option<Uuid>,
    question: &str,
) -> AppResult<SupportResponse> {
    let resolved_order_id = match order_id {
        Some(id) => Some(id),
        None => resolve_latest_order_id(state, user).await?,
    };

    let order_context = if let Some(oid) = resolved_order_id {
        fetch_authorized_order_summary(state, user, oid).await?
    } else {
        None
    };

    let delay_info = order_context.as_ref().map(|ctx| {
        classify_delay(
            &ctx.status,
            ctx.has_rider,
            ctx.created_at,
            ctx.updated_at,
            Utc::now(),
        )
    });

    let mut tool_traces = Vec::new();
    if let Some(ctx) = &order_context {
        tool_traces.push(ToolTrace {
            tool: "get_order_status".to_string(),
            output: serde_json::json!({
                "order_id": ctx.id,
                "status": ctx.status,
                "payment_status": ctx.payment_status,
                "has_rider": ctx.has_rider,
            }),
        });
        if let Some(delay) = &delay_info {
            tool_traces.push(ToolTrace {
                tool: "classify_delay".to_string(),
                output: serde_json::to_value(delay).unwrap_or_default(),
            });
        }
    }

    if let Some(api_key) = &state.settings.llm_api_key {
        if let Ok(answer) = call_llm_with_tools(
            state,
            api_key,
            question,
            order_context.as_ref(),
            delay_info.as_ref(),
        )
        .await
        {
            return Ok(SupportResponse {
                answer,
                order_id: resolved_order_id,
                delay_classification: delay_info,
                tool_traces,
                used_llm: true,
            });
        }
    }

    // Deterministic grounded fallback
    let answer = match (&order_context, &delay_info) {
        (Some(ctx), Some(delay)) => format!(
            "Order {} is currently {} (payment: {}). {}.",
            ctx.id, ctx.status, ctx.payment_status, delay.explanation
        ),
        _ => "No orders found for your account. Please place an order or provide an order_id."
            .to_string(),
    };

    Ok(SupportResponse {
        answer,
        order_id: resolved_order_id,
        delay_classification: delay_info,
        tool_traces,
        used_llm: false,
    })
}

async fn resolve_latest_order_id(state: &AppState, user: &AuthUser) -> AppResult<Option<Uuid>> {
    let row = match user.role {
        Role::Customer => {
            sqlx::query(
                "SELECT id FROM orders WHERE customer_id = $1 ORDER BY created_at DESC LIMIT 1",
            )
            .bind(user.user_id)
            .fetch_optional(&state.db)
            .await?
        }
        _ => None,
    };
    Ok(row.map(|r| r.get("id")))
}

struct OrderSummary {
    id: Uuid,
    status: String,
    payment_status: String,
    has_rider: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

async fn fetch_authorized_order_summary(
    state: &AppState,
    user: &AuthUser,
    order_id: Uuid,
) -> AppResult<Option<OrderSummary>> {
    let row = sqlx::query(
        r#"
        SELECT o.id, o.customer_id, o.status, o.payment_status, o.rider_id,
               o.created_at, o.updated_at, r.owner_id AS restaurant_owner_id,
               rd.user_id AS rider_user_id
        FROM orders o
        JOIN restaurants r ON r.id = o.restaurant_id
        LEFT JOIN riders rd ON rd.id = o.rider_id
        WHERE o.id = $1
        "#,
    )
    .bind(order_id)
    .fetch_optional(&state.db)
    .await?;

    let Some(row) = row else {
        return Err(AppError::NotFound("Order not found".to_string()));
    };

    let customer_id: Uuid = row.get("customer_id");
    let restaurant_owner_id: Uuid = row.get("restaurant_owner_id");
    let rider_user_id: Option<Uuid> = row.get("rider_user_id");

    let authorized = match user.role {
        Role::Admin => true,
        Role::Customer => customer_id == user.user_id,
        Role::Restaurant => restaurant_owner_id == user.user_id,
        Role::Rider => rider_user_id == Some(user.user_id),
    };

    if !authorized {
        return Err(AppError::Forbidden(
            "You are not authorized to access this order".to_string(),
        ));
    }

    Ok(Some(OrderSummary {
        id: row.get("id"),
        status: row.get("status"),
        payment_status: row.get("payment_status"),
        has_rider: row.get::<Option<Uuid>, _>("rider_id").is_some(),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }))
}

async fn call_llm_with_tools(
    state: &AppState,
    api_key: &str,
    question: &str,
    order: Option<&OrderSummary>,
    delay: Option<&DelayClassification>,
) -> anyhow::Result<String> {
    let client = reqwest::Client::new();
    let context_json = serde_json::json!({
        "order": order.map(|o| serde_json::json!({
            "id": o.id,
            "status": o.status,
            "payment_status": o.payment_status,
            "has_rider": o.has_rider,
        })),
        "delay": delay,
    });

    let payload = serde_json::json!({
        "model": state.settings.llm_model,
        "messages": [
            {
                "role": "system",
                "content": "You are DispatchFlow Support. Answer strictly using the provided authorized order data. Never invent order details."
            },
            {
                "role": "user",
                "content": format!("Question: {question}\nAuthorized Context: {context_json}")
            }
        ],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "get_order_status",
                    "description": "Returns the verified status and delay classification for the authorized order.",
                    "parameters": { "type": "object", "properties": {} }
                }
            }
        ]
    });

    let resp: ChatCompletionResponse = client
        .post(&state.settings.llm_api_url)
        .bearer_auth(api_key)
        .json(&payload)
        .send()
        .await?
        .json()
        .await?;

    let msg = resp
        .choices
        .into_iter()
        .next()
        .map(|c| c.message)
        .ok_or_else(|| anyhow::anyhow!("Empty LLM response"))?;

    if let Some(calls) = msg.tool_calls {
        if let Some(call) = calls.first() {
            let follow_up = serde_json::json!({
                "model": state.settings.llm_model,
                "messages": [
                    {
                        "role": "system",
                        "content": "You are DispatchFlow Support. Answer strictly using the tool output."
                    },
                    { "role": "user", "content": question },
                    { "role": "assistant", "tool_calls": [{ "id": call.id, "type": "function", "function": { "name": call.function.name, "arguments": call.function.arguments } }] },
                    { "role": "tool", "tool_call_id": call.id, "content": context_json.to_string() }
                ]
            });
            let final_resp: ChatCompletionResponse = client
                .post(&state.settings.llm_api_url)
                .bearer_auth(api_key)
                .json(&follow_up)
                .send()
                .await?
                .json()
                .await?;
            if let Some(text) = final_resp
                .choices
                .into_iter()
                .next()
                .and_then(|c| c.message.content)
            {
                return Ok(text);
            }
        }
    }

    msg.content
        .ok_or_else(|| anyhow::anyhow!("No content in LLM response"))
}
