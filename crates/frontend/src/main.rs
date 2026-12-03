mod api;
mod connections;
mod desk;
mod live;
mod pages;
mod sessions;
mod settings;
mod util;

use leptos::prelude::*;
use leptos_router::{
    components::{Route, Router, Routes},
    path,
};
use nomd_common::api::Me;

/// The logged in user, `None` while unknown or logged out.
#[derive(Clone, Copy)]
pub struct Auth {
    pub me: RwSignal<Option<Me>>,
    /// true once the initial `/api/me` check has finished
    pub checked: RwSignal<bool>,
}

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}

#[component]
fn App() -> impl IntoView {
    let auth = Auth {
        me: RwSignal::new(None),
        checked: RwSignal::new(false),
    };
    provide_context(auth);
    // one shared clock for relative times
    util::now_signal();

    leptos::task::spawn_local(async move {
        auth.me.set(api::me().await.ok());
        auth.checked.set(true);
    });

    view! {
        <Router>
            <Routes fallback=|| view! { <main>"Not found"</main> }>
                <Route path=path!("/login") view=pages::Login />
                <Route path=path!("/") view=pages::Home />
                <Route path=path!("/desk/:id") view=pages::Desk />
                <Route path=path!("/node/:id") view=pages::NodeLink />
                <Route path=path!("/sessions") view=pages::Sessions />
                <Route path=path!("/settings") view=pages::SettingsPage />
            </Routes>
        </Router>
    }
}
