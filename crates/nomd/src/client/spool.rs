//! Offline queue: reports that could not be delivered are kept as files and
//! sent with the next successful call.

use super::{Client, SendError};
use anyhow::Context;
use nomd_common::api::SessionReport;
use std::path::PathBuf;
use time::OffsetDateTime;
use time::macros::format_description;

/// At most this many queued reports are sent per call, to keep hooks fast.
const FLUSH_BATCH: usize = 25;
/// Reports older than this are dropped.
const MAX_AGE_DAYS: i64 = 14;

pub fn dir(client: &Client) -> PathBuf {
    client.config.spool_dir.clone().unwrap_or_else(|| {
        directories::ProjectDirs::from("", "", "nomd")
            .map(|d| d.cache_dir().join("spool"))
            .unwrap_or_else(|| std::env::temp_dir().join("nomd-spool"))
    })
}

pub fn store(client: &Client, report: &SessionReport) -> anyhow::Result<PathBuf> {
    let dir = dir(client);
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let now = OffsetDateTime::now_utc();
    let name = format!(
        "{}-{}.json",
        now.format(format_description!("[year][month][day]T[hour][minute][second].[subsecond digits:6]"))?,
        std::process::id()
    );
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec(report)?)?;
    Ok(path)
}

/// Send queued reports (oldest first). Stops at the first retryable failure.
pub async fn flush(client: &Client) -> anyhow::Result<usize> {
    let dir = dir(client);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(0);
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();

    let mut sent = 0;
    for path in files.into_iter().take(FLUSH_BATCH) {
        let report: SessionReport = match std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
        {
            Some(r) => r,
            None => {
                let _ = std::fs::remove_file(&path);
                continue;
            }
        };
        let too_old = report
            .at
            .is_some_and(|at| OffsetDateTime::now_utc() - at > time::Duration::days(MAX_AGE_DAYS));
        if !too_old {
            match client.report(&report).await {
                Ok(_) => sent += 1,
                Err(SendError::Retry(e)) => return Err(e),
                Err(e @ SendError::Rejected(_)) => eprintln!("nomd: dropping queued report: {e}"),
            }
        }
        let _ = std::fs::remove_file(&path);
    }
    Ok(sent)
}

/// Deliver a report now, or queue it. Never fails because of the server.
pub async fn deliver(client: &Client, mut report: SessionReport) -> anyhow::Result<()> {
    report.at.get_or_insert_with(OffsetDateTime::now_utc);
    // Let answers clear the waiting state even if the offline queue is long.
    // The server timestamps state updates, so older reports cannot restore it.
    let urgent = matches!(report.event.as_deref(), Some("answered" | "prompt" | "tool_finished"));
    if !urgent && flush(client).await.is_err() {
        store(client, &report)?;
        return Ok(());
    }
    match client.report(&report).await {
        Ok(_) => Ok(()),
        Err(SendError::Retry(e)) => {
            let path = store(client, &report)?;
            eprintln!("nomd: {e:#}; queued as {}", path.display());
            Ok(())
        }
        Err(e @ SendError::Rejected(_)) => Err(anyhow::anyhow!("{e}")),
    }
}
