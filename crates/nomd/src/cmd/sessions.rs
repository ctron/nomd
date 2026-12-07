use crate::client::{self, Client};
use nomd_common::api::{Session, SessionState};
use std::path::PathBuf;
use time::OffsetDateTime;

pub fn ago(t: OffsetDateTime) -> String {
    let s = (OffsetDateTime::now_utc() - t).whole_seconds().max(0);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", s / 60),
        3600..86400 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

pub async fn list(config_path: Option<PathBuf>, all: bool) -> anyhow::Result<()> {
    let client = Client::new(client::load_config(&client::config_path(config_path))?)?;
    let sessions: Vec<Session> = client
        .sessions()
        .await?
        .into_iter()
        .filter(|s| all || s.state != SessionState::Archived)
        .collect();
    if sessions.is_empty() {
        println!("no sessions");
        return Ok(());
    }
    println!(
        "{:>5}  {:<9} {:<12} {:<8} {:>5}  {:<9}  TITLE",
        "ID", "AGENT", "MACHINE", "STATE", "TODOS", "ACTIVE"
    );
    for s in sessions {
        let (done, total) = s.todo_progress();
        let todos = if total > 0 { format!("{done}/{total}") } else { "-".into() };
        println!(
            "{:>5}  {:<9} {:<12} {:<8} {:>5}  {:<9}  {}",
            s.id,
            s.agent,
            s.machine,
            s.state.as_str(),
            todos,
            ago(s.last_activity_at),
            s.display_title()
        );
    }
    Ok(())
}
