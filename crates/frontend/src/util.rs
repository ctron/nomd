//! Small UI helpers.

use chrono::{DateTime, Utc};
use leptos::prelude::*;

/// Current time in ms, updated every 30 seconds (for "5m ago" labels).
pub fn now_signal() -> ReadSignal<f64> {
    #[derive(Clone, Copy)]
    struct Now(ReadSignal<f64>);
    if let Some(Now(s)) = use_context::<Now>() {
        return s;
    }
    let (now, set_now) = signal(js_sys::Date::now());
    let _ = set_interval_with_handle(
        move || set_now.set(js_sys::Date::now()),
        std::time::Duration::from_secs(30),
    );
    provide_context(Now(now));
    now
}

pub fn ago(t: DateTime<Utc>, now_ms: f64) -> String {
    let s = ((now_ms - t.timestamp_millis() as f64) / 1000.0).max(0.0) as i64;
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", s / 60),
        3600..86400 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

pub fn copy_to_clipboard(text: &str) {
    let _ = window().navigator().clipboard().write_text(text);
}

/// A "Copy" button that says whether the copy worked.
#[component]
pub fn CopyButton(#[prop(into)] text: String) -> impl IntoView {
    #[derive(Clone, Copy, PartialEq)]
    enum Copied {
        Not,
        Yes,
        Failed,
    }
    let state = RwSignal::new(Copied::Not);
    let copy = move |_| {
        let promise = window().navigator().clipboard().write_text(&text);
        leptos::task::spawn_local(async move {
            let ok = wasm_bindgen_futures::JsFuture::from(promise).await.is_ok();
            state.set(if ok { Copied::Yes } else { Copied::Failed });
            set_timeout(move || state.set(Copied::Not), std::time::Duration::from_secs(2));
        });
    };
    view! {
        <button
            type="button"
            class="small copy"
            class:copied=move || state.get() == Copied::Yes
            class:copy-failed=move || state.get() == Copied::Failed
            on:click=copy
        >
            {move || match state.get() {
                Copied::Not => "Copy",
                Copied::Yes => "Copied \u{2713}",
                Copied::Failed => "Copy failed",
            }}
        </button>
    }
}

/// The server URL as seen from the browser.
pub fn origin() -> String {
    window().location().origin().unwrap_or_default()
}

/// Quote for a POSIX shell (for commands shown to copy).
pub fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@,".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}
