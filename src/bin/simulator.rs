use hmac::{Hmac, Mac};
use rand::Rng;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Deserialize)]
struct ActorsResponse {
    customers: Vec<Actor>,
    restaurants: Vec<Actor>,
    riders: Vec<RiderActor>,
}

#[derive(Deserialize, Clone)]
struct Actor {
    id: Uuid,
    token: String,
}

#[derive(Deserialize, Clone)]
struct RiderActor {
    id: Uuid,
    token: String,
    capacity: usize,
}

#[derive(Deserialize)]
struct OrderResp {
    id: Uuid,
    total: i64,
}

#[derive(Deserialize)]
struct OffersListResp {
    offers: Vec<OfferResp>,
}

#[derive(Deserialize)]
struct OfferResp {
    offer_id: Uuid,
    order_id: Uuid,
}

#[derive(Serialize)]
struct WebhookData {
    order_id: Uuid,
    amount: i64,
}

#[derive(Serialize)]
struct WebhookPayload {
    id: String,
    #[serde(rename = "type")]
    event_type: String,
    data: WebhookData,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let base_url =
        std::env::var("SIM_BASE_URL").unwrap_or_else(|_| "http://localhost:8080".to_string());
    let webhook_secret = std::env::var("PAYMENT_WEBHOOK_SECRET")
        .unwrap_or_else(|_| "whsec_aiopen_r2_test".to_string());

    let client = Client::new();
    println!("Provisioning 50 customers, 10 restaurants, 100 riders at {base_url}...");

    let actors: ActorsResponse = client
        .post(format!("{base_url}/api/eval/actors"))
        .json(&serde_json::json!({
            "customers": 50,
            "restaurants": 10,
            "riders": 100,
            "near": { "lat": 12.9716, "lng": 77.5946 },
            "rider_capacity": 2
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let assignments: Arc<Mutex<HashMap<Uuid, Uuid>>> = Arc::new(Mutex::new(HashMap::new()));
    let delivered_orders: Arc<Mutex<HashSet<Uuid>>> = Arc::new(Mutex::new(HashSet::new()));
    let rider_loads: Arc<Mutex<HashMap<Uuid, usize>>> = Arc::new(Mutex::new(HashMap::new()));
    let duplicate_assignments = Arc::new(Mutex::new(0usize));
    let capacity_violations = Arc::new(Mutex::new(0usize));

    let start = Instant::now();
    let duration = Duration::from_secs(120);

    // Spawn 100 moving rider tasks (location updates every 5 seconds, polling offers)
    let mut handles = Vec::new();
    for rider in actors.riders.clone() {
        let c = client.clone();
        let base = base_url.clone();
        let assignments = assignments.clone();
        let delivered = delivered_orders.clone();
        let rider_loads = rider_loads.clone();
        let dups = duplicate_assignments.clone();
        let caps = capacity_violations.clone();

        handles.push(tokio::spawn(async move {
            let mut lat = 12.9716 + rand::thread_rng().gen_range(-0.02..0.02);
            let mut lng = 77.5946 + rand::thread_rng().gen_range(-0.02..0.02);
            let mut last_ping = Instant::now() - Duration::from_secs(5);

            while start.elapsed() < duration {
                if last_ping.elapsed() >= Duration::from_secs(5) {
                    lat += rand::thread_rng().gen_range(-0.001..0.001);
                    lng += rand::thread_rng().gen_range(-0.001..0.001);
                    let _ = c
                        .post(format!("{base}/api/riders/{}/location", rider.id))
                        .bearer_auth(&rider.token)
                        .json(&serde_json::json!({ "lat": lat, "lng": lng }))
                        .send()
                        .await;
                    last_ping = Instant::now();
                }

                if let Ok(resp) = c
                    .get(format!("{base}/api/riders/{}/offers", rider.id))
                    .bearer_auth(&rider.token)
                    .send()
                    .await
                {
                    if let Ok(list) = resp.json::<OffersListResp>().await {
                        for offer in list.offers {
                            if let Ok(acc) = c
                                .post(format!(
                                    "{base}/api/riders/{}/offers/{}/accept",
                                    rider.id, offer.offer_id
                                ))
                                .bearer_auth(&rider.token)
                                .send()
                                .await
                            {
                                if acc.status().is_success() {
                                    {
                                        let mut map = assignments.lock().await;
                                        if map.insert(offer.order_id, rider.id).is_some() {
                                            *dups.lock().await += 1;
                                        }
                                    }
                                    {
                                        let mut loads = rider_loads.lock().await;
                                        let load = loads.entry(rider.id).or_insert(0);
                                        *load += 1;
                                        if *load > rider.capacity {
                                            *caps.lock().await += 1;
                                        }
                                    }

                                    // Transition PICKED_UP -> DELIVERED and release capacity
                                    let _ = c
                                        .post(format!(
                                            "{base}/api/orders/{}/status",
                                            offer.order_id
                                        ))
                                        .bearer_auth(&rider.token)
                                        .json(&serde_json::json!({ "status": "PICKED_UP" }))
                                        .send()
                                        .await;

                                    let del_resp = c
                                        .post(format!(
                                            "{base}/api/orders/{}/status",
                                            offer.order_id
                                        ))
                                        .bearer_auth(&rider.token)
                                        .json(&serde_json::json!({ "status": "DELIVERED" }))
                                        .send()
                                        .await;

                                    if let Ok(dr) = del_resp {
                                        if dr.status().is_success() {
                                            delivered.lock().await.insert(offer.order_id);
                                            let mut loads = rider_loads.lock().await;
                                            if let Some(l) = loads.get_mut(&rider.id) {
                                                *l = l.saturating_sub(1);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }));
    }

    // Create 300 orders and drive them through payment -> ACCEPTED -> READY
    let mut created_orders: HashSet<Uuid> = HashSet::new();
    for i in 0..300 {
        let cust = &actors.customers[i % actors.customers.len()];
        let rest = &actors.restaurants[i % actors.restaurants.len()];

        let ord_resp = client
            .post(format!("{base_url}/api/orders"))
            .bearer_auth(&cust.token)
            .header("Idempotency-Key", format!("sim-order-{i}"))
            .json(&serde_json::json!({
                "restaurant_id": rest.id,
                "items": [{ "name": "Biryani", "quantity": 1, "price_cents": 25000 }],
                "delivery_lat": 12.9716 + (i as f64 % 10.0) * 0.002,
                "delivery_lng": 77.5946 + (i as f64 % 10.0) * 0.002
            }))
            .send()
            .await?
            .error_for_status()?;

        let ord: OrderResp = ord_resp.json().await?;
        created_orders.insert(ord.id);

        // Pay via signed webhook (t=<ts>,v1=<hmac>)
        let payload = WebhookPayload {
            id: format!("sim-pay-{i}"),
            event_type: "payment.succeeded".to_string(),
            data: WebhookData {
                order_id: ord.id,
                amount: ord.total,
            },
        };
        let body = serde_json::to_vec(&payload)?;
        let ts = chrono::Utc::now().timestamp();
        let mut mac = Hmac::<Sha256>::new_from_slice(webhook_secret.as_bytes())?;
        mac.update(format!("{ts}.").as_bytes());
        mac.update(&body);
        let sig = hex::encode(mac.finalize().into_bytes());

        client
            .post(format!("{base_url}/api/payments/webhook"))
            .header("X-Signature", format!("t={ts},v1={sig}"))
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await?
            .error_for_status()?;

        // Restaurant ACCEPTED -> READY
        client
            .post(format!("{base_url}/api/orders/{}/status", ord.id))
            .bearer_auth(&rest.token)
            .json(&serde_json::json!({ "status": "ACCEPTED" }))
            .send()
            .await?
            .error_for_status()?;

        client
            .post(format!("{base_url}/api/orders/{}/status", ord.id))
            .bearer_auth(&rest.token)
            .json(&serde_json::json!({ "status": "READY" }))
            .send()
            .await?
            .error_for_status()?;

        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    for h in handles {
        let _ = h.await;
    }

    let dups = *duplicate_assignments.lock().await;
    let caps = *capacity_violations.lock().await;
    let total_assigned = assignments.lock().await.len();
    let total_delivered = delivered_orders.lock().await.len();

    println!("Simulation complete in {:?}", start.elapsed());
    println!("Orders created: {}", created_orders.len());
    println!("Orders assigned: {total_assigned}");
    println!("Orders delivered: {total_delivered}");
    println!("Duplicate assignments: {dups}");
    println!("Rider capacity violations: {caps}");

    assert_eq!(created_orders.len(), 300, "Expected 300 orders created");
    assert_eq!(dups, 0, "Duplicate rider assignment detected!");
    assert_eq!(caps, 0, "Rider capacity violation detected!");
    Ok(())
}
