//! Per-user broadcast of change events, sent to clients via WebSocket.

use crate::{
    AppState,
    auth::{AuthUser, Via},
    error::ApiError,
};
use actix_web::{HttpRequest, HttpResponse, http::header, web};
use actix_ws::{CloseCode, Closed, Message, MessageStream, Session};
use nomd_common::api::{ChangeEvent, ServerEvent};
use std::{collections::HashMap, sync::Arc, sync::Mutex, time::Duration};
use tokio::{
    sync::broadcast::{self, error::RecvError},
    time::{Instant, interval_at},
};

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
    cfg.route("/events", web::get().to(events));
}

async fn events(
    req: HttpRequest,
    user: AuthUser,
    state: web::Data<AppState>,
    body: web::Payload,
) -> Result<HttpResponse, actix_web::Error> {
    // the browser sends the session cookie along, also for a page of another origin
    if user.via == Via::Session && !is_same_origin(&req, &state.public_url) {
        return Err(ApiError::Forbidden("cross-origin WebSocket").into());
    }
    let (response, session, messages) = actix_ws::handle(&req, body)?;

    // subscribe before sending `hello`, so nothing between the client's
    // snapshot load and the first event gets lost
    let rx = state.bus.subscribe(user.user_id);
    actix_web::rt::spawn(serve(session, messages, rx, state.keepalive));
    Ok(response)
}

/// WebSockets are not covered by the browser's same-origin policy: compare the
/// origin with the host of the request, or the configured URL (a proxy may
/// replace the host). Clients other than browsers send no origin.
fn is_same_origin(req: &HttpRequest, public_url: &str) -> bool {
    let Some(origin) = req.headers().get(header::ORIGIN) else {
        return true;
    };
    let Some((_, host)) = origin.to_str().ok().and_then(|o| o.split_once("://")) else {
        return false;
    };
    let public_host = public_url
        .split_once("://")
        .and_then(|(_, rest)| rest.split('/').next());
    host.eq_ignore_ascii_case(req.connection_info().host())
        || public_host.is_some_and(|h| host.eq_ignore_ascii_case(h))
}

async fn send(session: &mut Session, event: &ServerEvent) -> Result<(), Closed> {
    session
        .text(serde_json::to_string(event).expect("server events serialize"))
        .await
}

/// Send events until the client leaves, or the bus closes (on shutdown).
async fn serve(
    mut session: Session,
    mut messages: MessageStream,
    mut rx: broadcast::Receiver<Arc<ChangeEvent>>,
    keepalive: Duration,
) {
    if send(&mut session, &ServerEvent::Hello).await.is_err() {
        return;
    }

    let keepalive = keepalive.max(Duration::from_millis(100)); // zero panics
    let mut ping = interval_at(Instant::now() + keepalive, keepalive);
    // whether the client sent anything (a pong) since the last ping
    let mut alive = true;

    let reason = loop {
        let sent = tokio::select! {
            event = rx.recv() => match event {
                Ok(ev) => send(&mut session, &ServerEvent::Change(Box::new((*ev).clone()))).await,
                Err(RecvError::Lagged(n)) => {
                    tracing::debug!(skipped = n, "event stream lagged");
                    send(&mut session, &ServerEvent::Resync).await
                }
                Err(RecvError::Closed) => break Some(CloseCode::Away.into()),
            },
            _ = ping.tick() => {
                if !alive {
                    tracing::debug!("event stream client is gone");
                    break None;
                }
                alive = false;
                session.ping(b"").await
            }
            message = messages.recv() => {
                alive = true;
                match message {
                    Some(Ok(Message::Ping(data))) => session.pong(&data).await,
                    Some(Ok(Message::Close(reason))) => break reason,
                    Some(Ok(_)) => Ok(()),
                    Some(Err(_)) | None => break None,
                }
            }
        };
        if sent.is_err() {
            return;
        }
    };
    let _ = session.close(reason).await;
}
