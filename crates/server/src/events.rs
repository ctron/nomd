//! Per-user broadcast of change events, streamed to clients via SSE.

use crate::{AppState, auth::AuthUser};
use actix_web::{Responder, web};
use actix_sse as sse;
use futures_util::{StreamExt, stream};
use nomd_common::api::{ChangeEvent, ServerEvent};
use std::{collections::HashMap, convert::Infallible, sync::Arc, sync::Mutex};
use tokio::sync::broadcast;

pub struct EventBus {
    capacity: usize,
    channels: Mutex<HashMap<i64, broadcast::Sender<Arc<ChangeEvent>>>>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(16),
            channels: Mutex::new(HashMap::new()),
        }
    }

    pub fn subscribe(&self, user_id: i64) -> broadcast::Receiver<Arc<ChangeEvent>> {
        let mut channels = self.channels.lock().expect("event bus lock");
        channels
            .entry(user_id)
            .or_insert_with(|| broadcast::channel(self.capacity).0)
            .subscribe()
    }

    /// End all event streams (on shutdown), so clients reconnect elsewhere
    /// instead of holding on to a stopping server.
    pub fn close_all(&self) {
        self.channels.lock().expect("event bus lock").clear();
    }

    pub fn publish(&self, user_id: i64, event: ChangeEvent) {
        let mut channels = self.channels.lock().expect("event bus lock");
        // a failed send means nobody is listening anymore
        if let Some(tx) = channels.get(&user_id)
            && tx.send(Arc::new(event)).is_err()
        {
            channels.remove(&user_id);
        }
    }
}

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/events", web::get().to(stream_events));
}

async fn stream_events(user: AuthUser, state: web::Data<AppState>) -> impl Responder {
    // subscribe before sending `hello`, so nothing between the client's
    // snapshot load and the first event gets lost
    let rx = state.bus.subscribe(user.user_id);

    let changes = stream::unfold(rx, |mut rx| async move {
        let event = match rx.recv().await {
            Ok(ev) => ServerEvent::Change(Box::new((*ev).clone())),
            Err(broadcast::error::RecvError::Lagged(n)) => {
                tracing::debug!(skipped = n, "event stream lagged");
                ServerEvent::Resync
            }
            Err(broadcast::error::RecvError::Closed) => return None,
        };
        Some((event, rx))
    });

    let events = stream::once(async { ServerEvent::Hello })
        .chain(changes)
        .map(|ev| {
            let json = serde_json::to_string(&ev).expect("server events serialize");
            Ok::<_, Infallible>(sse::Event::Data(sse::Data::new(json)))
        });

    sse::Sse::from_stream(events).with_keep_alive(state.keepalive)
}
