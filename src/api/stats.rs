use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;

use crate::runtime::ContainerStat;
use crate::state::AppState;

#[derive(Serialize)]
pub struct StatsPayload {
    pub stats: Arc<Vec<ContainerStat>>,
}

/// Stream resource statistics for every running container, one message per
/// second, with the latest snapshot sent immediately on connect.
pub async fn stream(
    State(state): State<AppState>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let mut rx = state.stats.subscribe();
    let initial = state.stats.snapshot();

    let stream = async_stream::stream! {
        match Event::default()
            .event("stats")
            .json_data(StatsPayload { stats: initial })
        {
            Ok(event) => yield Ok::<Event, Infallible>(event),
            Err(error) => yield Ok(Event::default().event("problem").data(error.to_string())),
        }

        loop {
            match rx.recv().await {
                Ok(snapshot) => {
                    match Event::default()
                        .event("stats")
                        .json_data(StatsPayload { stats: snapshot })
                    {
                        Ok(event) => yield Ok(event),
                        Err(error) => yield Ok(Event::default().event("problem").data(error.to_string())),
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    };

    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}
