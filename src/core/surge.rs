/// Computes dynamic surge multiplier from local pending demand and available rider capacity.
pub fn compute_surge_multiplier(pending_orders: i64, available_capacity: i64) -> f64 {
    if available_capacity <= 0 {
        return 2.0;
    }
    let ratio = pending_orders as f64 / available_capacity as f64;
    if ratio <= 0.8 {
        1.0
    } else if ratio <= 1.2 {
        1.25
    } else if ratio <= 2.0 {
        1.5
    } else {
        2.0
    }
}
