//! Coding-assistant sessions on the desk.

use super::{
    canvas::Viewport,
    state::{DeskState, Selection},
};
use crate::{
    api,
    util::{ago, copy_to_clipboard, now_signal},
};
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{
    NewNode, Node, NodeKind, NodeStatus, Session, SessionState, TodoStatus, UpdateSession,
};

/// Sessions that are not on this desk (and not archived), most recent first.
pub fn inbox(state: DeskState) -> Vec<Session> {
    let placed: Vec<i64> = state
        .nodes
        .with(|m| m.values().filter_map(|n| n.with(|n| n.session_id)).collect());
    let mut list: Vec<Session> = state.sessions.with(|m| {
        m.values()
            .filter(|s| s.state != SessionState::Archived && !placed.contains(&s.id))
            .cloned()
            .collect()
    });
    list.sort_by_key(|s| std::cmp::Reverse(s.last_activity_at));
    list
}

pub fn state_class(s: SessionState) -> String {
    format!("pill session-{}", s.as_str())
}

/// `nomd resume <id>`
pub fn resume_hint(s: &Session) -> String {
    format!("nomd resume {}", s.id)
}

fn place(state: DeskState, viewport: RwSignal<Viewport>, session: &Session, index: usize) {
    let v = viewport.get_untracked();
    let x = ((320.0 - v.px) / v.zoom + (index % 4) as f64 * 30.0).round();
    let y = ((140.0 - v.py) / v.zoom + (index % 4) as f64 * 30.0).round();
    let new = NewNode {
        kind: NodeKind::Session,
        session_id: Some(session.id),
        title: session.display_title(),
        x,
        y,
        ..Default::default()
    };
    spawn_local(async move {
        match api::create_node(state.desk_id, new).await {
            Ok(n) => {
                let id = n.id;
                state.upsert_node(n);
                state.selection.set(Selection::Node(id));
            }
            Err(e) => state.show_error(e.to_string()),
        }
    });
}

#[component]
pub fn Inbox(state: DeskState, viewport: RwSignal<Viewport>) -> impl IntoView {
    let now = now_signal();
    view! {
        <aside class="inbox">
            <h3>"Sessions"</h3>
            {move || {
                let list = inbox(state);
                if list.is_empty() {
                    return view! {
                        <p class="muted small">
                            "No sessions waiting to be placed. Connect a coding agent: see Settings."
                        </p>
                    }
                        .into_any();
                }
                view! {
                    <ul>
                        {list
                            .into_iter()
                            .enumerate()
                            .map(|(i, s)| {
                                let s2 = s.clone();
                                let (done, total) = s.todo_progress();
                                view! {
                                    <li>
                                        <div class="inbox-head">
                                            <span class="pill agent">{s.agent.clone()}</span>
                                            <span class=state_class(s.state)>{s.state.as_str()}</span>
                                            <span class="muted small">
                                                {move || ago(s2.last_activity_at, now.get())}
                                            </span>
                                        </div>
                                        <div class="inbox-title">{s.display_title()}</div>
                                        <div class="muted small">
                                            {s.machine.clone()}
                                            {s.git_branch.clone().map(|b| format!(" · {b}"))}
                                            {(total > 0).then(|| format!(" · {done}/{total} todos"))}
                                        </div>
                                        <button class="small" on:click=move |_| place(state, viewport, &s, i)>
                                            "Place on desk"
                                        </button>
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                }
                    .into_any()
            }}
        </aside>
    }
}

/// The body of a session node on the canvas.
#[component]
pub fn SessionCardBody(state: DeskState, node: RwSignal<Node>) -> impl IntoView {
    let now = now_signal();
    let session = Memo::new(move |_| node.with(|n| state.session_of(n)));
    move || match session.get() {
        None => view! {
            <div class="node-title">{move || node.with(|n| n.title.clone())}</div>
            <div class="muted small">"session unknown"</div>
        }
            .into_any(),
        Some(s) => {
            let (done, total) = s.todo_progress();
            let pct = (done * 100).checked_div(total).unwrap_or(0);
            let current = s
                .todos
                .iter()
                .find(|t| t.status == TodoStatus::InProgress)
                .map(|t| t.content.clone());
            let at = s.last_activity_at;
            view! {
                <div class="node-head">
                    <span class="pill agent">{s.agent.clone()}</span>
                    <span class=state_class(s.state) title="Agent state">{s.state.as_str()}</span>
                    {move || {
                        let st = node.with(|n| n.status);
                        (st != NodeStatus::Todo).then(|| view! {
                            <span class=format!("pill status-{st}") title="Work status">{st.as_str()}</span>
                        })
                    }}
                    <span class="spacer"></span>
                    <span class="muted small">{move || ago(at, now.get())}</span>
                </div>
                <div class="node-title">{move || node.with(|n| n.title.clone())}</div>
                <div class="muted small ellipsis">
                    {s.machine.clone()}
                    {s.git_branch.clone().map(|b| format!(" · {b}"))}
                </div>
                {s.recap.clone().map(|r| { let t = r.clone(); view! { <div class="recap clamp" title=t>{r}</div> } })}
                {(total > 0)
                    .then(|| {
                        view! {
                            <div class="progress" title=format!("{done} of {total} todos done")>
                                <div class="bar" style:width=format!("{pct}%")></div>
                            </div>
                            <div class="small ellipsis">
                                {current.unwrap_or_else(|| format!("{done}/{total} todos done"))}
                            </div>
                        }
                    })}
            }
                .into_any()
        }
    }
}

/// Session details in the inspector.
#[component]
pub fn SessionDetails(state: DeskState, session_id: i64) -> impl IntoView {
    let now = now_signal();
    let session = move || state.sessions.with(|m| m.get(&session_id).cloned());
    let set_state = move |st: SessionState| {
        spawn_local(async move {
            let upd = UpdateSession { state: Some(st), ..Default::default() };
            match api::update_session(session_id, upd).await {
                Ok(s) => state.upsert_session(s),
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };

    let top = move || {
        session().map(|s| {
            let hint = resume_hint(&s);
            let hint2 = hint.clone();
            let cmd = s.resume_cmd.clone();
            let at = s.last_activity_at;
            view! {
                    <div class="row wrap">
                        <span class="pill agent">{s.agent.clone()}</span>
                        <span class=state_class(s.state)>{s.state.as_str()}</span>
                        <span class="muted small">{move || format!("active {}", ago(at, now.get()))}</span>
                    </div>
                    {s.recap.clone().map(|r| {
                        let rat = s.recap_at;
                        view! {
                            <div class="recap">
                                <div class="recap-head">
                                    "Last known state"
                                    {rat.map(|t| view! { <span>{move || format!(" · {}", ago(t, now.get()))}</span> })}
                                </div>
                                {r}
                            </div>
                        }
                    })}
                    <dl>
                        <dt>"Machine"</dt>
                        <dd>{s.machine.clone()}</dd>
                        {s.cwd.clone().map(|c| view! { <dt>"Directory"</dt><dd class="mono">{c}</dd> })}
                        {s.git_repo.clone().map(|r| view! { <dt>"Repository"</dt><dd class="mono">{r}</dd> })}
                        {s.git_branch.clone().map(|b| view! { <dt>"Branch"</dt><dd class="mono">{b}</dd> })}
                    </dl>
                    <div class="resume">
                        <code>{hint}</code>
                        <button
                            type="button"
                            class="small"
                            title="Copy"
                            on:click=move |_| copy_to_clipboard(&hint2)
                        >
                            "Copy"
                        </button>
                    </div>
                    {cmd.map(|c| view! { <div class="muted small mono">{c}</div> })}
            }
        })
    };
    // outside the view, so it survives the re-render on each report
    let prompt_open = RwSignal::new(false);
    // the bottom half re-renders with every report; the summary editor between
    // the halves does not, so typing is not interrupted
    let bottom = move || {
        session().map(|s| {
            let archived = s.state == SessionState::Archived;
            view! {
                    {s.last_prompt.clone().map(|p| view! {
                        <div
                            class="small last-prompt"
                            class:open=move || prompt_open.get()
                            title=move || if prompt_open.get() { "Click to collapse" } else { "Click to show all" }
                            on:click=move |_| prompt_open.update(|o| *o = !*o)
                        >
                            <span class="muted">"Last prompt: "</span>{p}
                        </div>
                    })}
                    {(!s.todos.is_empty()).then(|| view! {
                        <ul class="todos">
                            {s.todos.iter().map(|t| view! {
                                <li class=format!("todo-{}", t.status.as_str())>{t.content.clone()}</li>
                            }).collect_view()}
                        </ul>
                    })}
                    <div class="row">
                        {if archived {
                            view! { <button type="button" class="link small" on:click=move |_| set_state(SessionState::Ended)>"Unarchive"</button> }.into_any()
                        } else {
                            view! { <button type="button" class="link small" on:click=move |_| set_state(SessionState::Archived)>"Archive session"</button> }.into_any()
                        }}
                    </div>
            }
        })
    };
    let exists = move || state.sessions.with(|m| m.contains_key(&session_id));
    view! {
        <Show when=exists>
            <section class="session-details">
                {top}
                <SessionSummary state session_id />
                {bottom}
            </section>
        </Show>
    }
}

/// The session's handoff note (written by the agent with `set_session_summary`),
/// editable; saving an empty text removes it.
#[component]
fn SessionSummary(state: DeskState, session_id: i64) -> impl IntoView {
    let summary = Memo::new(move |_| {
        state.sessions.with(|m| m.get(&session_id).and_then(|s| s.summary.clone()))
    });
    let editing = RwSignal::new(false);
    let draft = RwSignal::new(String::new());
    let save = move |text: String| {
        spawn_local(async move {
            let upd = UpdateSession { summary: Some(text), ..Default::default() };
            match api::update_session(session_id, upd).await {
                Ok(s) => {
                    state.upsert_session(s);
                    editing.set(false);
                }
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };
    let edit = move |_| {
        draft.set(summary.get_untracked().unwrap_or_default());
        editing.set(true);
    };
    let remove = move |_| {
        let ok = window()
            .confirm_with_message("Delete the summary of this session?")
            .unwrap_or(false);
        if ok {
            save(String::new());
        }
    };
    move || {
        if editing.get() {
            view! {
                <div class="summary-box">
                    <div class="recap-head">"Summary"</div>
                    <textarea
                        class="summary-edit"
                        prop:value=move || draft.get()
                        on:input=move |ev| draft.set(event_target_value(&ev))
                    ></textarea>
                    <div class="row">
                        <button type="button" class="small" on:click=move |_| save(draft.get_untracked())>"Save"</button>
                        <button type="button" class="link small" on:click=move |_| editing.set(false)>"Cancel"</button>
                    </div>
                </div>
            }
                .into_any()
        } else {
            match summary.get() {
                Some(t) => view! {
                    <div class="summary-box">
                        <div class="row summary-head">
                            <div class="recap-head">"Summary"</div>
                            <span class="spacer"></span>
                            <button type="button" class="link small" on:click=edit>"Edit"</button>
                            <button type="button" class="link small" on:click=remove>"Delete"</button>
                        </div>
                        <div class="summary" title="Drag the corner to resize">{t}</div>
                    </div>
                }
                    .into_any(),
                None => view! {
                    <div class="row">
                        <button type="button" class="link small" on:click=edit>"Add summary"</button>
                    </div>
                }
                    .into_any(),
            }
        }
    }
}
