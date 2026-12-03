//! All coding-assistant sessions across machines.

use crate::{
    api,
    desk::{resume_hint, state_class},
    util::{ago, copy_to_clipboard, now_signal},
};
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{SessionState, UpdateSession};

#[component]
pub fn SessionList() -> impl IntoView {
    let now = now_signal();
    let sessions = LocalResource::new(api::sessions);
    let show_archived = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    let set_state = move |id: i64, st: SessionState| {
        spawn_local(async move {
            let upd = UpdateSession { state: Some(st), ..Default::default() };
            match api::update_session(id, upd).await {
                Ok(_) => sessions.refetch(),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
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
                                    <th>"Todos"</th><th>"Active"</th><th>"Resume"</th><th></th>
                                </tr>
                                {list.into_iter().map(|s| {
                                    let (done, total) = s.todo_progress();
                                    let hint = resume_hint(&s);
                                    let hint2 = hint.clone();
                                    let id = s.id;
                                    let archived = s.state == SessionState::Archived;
                                    let at = s.last_activity_at;
                                    view! {
                                        <tr>
                                            <td>
                                                <span class="pill agent">{s.agent.clone()}</span>
                                                " "
                                                {s.display_title()}
                                                {s.last_state().map(|l| {
                                                    let (label, text) = (l.label, l.text.to_string());
                                                    view! { <div class="recap clamp" class:message=label != "Last known state" title=label>{text}</div> }
                                                })}
                                            </td>
                                            <td><span class=state_class(s.state)>{s.state.as_str()}</span></td>
                                            <td>{s.machine.clone()}</td>
                                            <td class="mono small">{s.git_branch.clone()}</td>
                                            <td>{(total > 0).then(|| format!("{done}/{total}"))}</td>
                                            <td class="muted">{move || ago(at, now.get())}</td>
                                            <td>
                                                <code class="small">{hint}</code>
                                                <button class="link small" on:click=move |_| copy_to_clipboard(&hint2)>"Copy"</button>
                                            </td>
                                            <td class="nowrap">
                                                {if archived {
                                                    view! { <button class="link small" on:click=move |_| set_state(id, SessionState::Ended)>"Unarchive"</button> }.into_any()
                                                } else {
                                                    view! { <button class="link small" on:click=move |_| set_state(id, SessionState::Archived)>"Archive"</button> }.into_any()
                                                }}
                                                <button class="link small" on:click=move |_| delete(id)>"Delete"</button>
                                            </td>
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
