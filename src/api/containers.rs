use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use serde::Serialize;

use crate::runtime::ContainerDto;
use crate::state::AppState;

#[derive(Serialize)]
pub struct ContainersResponse {
    pub containers: Arc<Vec<ContainerDto>>,
}

pub async fn list(State(state): State<AppState>) -> Json<ContainersResponse> {
    Json(ContainersResponse {
        containers: state.catalog.current(),
    })
}

/// Stream the container list, sending a snapshot immediately and an update
/// whenever it changes.
pub async fn stream(
    State(state): State<AppState>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let mut rx = state.catalog.subscribe();
    let initial = rx.borrow().clone();

    let stream = async_stream::stream! {
        match Event::default()
            .event("containers")
            .json_data(ContainersResponse { containers: initial })
        {
            Ok(event) => yield Ok::<Event, Infallible>(event),
            Err(error) => yield Ok(Event::default().event("problem").data(error.to_string())),
        }

        while let Ok(()) = rx.changed().await {
            let containers = rx.borrow_and_update().clone();
            match Event::default()
                .event("containers")
                .json_data(ContainersResponse { containers })
            {
                Ok(event) => yield Ok(event),
                Err(error) => yield Ok(Event::default().event("problem").data(error.to_string())),
            }
        }
    };

    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}
