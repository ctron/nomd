//! Coding-assistant sessions on the desk.

use super::{
    canvas::{NodeNotes, Viewport},
    state::{DeskState, Selection},
};
use crate::{
    api,
    markdown,
    util::{CopyButton, ago, now_signal},
};
use leptos::{prelude::*, task::spawn_local};
use nomd_common::{
    api::{DEFAULT_NODE_H, LastState, NewNode, Node, NodeKind, NodeStatus, Session, SessionState, TodoStatus, UpdateSession},
    text::clip,
};

/// Sessions the user has not dealt with yet (not placed on any desk, not
/// ticked off, not archived), most recent first.
pub fn inbox(state: DeskState) -> Vec<Session> {
    let mut list: Vec<Session> = state.sessions.with(|m| {
        m.values()
            .filter(|s| s.seen_at.is_none() && s.state != SessionState::Archived)
            .cloned()
            .collect()
    });
    list.sort_by_key(|s| std::cmp::Reverse(s.last_activity_at));
    list
}

/// Apply a change to a session and take the answer into the desk state.
fn update_session(state: DeskState, id: i64, upd: UpdateSession) {
    spawn_local(async move {
        match api::update_session(id, upd).await {
            Ok(s) => state.upsert_session(s),
            Err(e) => state.show_error(e.to_string()),
        }
    });
}

fn set_seen(state: DeskState, id: i64, seen: bool) {
    update_session(state, id, UpdateSession { seen: Some(seen), ..Default::default() });
}

pub fn state_class(s: SessionState) -> String {
    format!("pill session-{}", s.as_str())
}

/// `nomd resume <id>`
pub fn resume_hint(s: &Session) -> String {
    format!("nomd resume {}", s.id)
}

/// Put a session on the desk near the top left of the view; each new card
/// is offset a little from the previous one.
fn place(state: DeskState, viewport: RwSignal<Viewport>, session: &Session) {
    let v = viewport.get_untracked();
    let index = state.nodes.with_untracked(|m| m.len());
    let x = (320.0 - v.px) / v.zoom + (index % 4) as f64 * 30.0;
    let y = (140.0 - v.py) / v.zoom + (index % 4) as f64 * 30.0;
    place_at(state, session.id, session.display_title(), x, y);
}

/// Put a session on the desk with the card's top left corner at the world
/// position, and select it.
pub(super) fn place_at(state: DeskState, session_id: i64, title: String, x: f64, y: f64) {
    let new = NewNode {
        kind: NodeKind::Session,
        session_id: Some(session_id),
        title,
        x: x.round(),
        y: y.round(),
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

/// Start dragging a session (onto the desk, or onto a card that takes it).
fn drag_session(ev: leptos::ev::DragEvent, id: i64) {
    if let Some(d) = ev.data_transfer() {
        let _ = d.set_data(super::canvas::SESSION_DRAG, &id.to_string());
        d.set_effect_allowed("link");
    }
}

#[component]
pub fn Inbox(state: DeskState, viewport: RwSignal<Viewport>, open: RwSignal<bool>) -> impl IntoView {
    let now = now_signal();
    let browse = move |_| {
        open.set(false);
        state.selection.set(Selection::Sessions);
    };
    view! {
        <aside class="inbox">
            <h3>"New sessions"</h3>
            {move || {
                let list = inbox(state);
                if list.is_empty() {
                    return view! {
                        <p class="muted small">"No new sessions."</p>
                    }
                        .into_any();
                }
                view! {
                    <ul>
                        {list
                            .into_iter()
                            .map(|s| {
                                let s2 = s.clone();
                                let id = s.id;
                                let (done, total) = s.todo_progress();
                                view! {
                                    <li
                                        draggable="true"
                                        title=DRAG_HINT
                                        on:dragstart=move |ev| drag_session(ev, id)
                                    >
                                        <div class="inbox-head">
                                            <span class="pill agent">{s.agent.clone()}</span>
                                            <span class=state_class(s.state)>{s.state.label()}</span>
                                            <span class="muted small">
                                                {move || ago(s2.last_activity_at, now.get())}
                                            </span>
                                            <span class="spacer"></span>
                                            <button
                                                type="button"
                                                class="tick"
                                                title="Mark as seen (remove from this list)"
                                                on:click=move |_| set_seen(state, id, true)
                                            >
                                                "✓"
                                            </button>
                                        </div>
                                        <div class="inbox-title">{s.display_title()}</div>
                                        <div class="muted small">
                                            {s.machine.clone()}
                                            {s.git_branch.clone().map(|b| format!(" · {b}"))}
                                            {(total > 0).then(|| format!(" · {done}/{total} todos"))}
                                        </div>
                                        <button class="small" on:click=move |_| place(state, viewport, &s)>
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
            <button type="button" class="link small all-sessions" on:click=browse>
                "All sessions…"
            </button>
        </aside>
    }
}

const DRAG_HINT: &str = "Drag onto the desk to place it, or onto a card to make it this session's card";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    All,
    Here,
    Elsewhere,
}

/// Side panel (in place of the inspector) with all sessions and filters.
#[component]
pub fn SessionBrowser(state: DeskState, viewport: RwSignal<Viewport>) -> impl IntoView {
    let now = now_signal();
    let query = RwSignal::new(String::new());
    let shown_states = RwSignal::new(
        SessionState::ALL.iter().copied().filter(|s| *s != SessionState::Archived).collect::<Vec<_>>(),
    );
    let agent = RwSignal::new(String::new());
    let machine = RwSignal::new(String::new());
    let placement = RwSignal::new(Placement::All);
    let unseen_only = RwSignal::new(false);

    // session id -> its node on this desk
    let here = Memo::new(move |_| {
        state.nodes.with(|m| {
            m.values()
                .filter_map(|n| n.with(|n| n.session_id.map(|s| (s, n.id))))
                .collect::<std::collections::BTreeMap<i64, i64>>()
        })
    });
    let values = move |f: fn(&Session) -> String| {
        let mut v: Vec<String> = state.sessions.with(|m| m.values().map(f).collect());
        v.sort();
        v.dedup();
        v
    };
    let filtered = Memo::new(move |_| {
        let q = query.get().to_lowercase();
        let states = shown_states.get();
        let (agent, machine, placement, unseen) = (agent.get(), machine.get(), placement.get(), unseen_only.get());
        let here = here.get();
        let mut list: Vec<Session> = state.sessions.with(|m| {
            m.values()
                .filter(|s| states.contains(&s.state))
                .filter(|s| agent.is_empty() || s.agent == agent)
                .filter(|s| machine.is_empty() || s.machine == machine)
                .filter(|s| !unseen || s.seen_at.is_none())
                .filter(|s| match placement {
                    Placement::All => true,
                    Placement::Here => here.contains_key(&s.id),
                    Placement::Elsewhere => !here.contains_key(&s.id),
                })
                .filter(|s| {
                    q.is_empty()
                        || [Some(s.display_title()), s.last_prompt.clone(), s.cwd.clone(), s.git_branch.clone(), Some(s.machine.clone())]
                            .into_iter()
                            .flatten()
                            .any(|t| t.to_lowercase().contains(&q))
                })
                .cloned()
                .collect()
        });
        list.sort_by_key(|s| std::cmp::Reverse(s.last_activity_at));
        list
    });
    let total = move || state.sessions.with(|m| m.len());
    let toggle_state = move |st: SessionState| {
        shown_states.update(|v| {
            if let Some(i) = v.iter().position(|s| *s == st) {
                v.remove(i);
            } else {
                v.push(st);
            }
        })
    };

    view! {
        <aside class="inspector sessions-panel">
            <div class="row panel-head">
                <h3>"Sessions"</h3>
                <span class="muted small">{move || format!("{} of {}", filtered.with(|l| l.len()), total())}</span>
                <span class="spacer"></span>
                <button type="button" class="link small" title="Close" on:click=move |_| state.selection.set(Selection::None)>
                    "×"
                </button>
            </div>
            <div class="filters">
                <input
                    type="search"
                    placeholder="Search…"
                    title="Searches title, last prompt, directory, branch and machine"
                    prop:value=move || query.get()
                    on:input=move |ev| query.set(event_target_value(&ev))
                />
                <div class="chips">
                    {SessionState::ALL
                        .iter()
                        .copied()
                        .map(|st| view! {
                            <button
                                type="button"
                                class="chip"
                                class:on=move || shown_states.with(|v| v.contains(&st))
                                on:click=move |_| toggle_state(st)
                            >
                                {st.as_str()}
                            </button>
                        })
                        .collect_view()}
                </div>
                <div class="row">
                    <select on:change=move |ev| agent.set(event_target_value(&ev)) prop:value=move || agent.get()>
                        <option value="">"All agents"</option>
                        {move || values(|s| s.agent.clone()).into_iter().map(|a| view! { <option value=a.clone()>{a.clone()}</option> }).collect_view()}
                    </select>
                    <select on:change=move |ev| machine.set(event_target_value(&ev)) prop:value=move || machine.get()>
                        <option value="">"All machines"</option>
                        {move || values(|s| s.machine.clone()).into_iter().map(|m| view! { <option value=m.clone()>{m.clone()}</option> }).collect_view()}
                    </select>
                </div>
                <div class="row">
                    <select
                        on:change=move |ev| placement.set(match event_target_value(&ev).as_str() {
                            "here" => Placement::Here,
                            "elsewhere" => Placement::Elsewhere,
                            _ => Placement::All,
                        })
                    >
                        <option value="all">"Any desk"</option>
                        <option value="here">"On this desk"</option>
                        <option value="elsewhere">"Not on this desk"</option>
                    </select>
                    <label class="inline small">
                        <input type="checkbox" bind:checked=unseen_only />
                        "unseen only"
                    </label>
                </div>
            </div>
            <ul class="session-list">
                <For each=move || filtered.get() key=|s| (s.id, s.version) let:s>
                    {
                        let id = s.id;
                        let at = s.last_activity_at;
                        let seen = s.seen_at.is_some();
                        let archived = s.state == SessionState::Archived;
                        let s2 = s.clone();
                        view! {
                            <li
                                class:unseen=!seen
                                draggable=move || if here.with(|h| h.contains_key(&id)) { "false" } else { "true" }
                                title=move || (!here.with(|h| h.contains_key(&id))).then_some(DRAG_HINT)
                                on:dragstart=move |ev| drag_session(ev, id)
                            >
                                <div class="inbox-head">
                                    <span class="pill agent">{s.agent.clone()}</span>
                                    <span class=state_class(s.state)>{s.state.label()}</span>
                                    <span class="muted small">{move || ago(at, now.get())}</span>
                                    <span class="spacer"></span>
                                    <button
                                        type="button"
                                        class="tick"
                                        class:on=seen
                                        title=if seen { "Seen; click to put it back into the inbox" } else { "Mark as seen" }
                                        on:click=move |_| set_seen(state, id, !seen)
                                    >
                                        "✓"
                                    </button>
                                </div>
                                <div class="inbox-title">{s.display_title()}</div>
                                <div class="muted small ellipsis">
                                    {s.machine.clone()}
                                    {s.git_branch.clone().map(|b| format!(" · {b}"))}
                                    {s.cwd.clone().map(|c| format!(" · {c}"))}
                                </div>
                                {s.last_state().map(|l| {
                                    view! {
                                        <div class="recap clamp markdown" class:message=l.label != "Last known state"
                                            title=l.label inner_html=markdown::render(l.text, false) />
                                    }
                                })}
                                <div class="row">
                                    {move || match here.with(|h| h.get(&id).copied()) {
                                        Some(nid) => view! {
                                            <button type="button" class="small" on:click=move |_| state.selection.set(Selection::Node(nid))>
                                                "Show"
                                            </button>
                                        }.into_any(),
                                        None => view! {
                                            <button type="button" class="small" on:click={
                                                let s2 = s2.clone();
                                                move |_| place(state, viewport, &s2)
                                            }>
                                                "Place on desk"
                                            </button>
                                        }.into_any(),
                                    }}
                                    <button
                                        type="button"
                                        class="link small"
                                        on:click=move |_| update_session(state, id, UpdateSession {
                                            state: Some(if archived { SessionState::Ended } else { SessionState::Archived }),
                                            ..Default::default()
                                        })
                                    >
                                        {if archived { "Unarchive" } else { "Archive" }}
                                    </button>
                                </div>
                            </li>
                        }
                    }
                </For>
            </ul>
        </aside>
    }
}

fn current_action(s: &Session) -> Option<&str> {
    s.activity.as_deref().or_else(|| {
        s.todos.iter().find(|t| t.status == TodoStatus::InProgress).map(|t| t.content.as_str())
    })
}

fn waiting_text(s: &Session) -> Option<&str> {
    s.activity.as_deref().or_else(|| {
        // Sessions from before activity was stored can still have a recent Stop question.
        s.last_message.as_deref().filter(|_| s.last_message_at == Some(s.last_activity_at))
    })
}

fn message_after_handoff(s: &Session) -> Option<LastState<'_>> {
    if s.summary.is_some() && s.last_message_at? > s.summary_at? {
        Some(LastState { label: "Last message", text: s.last_message.as_deref()?, at: s.last_message_at })
    } else {
        None
    }
}

/// What the agent said last in the session details (the recap has its own
/// place at the top): the pending question, if any, then the last message.
fn latest_texts(s: &Session) -> Vec<LastState<'_>> {
    let question = (s.state == SessionState::Waiting)
        .then(|| waiting_text(s))
        .flatten()
        .map(|text| LastState { label: "Needs input", text, at: None });
    let message = s
        .last_message
        .as_deref()
        // the question is often the last message itself
        .filter(|m| question.as_ref().is_none_or(|q| q.text != *m))
        .map(|text| LastState { label: "Last message", text, at: s.last_message_at });
    question.into_iter().chain(message).collect()
}

fn session_preview(s: &Session) -> [Option<(&'static str, &str)>; 3] {
    match s.state {
        SessionState::Waiting => [waiting_text(s).map(|text| ("Needs input", text)), None, None],
        SessionState::FollowUp => [s.activity.as_deref().map(|text| ("Follow-up", text)), None, None],
        SessionState::Active => [
            s.last_prompt.as_deref().map(|text| ("Last prompt", text)),
            s.last_message.as_deref().map(|text| ("Last message", text)),
            current_action(s).map(|text| ("Current action", text)),
        ],
        _ => [
            message_after_handoff(s).map(|l| (l.label, l.text))
                .or_else(|| s.summary.as_deref().map(|text| ("Handoff", text)))
                .or_else(|| s.last_state().map(|l| (l.label, l.text))),
            None,
            None,
        ],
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
            <NodeNotes node />
        }
            .into_any(),
        Some(s) => {
            let rows = session_preview(&s);
            let has_preview = rows.iter().any(Option::is_some);
            let compact_preview = move || node.with(|n| {
                n.h <= DEFAULT_NODE_H && (has_preview || !n.body.trim().is_empty())
            });
            let preview = rows
                .into_iter()
                .flatten()
                .map(|(label, text)| (label, clip(text, 500)))
                .map(|(label, text)| view! {
                    <div class="small session-preview-text" class:action=label == "Current action" class:prompt=label == "Last prompt" class:message=label == "Last message">
                        <span class="muted">{label}": "</span>
                        {if matches!(label, "Last prompt" | "Current action") {
                            text.into_any()
                        } else {
                            view! { <div class="markdown" inner_html=markdown::render(&text, false) /> }.into_any()
                        }}
                    </div>
                })
                .collect_view();
            let (done, total) = s.todo_progress();
            let pct = (done * 100).checked_div(total).unwrap_or(0);
            let at = s.last_activity_at;
            view! {
                <div class="node-head" class:compact=compact_preview>
                    <span class="pill agent">{s.agent.clone()}</span>
                    <span class=state_class(s.state) title="Agent state">{s.state.label()}</span>
                    {move || {
                        let st = node.with(|n| n.status);
                        (st != NodeStatus::Todo).then(|| view! {
                            <span class=format!("pill status-{st}") title="Work status">{st.as_str()}</span>
                        })
                    }}
                    {move || {
                        let k = node.with(|n| n.kind);
                        matches!(k, NodeKind::Bug | NodeKind::Feature)
                            .then(|| view! { <span class=format!("pill kind kind-{k}")>{k.as_str()}</span> })
                    }}
                    <span class="spacer"></span>
                    <span class="muted small">{move || ago(at, now.get())}</span>
                </div>
                <div class="node-title" class:ellipsis=compact_preview>{move || node.with(|n| n.title.clone())}</div>
                {if has_preview {
                    view! { <div class="session-preview">{preview}</div> }.into_any()
                } else {
                    view! { <NodeNotes node /> }.into_any()
                }}
                <div class="muted small ellipsis">
                    {s.machine.clone()}
                    {s.git_branch.clone().map(|b| format!(" · {b}"))}
                </div>
                {(total > 0)
                    .then(|| {
                        view! {
                            <div class="progress" title=format!("{done} of {total} todos done")>
                                <div class="bar" style:width=format!("{pct}%")></div>
                            </div>
                            <div class="small ellipsis">{format!("{done}/{total} todos done")}</div>
                        }
                    })}
            }
                .into_any()
        }
    }
}

#[cfg(test)]
#[test]
fn card_preview_follows_the_session_state() {
    let at = "2026-01-01T00:00:00Z";
    let mut s: Session = serde_json::from_value(serde_json::json!({
        "id": 1, "machine_id": 1, "machine": "localhost", "agent": "codex", "external_id": "test",
        "state": "active", "started_at": at, "last_activity_at": at, "todos": [], "version": 1
    })).unwrap();
    assert_eq!(session_preview(&s), [None, None, None]);

    s.last_prompt = Some("Check the tests".into());
    s.last_message = Some("Previous turn".into());
    s.activity = Some("Running a command".into());
    assert_eq!(session_preview(&s), [
        Some(("Last prompt", "Check the tests")),
        Some(("Last message", "Previous turn")),
        Some(("Current action", "Running a command")),
    ]);

    s.state = SessionState::Waiting;
    s.activity = Some("Which suite?".into());
    assert_eq!(session_preview(&s), [Some(("Needs input", "Which suite?")), None, None]);
    s.activity = None;
    assert_eq!(session_preview(&s), [None, None, None]);

    s.state = SessionState::FollowUp;
    s.activity = Some("Should I commit?".into());
    assert_eq!(session_preview(&s), [Some(("Follow-up", "Should I commit?")), None, None]);
    s.activity = None;

    s.state = SessionState::Idle;
    s.recap = Some("The suite passed".into());
    assert_eq!(session_preview(&s), [Some(("Last known state", "The suite passed")), None, None]);
    s.summary = Some("Ready for review".into());
    assert_eq!(session_preview(&s), [Some(("Handoff", "Ready for review")), None, None]);

    s.summary_at = Some(ts(at));
    s.last_message_at = Some(ts("2025-12-31T23:59:59Z"));
    assert_eq!(session_preview(&s), [Some(("Handoff", "Ready for review")), None, None]);

    s.last_message = Some("Review is complete".into());
    s.last_message_at = Some(ts("2026-01-01T00:00:01Z"));
    assert_eq!(session_preview(&s), [Some(("Last message", "Review is complete")), None, None]);
}

#[cfg(test)]
#[test]
fn details_show_the_last_message_while_waiting() {
    let mut s: Session = serde_json::from_value(serde_json::json!({
        "id": 1, "machine_id": 1, "machine": "localhost", "agent": "claude", "external_id": "test",
        "state": "waiting", "started_at": "2026-01-01T00:00:00Z", "last_activity_at": "2026-01-01T00:00:02Z",
        "todos": [], "version": 1, "activity": "Allow the command?",
        "last_message": "Running the tests now", "last_message_at": "2026-01-01T00:00:01Z"
    })).unwrap();
    let texts = |s: &Session| latest_texts(s).iter().map(|l| (l.label, l.text.to_string())).collect::<Vec<_>>();
    assert_eq!(texts(&s), [
        ("Needs input", "Allow the command?".to_string()),
        ("Last message", "Running the tests now".to_string()),
    ]);

    // a question that is the last message shows once
    s.activity = Some("Running the tests now".into());
    assert_eq!(texts(&s), [("Needs input", "Running the tests now".to_string())]);

    s.state = SessionState::Active;
    assert_eq!(texts(&s), [("Last message", "Running the tests now".to_string())]);
}

/// Session details in the inspector.
#[component]
pub fn SessionDetails(state: DeskState, session_id: i64, card_id: i64) -> impl IntoView {
    let now = now_signal();
    let session = move || state.sessions.with(|m| m.get(&session_id).cloned());
    // agent, state and age first, then the last known state (in every state of
    // the session), the prompt and what the agent said last; the handoff note
    // follows, always in the same place
    let head = move || {
        session().map(|s| {
            let at = s.last_activity_at;
            let age = |t| Some(Signal::derive(move || ago(t, now.get())));
            let latest: Vec<_> = latest_texts(&s)
                .into_iter()
                .map(|l| (l.label, l.text.to_string(), l.at.and_then(age)))
                .collect();
            let action = (s.state == SessionState::Active).then(|| current_action(&s).map(str::to_string)).flatten();
            view! {
                    <div class="row wrap">
                        <span class="pill agent">{s.agent.clone()}</span>
                        <span class=state_class(s.state)>{s.state.label()}</span>
                        <span class="muted small">{move || format!("active {}", ago(at, now.get()))}</span>
                    </div>
                    {s.recap.clone().map(|text| view! {
                        <SessionText kind=TextKind::Recap label="Last known state" text age=s.recap_at.and_then(age) />
                    })}
                    {s.last_prompt.clone().map(|text| view! {
                        <SessionText kind=TextKind::Prompt label="Last prompt" text age=None />
                    })}
                    {latest.into_iter().map(|(label, text, age)| view! {
                        <SessionText kind=TextKind::Message label text age />
                    }).collect_view()}
                    {action.map(|text| view! { <p class="small"><span class="muted">"Current action: "</span>{text}</p> })}
            }
        })
    };
    let info = move || {
        session().map(|s| {
            view! {
                    <dl class="session-info">
                        <dt>"Machine"</dt>
                        <dd>{s.machine.clone()}</dd>
                        {s.cwd.clone().map(|c| view! { <dt>"Directory"</dt><dd class="mono">{c}</dd> })}
                        {s.git_repo.clone().map(|r| view! { <dt>"Repository"</dt><dd class="mono">{r}</dd> })}
                        {s.git_branch.clone().map(|b| view! { <dt>"Branch"</dt><dd class="mono">{b}</dd> })}
                    </dl>
            }
        })
    };
    let agent = RwSignal::new(None);
    let resume = move || {
        let selected = agent.get();
        let hint = match selected {
            Some(a) => format!("nomd resume {session_id} --agent {a} --card {card_id}"),
            None => format!("nomd resume {session_id}"),
        };
        view! {
            <div class="resume">
                <code>{hint.clone()}</code>
                <CopyButton text=hint />
            </div>
            {if selected.is_some() {
                view! { <p class="muted small">"Run in the project checkout on the destination machine to start a new session."</p> }.into_any()
            } else {
                (move || session().and_then(|s| s.resume_cmd)
                    .map(|cmd| view! { <div class="muted small mono">{cmd}</div> })).into_any()
            }}
        }
    };
    // these parts re-render with every report; the handoff note editor between
    // them does not, so typing is not interrupted
    let bottom = move || {
        session().map(|s| {
            view! {
                    {(!s.todos.is_empty()).then(|| view! {
                        <ul class="todos">
                            {s.todos.iter().map(|t| view! {
                                <li class=format!("todo-{}", t.status.as_str())>{t.content.clone()}</li>
                            }).collect_view()}
                        </ul>
                    })}
            }
        })
    };
    let exists = move || state.sessions.with(|m| m.contains_key(&session_id));
    view! {
        <Show when=exists>
            <section class="session-details">
                {head}
                <SessionSummary state session_id />
                {info}
                <div class="start-box">
                    <span class="field-label">"Resume"</span>
                    <div class="start-row">
                        <super::inspector::AgentSelect agent empty="Original session" allow_empty=true />
                        {resume}
                    </div>
                </div>
                {bottom}
            </section>
        </Show>
    }
}

/// What a [`SessionText`] shows; each has its own color.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextKind {
    /// The agent's recap ("last known state")
    Recap,
    /// The user's prompt
    Prompt,
    /// What the agent said or asks
    Message,
}

/// A labeled text of the session in the details, with its age if known;
/// long texts scroll, the corner resizes the box.
#[component]
fn SessionText(kind: TextKind, label: &'static str, text: String, age: Option<Signal<String>>) -> impl IntoView {
    view! {
        <div class="recap" class:prompt=kind == TextKind::Prompt class:message=kind == TextKind::Message>
            <div class="recap-head">
                {label}
                {age.map(|a| view! { <span>{move || format!(" · {}", a.get())}</span> })}
            </div>
            {if kind == TextKind::Prompt {
                text.into_any()
            } else {
                view! { <div class="markdown" inner_html=markdown::render(&text, true) /> }.into_any()
            }}
        </div>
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
            .confirm_with_message("Delete the handoff note of this session?")
            .unwrap_or(false);
        if ok {
            save(String::new());
        }
    };
    move || {
        if editing.get() {
            view! {
                <div class="summary-box">
                    <div class="recap-head">"Handoff note"</div>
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
                            <div class="recap-head">"Handoff note"</div>
                            <span class="spacer"></span>
                            <button type="button" class="link small" on:click=edit>"Edit"</button>
                            <button type="button" class="link small" on:click=remove>"Delete"</button>
                        </div>
                        <div class="summary markdown" title="Drag the corner to resize" inner_html=markdown::render(&t, true) />
                    </div>
                }
                    .into_any(),
                None => view! {
                    <div class="row">
                        <button type="button" class="link small" on:click=edit>"Add handoff note"</button>
                    </div>
                }
                    .into_any(),
            }
        }
    }
}

#[cfg(test)]
fn ts(s: &str) -> time::OffsetDateTime {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).unwrap()
}
