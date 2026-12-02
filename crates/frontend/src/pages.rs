use crate::{Auth, api};
use leptos::prelude::*;
use leptos_router::{components::Redirect, hooks::use_navigate};

#[component]
pub fn Login() -> impl IntoView {
    let auth = expect_context::<Auth>();
    let navigate = use_navigate();
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);

    let submit = Action::new_local(move |_: &()| {
        let (u, p) = (username.get_untracked(), password.get_untracked());
        async move { api::login(u, p).await }
    });

    Effect::new(move |_| match submit.value().get() {
        Some(Ok(me)) => {
            auth.me.set(Some(me));
            navigate("/", Default::default());
        }
        Some(Err(e)) => error.set(Some(e.to_string())),
        None => {}
    });

    view! {
        <form
            class="login"
            on:submit=move |ev| {
                ev.prevent_default();
                error.set(None);
                submit.dispatch(());
            }
        >
            <h1>"nomd"</h1>
            <label>
                "Username"
                <input type="text" autocomplete="username" autofocus bind:value=username />
            </label>
            <label>
                "Password"
                <input type="password" autocomplete="current-password" bind:value=password />
            </label>
            {move || error.get().map(|e| view! { <div class="error">{e}</div> })}
            <button type="submit" disabled=move || submit.pending().get()>
                "Log in"
            </button>
        </form>
    }
}

/// Renders the children only for a logged in user, redirects to the login otherwise.
#[component]
fn RequireAuth(children: ChildrenFn) -> impl IntoView {
    let auth = expect_context::<Auth>();
    move || {
        if !auth.checked.get() {
            ().into_any()
        } else if auth.me.get().is_some() {
            children().into_any()
        } else {
            view! { <Redirect path="/login" /> }.into_any()
        }
    }
}

#[component]
pub fn Home() -> impl IntoView {
    view! {
        <RequireAuth>
            <Shell>
                <p class="muted">"Your desks will appear here."</p>
            </Shell>
        </RequireAuth>
    }
}

#[component]
fn Shell(children: Children) -> impl IntoView {
    let auth = expect_context::<Auth>();
    let logout = Action::new_local(move |_: &()| async move {
        let _ = api::logout().await;
        auth.me.set(None);
    });

    view! {
        <header class="top">
            <span class="brand">"nomd"</span>
            <span class="spacer"></span>
            <span class="muted">{move || auth.me.get().map(|m| m.username)}</span>
            <button class="link" on:click=move |_| { logout.dispatch(()); }>
                "Log out"
            </button>
        </header>
        <main>{children()}</main>
    }
}
