use chrono::{Duration, Utc};
use dispatchflow::{
    core::{
        delay::classify_delay,
        eta::{estimate_eta_seconds, plan_route, ActiveDelivery},
        scoring::score_rider,
        state_machine::validate_transition,
    },
    types::{LatLng, OrderStatus, Role},
};
use uuid::Uuid;

#[test]
fn state_machine_enforces_role_transitions() {
    assert!(OrderStatus::Placed.can_transition(OrderStatus::Accepted, Role::Restaurant));
    assert!(!OrderStatus::Placed.can_transition(OrderStatus::Accepted, Role::Customer));
    assert!(!OrderStatus::Paid.can_transition(OrderStatus::Accepted, Role::Restaurant));
    assert!(OrderStatus::Ready.can_transition(OrderStatus::PickedUp, Role::Rider));
    assert!(!OrderStatus::Ready.can_transition(OrderStatus::Delivered, Role::Rider));
    assert!(OrderStatus::PickedUp.can_transition(OrderStatus::Delivered, Role::Rider));
}

#[test]
fn acceptance_requires_successful_payment() {
    assert!(validate_transition(
        OrderStatus::Placed,
        OrderStatus::Accepted,
        Role::Restaurant,
        "PENDING",
    )
    .is_err());
    assert!(validate_transition(
        OrderStatus::Placed,
        OrderStatus::Accepted,
        Role::Restaurant,
        "PAID",
    )
    .is_ok());
}

#[test]
fn eta_and_two_order_batching_produce_valid_route() {
    let start = LatLng {
        lat: 12.9716,
        lng: 77.5946,
    };
    let d1 = ActiveDelivery {
        order_id: Uuid::new_v4(),
        restaurant: LatLng {
            lat: 12.9750,
            lng: 77.5980,
        },
        dropoff: LatLng {
            lat: 12.9800,
            lng: 77.6050,
        },
        picked_up: false,
    };
    let d2 = ActiveDelivery {
        order_id: Uuid::new_v4(),
        restaurant: LatLng {
            lat: 12.9730,
            lng: 77.5960,
        },
        dropoff: LatLng {
            lat: 12.9820,
            lng: 77.6080,
        },
        picked_up: false,
    };

    let stops = plan_route(start, &[d1.clone(), d2]);
    assert_eq!(stops.len(), 4);
    assert!(stops
        .windows(2)
        .all(|w| w[0].eta_seconds <= w[1].eta_seconds));
    assert!(estimate_eta_seconds(start, d1.dropoff) >= 30);
}

#[test]
fn surge_relaxes_batching_penalty() {
    let normal_idle = score_rider(1.0, 0, 2, 1.0);
    let normal_busy = score_rider(1.0, 1, 2, 1.0);
    assert!(normal_idle < normal_busy);

    let surge_busy = score_rider(1.0, 1, 2, 1.5);
    assert!(surge_busy < normal_busy);
}

#[test]
fn delay_classifier_identifies_bottlenecks() {
    let now = Utc::now();
    let kitchen = classify_delay(
        "PREPARING",
        false,
        now - Duration::minutes(25),
        now - Duration::minutes(22),
        now,
    );
    assert_eq!(kitchen.category, "KITCHEN_DELAY");

    let shortage = classify_delay(
        "READY",
        false,
        now - Duration::minutes(15),
        now - Duration::minutes(7),
        now,
    );
    assert_eq!(shortage.category, "RIDER_SHORTAGE");
}
