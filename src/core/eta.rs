use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::types::LatLng;

/// Average urban delivery speed in km/h.
const AVG_SPEED_KMH: f64 = 24.0;
const PICKUP_HANDOFF_SECS: i64 = 120;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RouteStop {
    pub order_id: Uuid,
    pub stop_type: String,
    pub location: LatLng,
    pub eta_seconds: i64,
}

#[derive(Debug, Clone)]
pub struct ActiveDelivery {
    pub order_id: Uuid,
    pub restaurant: LatLng,
    pub dropoff: LatLng,
    pub picked_up: bool,
}

/// Calculates dynamic ETA in seconds from `rider_pos` to `target`.
pub fn estimate_eta_seconds(rider_pos: LatLng, target: LatLng) -> i64 {
    let dist_km = rider_pos.distance_km(&target);
    let travel_secs = (dist_km / AVG_SPEED_KMH) * 3600.0;
    (travel_secs.round() as i64).max(30)
}

/// Computes an ordered route for a rider carrying up to 2 orders (nearest-next greedy).
pub fn plan_route(start: LatLng, deliveries: &[ActiveDelivery]) -> Vec<RouteStop> {
    let mut stops = Vec::new();
    let mut pending_pickups: Vec<&ActiveDelivery> =
        deliveries.iter().filter(|d| !d.picked_up).collect();
    let mut pending_dropoffs: Vec<&ActiveDelivery> =
        deliveries.iter().filter(|d| d.picked_up).collect();

    let mut current = start;
    let mut elapsed = 0i64;

    while !pending_pickups.is_empty() || !pending_dropoffs.is_empty() {
        let mut best_idx = None;
        let mut best_is_pickup = false;
        let mut best_dist = f64::MAX;

        for (i, d) in pending_pickups.iter().enumerate() {
            let dist = current.distance_km(&d.restaurant);
            if dist < best_dist {
                best_dist = dist;
                best_idx = Some(i);
                best_is_pickup = true;
            }
        }
        for (i, d) in pending_dropoffs.iter().enumerate() {
            let dist = current.distance_km(&d.dropoff);
            if dist < best_dist {
                best_dist = dist;
                best_idx = Some(i);
                best_is_pickup = false;
            }
        }

        if let Some(idx) = best_idx {
            let travel = ((best_dist / AVG_SPEED_KMH) * 3600.0).round() as i64;
            elapsed += travel.max(15);

            if best_is_pickup {
                let d = pending_pickups.remove(idx);
                elapsed += PICKUP_HANDOFF_SECS;
                stops.push(RouteStop {
                    order_id: d.order_id,
                    stop_type: "pickup".to_string(),
                    location: d.restaurant,
                    eta_seconds: elapsed,
                });
                current = d.restaurant;
                pending_dropoffs.push(d);
            } else {
                let d = pending_dropoffs.remove(idx);
                stops.push(RouteStop {
                    order_id: d.order_id,
                    stop_type: "dropoff".to_string(),
                    location: d.dropoff,
                    eta_seconds: elapsed,
                });
                current = d.dropoff;
            }
        } else {
            break;
        }
    }

    stops
}
