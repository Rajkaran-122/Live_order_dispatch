use crate::{
    error::{AppError, AppResult},
    types::{OrderStatus, Role},
};

pub fn validate_transition(
    current: OrderStatus,
    target: OrderStatus,
    actor_role: Role,
    payment_status: &str,
) -> AppResult<()> {
    if !current.can_transition(target, actor_role) {
        return Err(AppError::InvalidTransition(format!(
            "Cannot transition from {} to {} as {}",
            current.as_str(),
            target.as_str(),
            actor_role.as_str()
        )));
    }
    if target == OrderStatus::Accepted && payment_status != "PAID" {
        return Err(AppError::InvalidTransition(
            "Order must be PAID before transitioning to ACCEPTED".to_string(),
        ));
    }
    Ok(())
}
