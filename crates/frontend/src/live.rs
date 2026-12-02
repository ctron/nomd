//! The live event stream (`/api/events`, server-sent events).

use leptos::prelude::*;
use nomd_common::api::ServerEvent;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{EventSource, MessageEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveStatus {
    Connecting,
    Live,
    /// Lost the connection, the browser retries.
    Reconnecting,
    /// Gave up (e.g. the session expired).
    Closed,
}

type EventHandler = Closure<dyn FnMut(web_sys::Event)>;

pub struct Live {
    es: EventSource,
    // kept alive as long as the connection
    _closures: (Closure<dyn FnMut(MessageEvent)>, EventHandler, EventHandler),
}

impl Live {
    pub fn close(&self) {
        self.es.close();
    }
}

pub fn connect(status: RwSignal<LiveStatus>, on_event: impl Fn(ServerEvent) + 'static) -> Option<Live> {
    let es = EventSource::new("/api/events").ok()?;
    status.set(LiveStatus::Connecting);

    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |m: MessageEvent| {
        let Some(text) = m.data().as_string() else { return };
        match serde_json::from_str::<ServerEvent>(&text) {
            Ok(ev) => on_event(ev),
            Err(e) => leptos::logging::warn!("bad server event: {e}"),
        }
    });
    let on_open = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| status.set(LiveStatus::Live));
    let es2 = es.clone();
    let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
        status.set(if es2.ready_state() == EventSource::CLOSED {
            LiveStatus::Closed
        } else {
            LiveStatus::Reconnecting
        });
    });

    es.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    es.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    es.set_onerror(Some(on_error.as_ref().unchecked_ref()));

    Some(Live {
        es,
        _closures: (on_message, on_open, on_error),
    })
}
