use super::{refs::ci_label, state::DeskState};
use crate::{
    api,
    live::{self, LiveStatus},
};
use leptos::prelude::*;
use nomd_common::api::{
    CiStatus, Node, NodeKind, NodeStatus, Ref, RefKind, RefStatus, ServerEvent,
    SessionState,
};
use send_wrapper::SendWrapper;
use std::{cell::Cell, cmp::Reverse, collections::BTreeMap, rc::Rc};
use time::OffsetDateTime;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OverallStatus {
    NeedsInput,
    Blocked,
    Ready,
    InProgress,
    Pending,
    Done,
}

impl OverallStatus {
    fn label(self) -> &'static str {
        match self {
            Self::NeedsInput => "Needs input",
            Self::Blocked => "Blocked",
            Self::Ready => "Ready to continue",
            Self::InProgress => "In progress",
            Self::Pending => "Pending",
            Self::Done => "Done",
        }
    }

    /// The `data-work` value that selects the tint (see style.css); cards
    /// that are pending or done have none.
    fn tint(self) -> Option<&'static str> {
        match self {
            Self::NeedsInput => Some("input"),
            Self::Blocked => Some("blocked"),
            Self::Ready => Some("ready"),
            Self::InProgress => Some("progress"),
            Self::Pending | Self::Done => None,
        }
    }
}

fn overall_status(
    status: NodeStatus,
    session: Option<SessionState>,
    checks: impl IntoIterator<Item = CiStatus>,
) -> OverallStatus {
    use OverallStatus::*;
    if status == NodeStatus::Done {
        return Done;
    }
    let mut blocked = status == NodeStatus::Blocked;
    let mut checking = false;
    let mut queued = false;
    let mut ready = false;
    for ci in checks {
        blocked |= matches!(ci, CiStatus::Failure | CiStatus::NeedsUpdate);
        queued |= ci == CiStatus::MergeQueued;
        checking |= ci == CiStatus::Pending;
        ready |= ci == CiStatus::Ready;
    }
    if !queued && session == Some(SessionState::Waiting) {
        NeedsInput
    } else if blocked {
        Blocked
    } else if queued || checking || session == Some(SessionState::Active) {
        InProgress
    } else if ready {
        Ready
    } else if status == NodeStatus::Doing {
        InProgress
    } else {
        Pending
    }
}

fn assess(state: DeskState, node: &Node) -> (OverallStatus, Vec<String>) {
    assess_card(
        node.status,
        state.session_of(node).map(|s| s.state),
        state.refs_of(node.id).iter(),
    )
}

fn assess_card<'a>(
    status: NodeStatus,
    session: Option<SessionState>,
    refs: impl IntoIterator<Item = &'a Ref>,
) -> (OverallStatus, Vec<String>) {
    if status == NodeStatus::Done {
        return (OverallStatus::Done, Vec::new());
    }
    let mut reasons = Vec::new();
    if status == NodeStatus::Blocked {
        reasons.push("Card blocked".to_owned());
    }
    let checks = refs
        .into_iter()
        .filter(|r| {
            r.kind == RefKind::GithubPr
                && r.status != Some(RefStatus::Closed)
                && r.fetch_error.is_none()
        })
        .filter_map(|r| r.ci.map(|ci| (r, ci)));
    let status = overall_status(
        status,
        session,
        checks.map(|(r, ci)| {
            reasons.push(format!("{} · {}", r.key, ci_label(ci)));
            ci
        }),
    );
    if status == OverallStatus::NeedsInput {
        reasons.insert(0, "Session needs input".to_owned());
    }
    (status, reasons)
}

pub(super) fn includes(node: &Node) -> bool {
    !node.hidden
        && node.status != NodeStatus::Done
        && !matches!(node.kind, NodeKind::Portal | NodeKind::Note)
}

/// The overall status of a card and what led to it.
#[derive(Clone, PartialEq)]
pub(super) struct CardStatus {
    status: OverallStatus,
    reasons: Vec<String>,
}

impl CardStatus {
    pub(super) fn tint(&self) -> Option<&'static str> {
        self.status.tint()
    }

    pub(super) fn describe(&self) -> String {
        let mut text = format!("Overall status: {}", self.status.label());
        for reason in &self.reasons {
            text.push('\n');
            text.push_str(reason);
        }
        text
    }
}

/// Follows the overall status of a card; notes and desk links have none.
pub(super) fn card_status(state: DeskState, node: RwSignal<Node>) -> Memo<Option<CardStatus>> {
    Memo::new(move |_| {
        node.with(|n| {
            (!matches!(n.kind, NodeKind::Portal | NodeKind::Note)).then(|| {
                let (status, reasons) = assess(state, n);
                CardStatus { status, reasons }
            })
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkSort {
    Desk,
    Id,
    LastActive,
}

impl WorkSort {
    fn label(self) -> &'static str {
        match self {
            Self::Desk => "Desk",
            Self::Id => "Card ID",
            Self::LastActive => "Last active",
        }
    }

    fn order(self, rows: &mut [&WorkRow]) {
        match self {
            Self::Desk => {}
            Self::Id => rows.sort_by_key(|row| row.id),
            Self::LastActive => rows.sort_by_key(|row| (Reverse(row.last_active), row.id)),
        }
    }
}

struct WorkRow {
    id: i64,
    last_active: Option<OffsetDateTime>,
    url: String,
    title: String,
    desk: Option<String>,
    reasons: Vec<String>,
}

impl WorkRow {
    fn new(node: &Node, desk: Option<String>, reasons: Vec<String>) -> Self {
        Self {
            id: node.id,
            last_active: node.updated_at,
            url: format!("/desk/{}#{}", node.desk_id, node.id),
            title: if node.title.trim().is_empty() {
                format!("Card #{}", node.id)
            } else {
                node.title.clone()
            },
            desk,
            reasons,
        }
    }
}

type WorkGroups = BTreeMap<OverallStatus, Vec<WorkRow>>;

fn work_groups(groups: &WorkGroups, sort: WorkSort) -> impl IntoView + use<> {
    if groups.is_empty() {
        return view! { <p class="muted small">"No open work."</p> }.into_any();
    }
    groups.iter().map(|(group, rows)| {
        let mut rows: Vec<_> = rows.iter().collect();
        sort.order(&mut rows);
        view! {
        <section>
            <h4 data-work=group.tint()>{group.label()} <span>{rows.len()}</span></h4>
            <ul>
                {rows.iter().map(|row| view! {
                    <li>
                        <a class="inbox-title" href=row.url.clone()>{row.title.clone()}</a>
                        {row.desk.clone().map(|desk| view! { <span class="muted small">{desk}</span> })}
                        {row.reasons.iter().cloned().map(|reason| view! { <span class="muted small">{reason}</span> }).collect_view()}
                    </li>
                }).collect_view()}
            </ul>
        </section>
        }
    }).collect_view().into_any()
}

#[component]
pub fn WorkPanel(state: DeskState) -> impl IntoView {
    view! {
        <aside class="inbox work-panel" aria-label="Desk work">
            <h3>"Work"</h3>
            {move || {
                let mut groups = WorkGroups::new();
                for node in state.nodes.with(|nodes| nodes.values().cloned().collect::<Vec<_>>()) {
                    node.with(|n| {
                        if includes(n) {
                            let (status, reasons) = assess(state, n);
                            groups.entry(status).or_default().push(WorkRow::new(n, None, reasons));
                        }
                    });
                }
                work_groups(&groups, WorkSort::Desk)
            }}
        </aside>
    }
}

async fn load_all_work() -> Result<(WorkGroups, Vec<String>), api::ApiError> {
    let desks = api::desks().await?;
    let sessions: BTreeMap<_, _> = api::sessions()
        .await?
        .into_iter()
        .map(|s| (s.id, s))
        .collect();
    let mut groups = WorkGroups::new();
    let mut errors = Vec::new();
    for desk in desks {
        let snapshot = match api::snapshot(desk.id).await {
            Ok(snapshot) => snapshot,
            Err(err) => {
                errors.push(format!("{}: {err}", desk.name));
                continue;
            }
        };
        for node in snapshot.nodes.iter().filter(|n| includes(n)) {
            let session = node.session_id.and_then(|id| sessions.get(&id));
            let (status, reasons) = assess_card(
                node.status,
                session.map(|s| s.state),
                snapshot.refs.iter().filter(|r| r.node_id == node.id),
            );
            let mut row = WorkRow::new(node, Some(snapshot.desk.name.clone()), reasons);
            row.last_active = row.last_active.max(session.map(|s| s.last_activity_at));
            groups.entry(status).or_default().push(row);
        }
    }
    Ok((groups, errors))
}

#[component]
pub fn AllWork() -> impl IntoView {
    let result = RwSignal::new(None);
    let sort = RwSignal::new(WorkSort::Desk);
    let status = RwSignal::new(LiveStatus::Connecting);
    let auth = expect_context::<crate::Auth>();
    // While loading, coalesce changes into one subsequent snapshot pass.
    let pending = Rc::new(Cell::new(None));
    let load = move || {
        if pending.get().is_some() {
            pending.set(Some(true));
            return;
        }
        pending.set(Some(false));
        let pending = pending.clone();
        leptos::task::spawn_local(async move {
            loop {
                let snapshot = load_all_work().await;
                if result.is_disposed() {
                    return;
                }
                result.set(Some(snapshot));
                if pending.replace(None) != Some(true) {
                    break;
                }
                pending.set(Some(false));
            }
        });
    };
    load();
    let socket = live::connect(status, move |event| match event {
        ServerEvent::Hello | ServerEvent::Resync | ServerEvent::Change(_) => load(),
    });
    let socket = SendWrapper::new(socket);
    on_cleanup(move || socket.close());

    Effect::new(move |_| {
        if status.get() == LiveStatus::Unauthorized {
            auth.me.set(None);
        }
    });

    view! {
        <section class="page wide work-panel all-work">
            <div class="row wrap">
                <h2>"Work across all desks"</h2>
                <span class="spacer"></span>
                <crate::pages::PopoverMenu
                    id="work-sort-menu"
                    trigger=Box::new(move || view! { "Sort by " {move || sort.get().label()} }.into_any())
                >
                    {[WorkSort::Desk, WorkSort::Id, WorkSort::LastActive].into_iter().map(|option| view! {
                        <button
                            type="button"
                            popovertarget="work-sort-menu"
                            popovertargetaction="hide"
                            aria-pressed=move || (sort.get() == option).to_string()
                            on:click=move |_| sort.set(option)
                        >
                            {option.label()}
                        </button>
                    }).collect_view()}
                </crate::pages::PopoverMenu>
            </div>
            <Show when=move || status.get() == LiveStatus::Reconnecting>
                <p class="muted small" role="status">"Reconnecting to live updates…"</p>
            </Show>
            {move || result.with(|result| match result {
                Some(Ok((groups, errors))) => view! {
                    {errors.iter().cloned().map(|error| view! { <p class="error">{error}</p> }).collect_view()}
                    <div class="work-columns">{work_groups(groups, sort.get())}</div>
                }.into_any(),
                Some(Err(error)) => view! { <p class="error">{error.to_string()}</p> }.into_any(),
                None => view! { <p class="muted">"Loading work…"</p> }.into_any(),
            })}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_work_by_desk_order_id_or_recent_activity() {
        let row = |id, last_active| WorkRow {
            id,
            last_active,
            url: String::new(),
            title: String::new(),
            desk: None,
            reasons: Vec::new(),
        };
        let latest = OffsetDateTime::from_unix_timestamp(10).unwrap();
        let data = [row(1, None), row(3, Some(latest)), row(2, Some(latest))];
        let ids = |sort: WorkSort| {
            let mut rows: Vec<_> = data.iter().collect();
            sort.order(&mut rows);
            rows.into_iter().map(|row| row.id).collect::<Vec<_>>()
        };
        assert_eq!(ids(WorkSort::Desk), [1, 3, 2]);
        assert_eq!(ids(WorkSort::Id), [1, 2, 3]);
        assert_eq!(ids(WorkSort::LastActive), [2, 3, 1]);
    }

    #[test]
    fn categorizes_live_work() {
        use OverallStatus::*;
        assert!(overall_status(NodeStatus::Todo, None, []) == Pending);
        assert!(overall_status(NodeStatus::Doing, None, [CiStatus::Ready]) == Ready);
        assert!(overall_status(NodeStatus::Doing, Some(SessionState::Waiting), [CiStatus::MergeQueued]) == InProgress);
        assert!(overall_status(NodeStatus::Doing, None, [CiStatus::Ready, CiStatus::Pending]) == InProgress);
        assert!(overall_status(NodeStatus::Todo, None, [CiStatus::Success]) == Pending);
        assert!(overall_status(NodeStatus::Doing, None, [CiStatus::Ready, CiStatus::Failure]) == Blocked);
        assert!(overall_status(NodeStatus::Doing, None, [CiStatus::NeedsUpdate]) == Blocked);
        assert!(overall_status(NodeStatus::Blocked, Some(SessionState::Waiting), []) == NeedsInput);
        assert!(overall_status(NodeStatus::Done, Some(SessionState::Waiting), [CiStatus::Failure]) == Done);
    }
}
