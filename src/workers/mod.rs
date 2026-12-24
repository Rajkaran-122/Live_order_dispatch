pub mod consumer;
pub mod presence;
pub mod relay;

use crate::state::AppState;

pub fn spawn_all(state: AppState) {
    tokio::spawn(relay::run_relay(state.clone()));
    tokio::spawn(consumer::run_consumer(state.clone()));
    tokio::spawn(presence::run_presence_sweeper(state));
}
