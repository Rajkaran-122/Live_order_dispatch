use chrono::{DateTime, Utc};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DelayClassification {
    pub category: String,
    pub severity: String,
    pub explanation: String,
}

/// Classifies an order's delay based on its status, age, and rider assignment.
pub fn classify_delay(
    status: &str,
    has_rider: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> DelayClassification {
    let age_mins = (now - created_at).num_minutes();
    let stage_mins = (now - updated_at).num_minutes();

    match status {
        "PLACED" if stage_mins >= 5 => DelayClassification {
            category: "PAYMENT_PENDING".to_string(),
            severity: "medium".to_string(),
            explanation: format!(
                "Order has been awaiting payment confirmation for {stage_mins} minutes."
            ),
        },
        "ACCEPTED" | "PREPARING" if stage_mins >= 20 => DelayClassification {
            category: "KITCHEN_DELAY".to_string(),
            severity: "high".to_string(),
            explanation: format!(
                "Restaurant has been preparing this order for {stage_mins} minutes."
            ),
        },
        "READY" if !has_rider && stage_mins >= 5 => DelayClassification {
            category: "RIDER_SHORTAGE".to_string(),
            severity: "high".to_string(),
            explanation: format!(
                "Order is ready for pickup but no rider has accepted after {stage_mins} minutes."
            ),
        },
        "PICKED_UP" if age_mins >= 45 => DelayClassification {
            category: "TRANSIT_DELAY".to_string(),
            severity: "medium".to_string(),
            explanation: format!("Order is in transit; total elapsed time is {age_mins} minutes."),
        },
        _ => DelayClassification {
            category: "ON_TIME".to_string(),
            severity: "low".to_string(),
            explanation: "Order is progressing within expected SLA.".to_string(),
        },
    }
}
