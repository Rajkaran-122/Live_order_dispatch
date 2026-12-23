/// Computes a dispatch score for a candidate rider (lower is better).
/// Factors in:
/// - Distance to restaurant (km)
/// - Capacity headroom (prefers idle riders under normal load, but allows batching under surge)
/// - Surge multiplier (relaxes batching penalty when surge >= 1.3)
pub fn score_rider(
    distance_km: f64,
    active_orders: i32,
    capacity: i32,
    surge_multiplier: f64,
) -> f64 {
    let load_ratio = if capacity > 0 {
        active_orders as f64 / capacity as f64
    } else {
        1.0
    };
    let batch_penalty = if surge_multiplier >= 1.3 {
        load_ratio * 0.5
    } else {
        load_ratio * 1.5
    };
    distance_km + batch_penalty
}
