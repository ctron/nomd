use nomd_migration::{Migrator, MigratorTrait};
use sea_orm::{ConnectOptions, Database, DatabaseConnection, sqlx::sqlite::SqliteJournalMode};
use std::path::PathBuf;

/// Connect to the database and apply pending migrations.
pub async fn connect(url: &str) -> anyhow::Result<DatabaseConnection> {
    let db = open(url).await?;
    Migrator::up(&db, None).await?;
    Ok(db)
}

/// Connect to the database without migrating it.
pub async fn open(url: &str) -> anyhow::Result<DatabaseConnection> {
    if let Some(parent) = sqlite_file(url).as_deref().and_then(|p| p.parent()) {
        std::fs::create_dir_all(parent)?;
    }

    let mut opts = ConnectOptions::new(url);
    opts.sqlx_logging(false).map_sqlx_sqlite_opts(|o| {
        o.journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(std::time::Duration::from_secs(5))
    });
    Ok(Database::connect(opts).await?)
}

/// The file of a `sqlite://` database URL (`None` for other URLs and
/// in-memory databases).
pub fn sqlite_file(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("sqlite://")?;
    let path = rest.split('?').next()?;
    if path.is_empty() || path == ":memory:" {
        return None;
    }
    Some(PathBuf::from(percent_decode(path)))
}

/// Undo the percent-encoding of `sqlite_url()` (and any other `%XX`).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(b) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// In-memory database for tests.
pub async fn connect_memory() -> anyhow::Result<DatabaseConnection> {
    let mut opts = ConnectOptions::new("sqlite::memory:");
    // a single connection, otherwise every pooled connection gets its own database
    opts.max_connections(1).min_connections(1).sqlx_logging(false);
    let db = Database::connect(opts).await?;
    Migrator::up(&db, None).await?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn sqlite_file_of_url() {
        let url = nomd_common::config::sqlite_url(Path::new("/a%b/c?#.db"));
        assert_eq!(sqlite_file(&url).unwrap(), Path::new("/a%b/c?#.db"));
        assert_eq!(sqlite_file("sqlite:///srv/nomd.db?mode=rwc").unwrap(), Path::new("/srv/nomd.db"));
        assert_eq!(sqlite_file("sqlite::memory:"), None);
        assert_eq!(sqlite_file("sqlite://:memory:"), None);
    }
}
