//! All coding-assistant sessions across machines.

use crate::{
    api,
    desk::{resume_hint, state_class},
    markdown,
    util::{CopyButton, ago, now_signal},
};
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{SessionState, UpdateSession};

#[component]
pub fn SessionList() -> impl IntoView {
    let now = now_signal();
    let sessions = LocalResource::new(api::sessions);
    let show_archived = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    let update = move |id: i64, upd: UpdateSession| {
        spawn_local(async move {
            match api::update_session(id, upd).await {
                Ok(_) => sessions.refetch(),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let set_state = move |id, st| update(id, UpdateSession { state: Some(st), ..Default::default() });
    let set_seen = move |id, seen| update(id, UpdateSession { seen: Some(seen), ..Default::default() });
    let delete = move |id: i64| {
        if !window().confirm_with_message("Delete this session record?").unwrap_or(false) {
            return;
        }
        spawn_local(async move {
            match api::delete_session(id).await {
                Ok(()) => sessions.refetch(),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    view! {
        <section class="page wide">
            <div class="row">
                <h2>"Sessions"</h2>
                <span class="spacer"></span>
                <label class="inline">
                    <input type="checkbox" bind:checked=show_archived />
                    "show archived"
                </label>
            </div>
            {move || error.get().map(|e| view! { <p class="error">{e}</p> })}
            <Suspense fallback=|| ()>
                {move || sessions.get().map(|r| match r {
                    Err(e) => view! { <p class="error">{e.to_string()}</p> }.into_any(),
                    Ok(list) => {
                        let list: Vec<_> = list
                            .into_iter()
                            .filter(|s| show_archived.get() || s.state != SessionState::Archived)
                            .collect();
                        if list.is_empty() {
                            return view! { <p class="muted">"No sessions reported yet. See Settings to connect a machine."</p> }.into_any();
                        }
                        view! {
                            <table class="list">
                                <tr>
                                    <th>"Session"</th><th>"State"</th><th>"Machine"</th><th>"Branch"</th>
                                    <th>"Active"</th><th>"Resume"</th><th></th>
                                </tr>
                                {list.into_iter().map(|s| {
                                    let hint = resume_hint(&s);
                                    let hint2 = hint.clone();
                                    let id = s.id;
                                    let archived = s.state == SessionState::Archived;
                                    let seen = s.seen_at.is_some();
                                    let at = s.last_activity_at;
                                    view! {
                                        <tr>
                                            <td>
                                                <span class="pill agent">{s.agent.clone()}</span>
                                                " "
                                                {s.display_title()}
                                                {s.last_state().map(|l| {
                                                    view! {
                                                        <div class="recap clamp markdown" class:message=l.label != "Last known state"
                                                            title=l.label inner_html=markdown::render(l.text, false) />
                                                    }
                                                })}
                                            </td>
                                            <td><span class=state_class(s.state)>{s.state.label()}</span></td>
                                            <td>{s.machine.clone()}</td>
                                            // long branch names are cut; the full name is in the tooltip
                                            <td class="mono small"><span class="branch" title=s.git_branch.clone()>{s.git_branch.clone()}</span></td>
                                            <td class="muted">{move || ago(at, now.get())}</td>
                                            <td>
                                                <code class="small">{hint}</code>
                                                <CopyButton text=hint2 />
                                            </td>
                                            <td><div class="stacked">
                                                // archived sessions are never in the inbox
                                                {(!archived).then(|| view! {
                                                    <button
                                                        class="link small"
                                                        title=if seen { "Mark as unseen: put it back into the desks' list of new sessions" } else { "Mark as seen: remove it from the desks' list of new sessions" }
                                                        on:click=move |_| set_seen(id, !seen)
                                                    >
                                                        {if seen { "Unseen" } else { "Seen" }}
                                                    </button>
                                                })}
                                                {if archived {
                                                    view! { <button class="link small" on:click=move |_| set_state(id, SessionState::Ended)>"Unarchive"</button> }.into_any()
                                                } else {
                                                    view! { <button class="link small" on:click=move |_| set_state(id, SessionState::Archived)>"Archive"</button> }.into_any()
                                                }}
                                                <button class="link small" on:click=move |_| delete(id)>"Delete"</button>
                                            </div></td>
                                        </tr>
                                    }
                                }).collect_view()}
                            </table>
                        }.into_any()
                    }
                })}
            </Suspense>
        </section>
    }
}
