//! The live event stream (`/api/events`, a WebSocket).

use crate::api;
use leptos::{leptos_dom::helpers::TimeoutHandle, prelude::*, task::spawn_local};
use nomd_common::api::ServerEvent;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Event, MessageEvent, WebSocket};

const MAX_RETRY_DELAY: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveStatus {
    Connecting,
    Live,
    /// Lost the connection, retrying.
    Reconnecting,
    /// Gave up, the session expired.
    Unauthorized,
}

type EventHandler<T = Event> = Closure<dyn FnMut(T)>;

pub struct Live(Rc<Inner>);

struct Inner {
    status: RwSignal<LiveStatus>,
    on_event: Box<dyn Fn(ServerEvent)>,
    socket: RefCell<Option<Socket>>,
    retry: Cell<Option<TimeoutHandle>>,
    /// Failed attempts since the last connection
    failures: Cell<u32>,
    closed: Cell<bool>,
}

struct Socket {
    ws: WebSocket,
    // kept alive as long as the connection
    _closures: (EventHandler<MessageEvent>, EventHandler, EventHandler),
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.ws.set_onmessage(None);
        self.ws.set_onopen(None);
        self.ws.set_onclose(None);
        let _ = self.ws.close();
    }
}

impl Live {
    pub fn close(&self) {
        self.0.closed.set(true);
        if let Some(retry) = self.0.retry.take() {
            retry.clear();
        }
        self.0.socket.take();
    }
}

/// Connect, and reconnect when the connection is lost, until closed.
pub fn connect(status: RwSignal<LiveStatus>, on_event: impl Fn(ServerEvent) + 'static) -> Live {
    status.set(LiveStatus::Connecting);
    let inner = Rc::new(Inner {
        status,
        on_event: Box::new(on_event),
        socket: RefCell::new(None),
        retry: Cell::new(None),
        failures: Cell::new(0),
        closed: Cell::new(false),
    });
    inner.open();
    Live(inner)
}

fn url() -> Option<String> {
    let location = window().location();
    let scheme = if location.protocol().ok()? == "https:" { "wss" } else { "ws" };
    Some(format!("{scheme}://{}/api/events", location.host().ok()?))
}

impl Inner {
    fn open(self: &Rc<Self>) {
        let Some(ws) = url().and_then(|url| WebSocket::new(&url).ok()) else {
            leptos::logging::warn!("cannot open the event stream");
            return;
        };

        let this = Rc::downgrade(self);
        let on_message = EventHandler::new(move |m: MessageEvent| {
            let (Some(this), Some(text)) = (this.upgrade(), m.data().as_string()) else { return };
            match serde_json::from_str::<ServerEvent>(&text) {
                Ok(ev) => (this.on_event)(ev),
                Err(e) => leptos::logging::warn!("bad server event: {e}"),
            }
        });
        let this = Rc::downgrade(self);
        let on_open = EventHandler::new(move |_: Event| {
            if let Some(this) = this.upgrade() {
                this.failures.set(0);
                this.status.set(LiveStatus::Live);
            }
        });
        // also fired when connecting failed
        let this = Rc::downgrade(self);
        let on_close = EventHandler::new(move |_: Event| {
            if let Some(this) = this.upgrade() {
                this.status.set(LiveStatus::Reconnecting);
                spawn_local(Self::reconnect(Rc::downgrade(&this)));
            }
        });

        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));

        self.socket.replace(Some(Socket {
            ws,
            _closures: (on_message, on_open, on_close),
        }));
    }

    async fn reconnect(this: Weak<Self>) {
        // the browser does not tell why a handshake failed, so ask the API
        let unauthorized = matches!(api::me().await, Err(api::ApiError::Unauthorized));
        let Some(this) = this.upgrade().filter(|this| !this.closed.get()) else { return };
        if unauthorized {
            this.status.set(LiveStatus::Unauthorized);
            return;
        }

        let failures = this.failures.get();
        this.failures.set(failures.saturating_add(1));
        let delay = Duration::from_secs(1 << failures.min(4)).min(MAX_RETRY_DELAY);
        let weak = Rc::downgrade(&this);
        let retry = set_timeout_with_handle(
            move || {
                if let Some(this) = weak.upgrade() {
                    this.open();
                }
            },
            delay,
        );
        this.retry.set(retry.ok());
    }
}
