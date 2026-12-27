use dispatchflow::core::routing::{estimate_eta_seconds, plan_route, ActiveDelivery};
use dispatchflow::core::surge::compute_surge_multiplier;
use dispatchflow::types::LatLng;
use uuid::Uuid;

#[test]
fn two_order_batching_and_surge_calculation() {
    let start = LatLng {
        lat: 12.9716,
        lng: 77.5946,
    };
    let d1 = ActiveDelivery {
        order_id: Uuid::new_v4(),
        restaurant: LatLng {
            lat: 12.973,
            lng: 77.596,
        },
        dropoff: LatLng {
            lat: 12.980,
            lng: 77.602,
        },
        picked_up: false,
    };
    let d2 = ActiveDelivery {
        order_id: Uuid::new_v4(),
        restaurant: LatLng {
            lat: 12.974,
            lng: 77.597,
        },
        dropoff: LatLng {
            lat: 12.982,
            lng: 77.605,
        },
        picked_up: false,
    };
    let stops = plan_route(start, &[d1.clone(), d2]);
    assert_eq!(stops.len(), 4);
    assert!(estimate_eta_seconds(start, d1.dropoff) >= 30);

    assert_eq!(compute_surge_multiplier(4, 10), 1.0);
    assert_eq!(compute_surge_multiplier(15, 10), 1.5);
    assert_eq!(compute_surge_multiplier(5, 0), 2.0);
}
