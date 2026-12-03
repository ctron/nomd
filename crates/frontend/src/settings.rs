//! Machines and API tokens; how to connect coding agents.

use crate::{
    api,
    util::{ago, copy_to_clipboard, now_signal, origin},
};
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{CreatedToken, MoveLinks, UpdateMe};

#[component]
pub fn Settings() -> impl IntoView {
    let now = now_signal();
    let machines = LocalResource::new(api::machines);
    let tokens = LocalResource::new(api::tokens);
    let error = RwSignal::new(None::<String>);
    let created = RwSignal::new(None::<CreatedToken>);
    let token_name = RwSignal::new(String::new());
    let token_machine = RwSignal::new(String::new());

    let refresh = move || {
        machines.refetch();
        tokens.refetch();
    };

    let create = move || {
        let (name, machine) = (token_name.get_untracked(), token_machine.get_untracked());
        spawn_local(async move {
            match api::create_token(name, machine).await {
                Ok(t) => {
                    created.set(Some(t));
                    token_name.set(String::new());
                    refresh();
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let revoke = move |id: i64| {
        spawn_local(async move {
            match api::delete_token(id).await {
                Ok(()) => refresh(),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let delete_machine = move |id: i64, name: String| {
        if !window()
            .confirm_with_message(&format!(
                "Delete machine \"{name}\" with its tokens and sessions?"
            ))
            .unwrap_or(false)
        {
            return;
        }
        spawn_local(async move {
            match api::delete_machine(id).await {
                Ok(()) => refresh(),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    // what happens to the connections of a card moved to another desk
    let auth = expect_context::<crate::Auth>();
    let move_links = move || auth.me.with(|m| m.as_ref().map(|m| m.move_links).unwrap_or_default());
    let set_move_links = move |ev: leptos::ev::Event| {
        let Ok(v) = event_target_value(&ev).parse::<MoveLinks>() else { return };
        spawn_local(async move {
            match api::update_me(UpdateMe { move_links: Some(v) }).await {
                Ok(me) => auth.me.set(Some(me)),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    let login_cmd = format!("nomd login --server {}", origin());
    let login_cmd2 = login_cmd.clone();

    view! {
        <section class="page">
            <h2>"Desks"</h2>
            <label class="setting">
                "When a card is moved to another desk (dropped on a desk link), its connections to cards that stay"
                <select on:change=set_move_links prop:value=move || move_links().as_str()>
                    <option value="portal">"attach to the desk link"</option>
                    <option value="reference">"become card links on both cards"</option>
                    <option value="both">"both"</option>
                </select>
            </label>

            <crate::connections::Connections />

            <h2>"Connect a machine"</h2>
            <p>"On each machine where you run coding agents:"</p>
            <div class="resume">
                <code>{login_cmd}</code>
                <button class="small" on:click=move |_| copy_to_clipboard(&login_cmd2)>"Copy"</button>
            </div>
            <p class="muted small">
                "Then hook up your agents, e.g. for Claude Code add the hooks from "
                <code>"adapters/claude-code"</code>
                " to its settings. Sessions show up in the desk's session inbox."
            </p>

            <h2>"Machines"</h2>
            <Suspense fallback=|| ()>
                {move || machines.get().map(|r| match r {
                    Ok(list) if list.is_empty() => view! { <p class="muted">"No machines yet."</p> }.into_any(),
                    Ok(list) => view! {
                        <table class="list">
                            <tr><th>"Name"</th><th>"Host"</th><th>"Last seen"</th><th></th></tr>
                            {list.into_iter().map(|m| {
                                let name = m.name.clone();
                                view! {
                                    <tr>
                                        <td>{m.name.clone()}</td>
                                        <td class="muted">{m.hostname.clone()}</td>
                                        <td class="muted">{move || m.last_seen_at.map(|t| ago(t, now.get())).unwrap_or_else(|| "never".into())}</td>
                                        <td><button class="link small" on:click=move |_| delete_machine(m.id, name.clone())>"Delete"</button></td>
                                    </tr>
                                }
                            }).collect_view()}
                        </table>
                    }.into_any(),
                    Err(e) => view! { <p class="error">{e.to_string()}</p> }.into_any(),
                })}
            </Suspense>

            <h2>"API tokens"</h2>
            <Suspense fallback=|| ()>
                {move || tokens.get().map(|r| match r {
                    Ok(list) if list.is_empty() => view! { <p class="muted">"No tokens."</p> }.into_any(),
                    Ok(list) => {
                        let machine_names = machines.get().and_then(|r| r.ok()).unwrap_or_default();
                        view! {
                            <table class="list">
                                <tr><th>"Name"</th><th>"Machine"</th><th>"Created"</th><th>"Last used"</th><th></th></tr>
                                {list.into_iter().map(|t| {
                                    let machine = t.machine_id
                                        .and_then(|id| machine_names.iter().find(|m| m.id == id))
                                        .map(|m| m.name.clone())
                                        .unwrap_or_else(|| "-".into());
                                    view! {
                                        <tr>
                                            <td>{t.name.clone()}</td>
                                            <td>{machine}</td>
                                            <td class="muted">{move || ago(t.created_at, now.get())}</td>
                                            <td class="muted">{move || t.last_used_at.map(|u| ago(u, now.get())).unwrap_or_else(|| "never".into())}</td>
                                            <td><button class="link small" on:click=move |_| revoke(t.id)>"Revoke"</button></td>
                                        </tr>
                                    }
                                }).collect_view()}
                            </table>
                        }.into_any()
                    }
                    Err(e) => view! { <p class="error">{e.to_string()}</p> }.into_any(),
                })}
            </Suspense>

            <form class="row" on:submit=move |ev| { ev.prevent_default(); error.set(None); create(); }>
                <label>"Token name" <input type="text" bind:value=token_name placeholder="e.g. CI runner" /></label>
                <label>"Machine" <input type="text" bind:value=token_machine placeholder="e.g. build-box" /></label>
                <button type="submit" disabled=move || token_name.with(|n| n.trim().is_empty()) || token_machine.with(|n| n.trim().is_empty())>
                    "Create token"
                </button>
            </form>
            {move || created.get().map(|t| {
                let secret = t.secret.clone();
                view! {
                    <div class="notice">
                        <p>"Token for " <strong>{t.machine.name.clone()}</strong> ". Copy it now, it is not shown again:"</p>
                        <div class="resume">
                            <code>{t.secret.clone()}</code>
                            <button class="small" on:click=move |_| copy_to_clipboard(&secret)>"Copy"</button>
                        </div>
                        <p class="muted small">"Put it into the machine's client config (" <code>"token = \"…\""</code> ")."</p>
                    </div>
                }
            })}
            {move || error.get().map(|e| view! { <p class="error">{e}</p> })}
        </section>
    }
}
