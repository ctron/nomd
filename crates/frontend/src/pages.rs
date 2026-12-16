use crate::{Auth, api, pinned::Pinned};
use nomd_common::api::UpdateDesk;
use leptos::{html, prelude::*};
use leptos_router::{
    components::{A, Redirect},
    hooks::use_navigate,
};

#[component]
pub fn Login() -> impl IntoView {
    let auth = expect_context::<Auth>();
    let navigate = use_navigate();
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let remember_me = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    let submit = Action::new_local(move |_: &()| {
        let (u, p) = (username.get_untracked(), password.get_untracked());
        let remember = remember_me.get_untracked();
        async move { api::login(u, p, remember).await }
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
            <label class="remember-me">
                <input type="checkbox" bind:checked=remember_me />
                "Remember me"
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
                <DeskList />
            </Shell>
        </RequireAuth>
    }
}

#[component]
pub fn Desk() -> impl IntoView {
    view! {
        <RequireAuth>
            <Shell full=true>
                <crate::desk::DeskPage />
            </Shell>
        </RequireAuth>
    }
}

/// `/node/<id>` (card links): open the card on whatever desk it is now.
#[component]
pub fn NodeLink() -> impl IntoView {
    let params = leptos_router::hooks::use_params_map();
    let navigate = use_navigate();
    let error = RwSignal::new(None::<String>);
    let id = params.with_untracked(|p| p.get("id").and_then(|v| v.parse::<i64>().ok()));
    leptos::task::spawn_local(async move {
        let Some(id) = id else { return error.set(Some("Not a card".into())) };
        match api::get_node(id).await {
            Ok(n) => navigate(
                &format!("/desk/{}#{id}", n.desk_id),
                leptos_router::NavigateOptions { replace: true, ..Default::default() },
            ),
            Err(_) => error.set(Some("This card does not exist anymore.".into())),
        }
    });
    view! {
        <RequireAuth>
            <Shell>
                <section class="page">
                    {move || error.get().map(|e| view! { <p class="muted">{e} " " <a href="/">"Back"</a></p> })}
                </section>
            </Shell>
        </RequireAuth>
    }
}

#[component]
pub fn Work() -> impl IntoView {
    view! {
        <RequireAuth>
            <Shell>
                <crate::desk::work::AllWork />
            </Shell>
        </RequireAuth>
    }
}

#[component]
pub fn Sessions() -> impl IntoView {
    view! {
        <RequireAuth>
            <Shell>
                <crate::sessions::SessionList />
            </Shell>
        </RequireAuth>
    }
}

#[component]
pub fn SettingsPage() -> impl IntoView {
    view! {
        <RequireAuth>
            <Shell>
                <crate::settings::Settings />
            </Shell>
        </RequireAuth>
    }
}

#[component]
fn DeskList() -> impl IntoView {
    let pinned = expect_context::<Pinned>();
    let desks = LocalResource::new(api::desks);
    // keep the navigation bar in step with what the list shows
    Effect::new(move |_| {
        if let Some(Ok(list)) = desks.get() {
            pinned.set_all(&list);
        }
    });
    let name = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let navigate = use_navigate();

    let create = Action::new_local(move |_: &()| {
        let n = name.get_untracked();
        async move { api::create_desk(n).await }
    });
    Effect::new(move |_| match create.value().get() {
        Some(Ok(d)) => navigate(&format!("/desk/{}", d.id), Default::default()),
        Some(Err(e)) => error.set(Some(e.to_string())),
        None => {}
    });

    let delete = move |id: i64, name: String| {
        if !window()
            .confirm_with_message(&format!("Delete desk \"{name}\" with everything on it?"))
            .unwrap_or(false)
        {
            return;
        }
        leptos::task::spawn_local(async move {
            match api::delete_desk(id).await {
                Ok(()) => desks.refetch(),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    let toggle_pin = move |id: i64, pin: bool| {
        leptos::task::spawn_local(async move {
            match api::update_desk(id, UpdateDesk { pinned: Some(pin), ..Default::default() }).await {
                Ok(_) => desks.refetch(),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    view! {
        <section class="desks">
            <h2>"Desks"</h2>
            <Suspense fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    desks
                        .get()
                        .map(|r| match r {
                            Ok(list) if list.is_empty() => {
                                view! { <p class="muted">"No desks yet, create your first one."</p> }.into_any()
                            }
                            Ok(list) => {
                                view! {
                                    <ul class="desk-list">
                                        {list
                                            .into_iter()
                                            .map(|d| {
                                                let name = d.name.clone();
                                                let pin = d.pinned;
                                                view! {
                                                    <li class:pinned=pin>
                                                        <button
                                                            class="star"
                                                            class:active=pin
                                                            title=if pin { "Unpin: remove from the navigation bar" } else { "Pin: show in the navigation bar and on top" }
                                                            aria-label=if pin { "Unpin desk" } else { "Pin desk" }
                                                            aria-pressed=if pin { "true" } else { "false" }
                                                            on:click=move |_| toggle_pin(d.id, !pin)
                                                        >
                                                            {if pin { "★" } else { "☆" }}
                                                        </button>
                                                        <a href=format!("/desk/{}", d.id)>{d.name}</a>
                                                        <span class="spacer"></span>
                                                        <button
                                                            class="link small"
                                                            title="Delete desk"
                                                            on:click=move |_| delete(d.id, name.clone())
                                                        >
                                                            "Delete"
                                                        </button>
                                                    </li>
                                                }
                                            })
                                            .collect_view()}
                                    </ul>
                                }
                                    .into_any()
                            }
                            Err(e) => view! { <p class="error">{e.to_string()}</p> }.into_any(),
                        })
                }}
            </Suspense>
            <form
                class="row"
                on:submit=move |ev| {
                    ev.prevent_default();
                    error.set(None);
                    create.dispatch(());
                }
            >
                <input type="text" placeholder="New desk name" bind:value=name />
                <button type="submit" disabled=move || name.with(|n| n.trim().is_empty())>
                    "Create"
                </button>
            </form>
            {move || error.get().map(|e| view! { <p class="error">{e}</p> })}
        </section>
    }
}

#[component]
pub(crate) fn GithubIcon(size: u32) -> impl IntoView {
    view! {
        <svg width=size height=size viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
            <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.65 7.65 0 0 1 4 0c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0 0 16 8c0-4.42-3.58-8-8-8Z" />
        </svg>
    }
}

#[component]
pub(crate) fn PopoverMenu(
    id: &'static str,
    trigger: Children,
    #[prop(optional)] menu_ref: NodeRef<html::Div>,
    children: Children,
) -> impl IntoView {
    view! {
        <button class="link account-trigger" type="button" popovertarget=id>
            {trigger()}
        </button>
        <div id=id class="account-menu" popover="auto" node_ref=menu_ref>
            {children()}
        </div>
    }
}

#[component]
fn Shell(#[prop(optional)] full: bool, children: Children) -> impl IntoView {
    let auth = expect_context::<Auth>();
    let pinned = expect_context::<Pinned>();
    let account_menu = NodeRef::<html::Div>::new();
    let logout = Action::new_local(move |_: &()| async move {
        let _ = api::logout().await;
        auth.me.set(None);
    });

    view! {
        <header class="top">
            <a class="brand" href="/">"nomd"</a>
            <nav>
                <A href="/" exact=true>"Desks"</A>
                <A href="/work">"Work"</A>
                <A href="/sessions">"Sessions"</A>
                <For each=move || pinned.0.get() key=|p| p.clone() let((id, name))>
                    <A href=format!("/desk/{id}") attr:class="pinned-desk">{name}</A>
                </For>
            </nav>
            <span class="spacer"></span>
            <a
                class="github-link"
                href=env!("CARGO_PKG_REPOSITORY")
                aria-label="nomd on GitHub (opens in a new tab)"
                title="nomd on GitHub"
                target="_blank"
                rel="noopener noreferrer"
            >
                <GithubIcon size=18 />
            </a>
            <PopoverMenu
                id="account-menu"
                menu_ref=account_menu
                trigger=Box::new(move || view! { {move || auth.me.get().map(|m| m.username)} }.into_any())
            >
                <A href="/settings" on:click=move |_| {
                    if let Some(menu) = account_menu.get() {
                        let _ = menu.hide_popover();
                    }
                }>"Settings"</A>
                <button
                    type="button"
                    popovertarget="account-menu"
                    popovertargetaction="hide"
                    on:click=move |_| { logout.dispatch(()); }
                >
                    "Log out"
                </button>
                <div class="account-version">{concat!("nomd ", env!("CARGO_PKG_VERSION"))}</div>
            </PopoverMenu>
        </header>
        <main class:full=full>{children()}</main>
    }
}
