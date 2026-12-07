//! Backups of a server: its database and the keys of its data directory, in
//! one `.tar.gz` file, to restore it or to set up a new server with it.
//!
//! The archive holds `manifest.json`, `nomd.db` (a consistent copy, made with
//! `VACUUM INTO` while the server may keep running), and `session.key` and
//! `secrets.key` (without the latter, the GitHub and JIRA tokens stored in the
//! database cannot be decrypted).

use crate::db;
use anyhow::{Context, bail};
use nomd_common::config::ServerConfig;
use nomd_migration::{Migrator, MigratorTrait};
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;

/// Version of the archive layout.
pub const FORMAT: u32 = 1;

const MANIFEST: &str = "manifest.json";
const DATABASE: &str = "nomd.db";
const SESSION_KEY: &str = crate::key::FILE;
const SECRETS_KEY: &str = crate::integrations::secrets::FILE;
const ENTRIES: [&str; 4] = [MANIFEST, DATABASE, SESSION_KEY, SECRETS_KEY];

/// Where a temporary restore is unpacked, inside the data directory.
const STAGING: &str = "restore.nomd-tmp";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    /// The nomd version that made the backup
    pub version: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created: OffsetDateTime,
    /// The database migrations applied in the backup
    pub migrations: Vec<String>,
}

/// The database file of a server config.
fn database_file(config: &ServerConfig) -> anyhow::Result<PathBuf> {
    let url = config.database_url();
    db::sqlite_file(&url).with_context(|| format!("only a SQLite database in a file can be backed up, not {url}"))
}

/// Write a backup of the server to `out` (replacing it). The server may keep
/// running meanwhile.
pub async fn create(config: &ServerConfig, out: &Path) -> anyhow::Result<Manifest> {
    let db_file = database_file(config)?;
    if !db_file.is_file() {
        bail!("there is no database at {}, nothing to back up", db_file.display());
    }

    let tmp_db = sibling(out, "db.nomd-tmp");
    let tmp_out = sibling(out, "nomd-tmp");
    let result = async {
        let conn = db::open(&config.database_url()).await?;
        let migrations = applied_migrations(&conn).await?;
        remove_if_exists(&tmp_db)?;
        let target = tmp_db.to_str().context("the backup's path must be valid UTF-8")?;
        conn.execute_unprepared(&format!("VACUUM INTO '{}'", target.replace('\'', "''")))
            .await
            .context("copying the database")?;
        conn.close().await.ok();

        let manifest = Manifest {
            format: FORMAT,
            version: env!("CARGO_PKG_VERSION").to_string(),
            created: OffsetDateTime::now_utc().replace_nanosecond(0)?,
            migrations,
        };

        let file = create_private(&tmp_out)?;
        let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut tar = tar::Builder::new(gz);
        let mtime = manifest.created.unix_timestamp().max(0) as u64;
        let mut add = |name: &str, data: &mut dyn Read, size: u64| -> std::io::Result<()> {
            let mut header = tar::Header::new_gnu();
            header.set_size(size);
            header.set_mode(0o600);
            header.set_mtime(mtime);
            header.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut header, name, data)
        };
        let json = serde_json::to_vec_pretty(&manifest)?;
        add(MANIFEST, &mut json.as_slice(), json.len() as u64)?;
        let db_len = std::fs::metadata(&tmp_db)?.len();
        add(DATABASE, &mut File::open(&tmp_db)?, db_len)?;
        // keys are made when the server first starts: a server that never ran has none
        for key in [SESSION_KEY, SECRETS_KEY] {
            match std::fs::read(config.server.data_dir.join(key)) {
                Ok(bytes) => add(key, &mut bytes.as_slice(), bytes.len() as u64)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("reading {key}")),
            }
        }
        tar.into_inner()?.finish()?.sync_all()?;
        std::fs::rename(&tmp_out, out).with_context(|| format!("writing {}", out.display()))?;
        Ok(manifest)
    }
    .await;
    remove_if_exists(&tmp_db).ok();
    if result.is_err() {
        remove_if_exists(&tmp_out).ok();
    }
    result
}

/// Restore a backup into the server's data directory and migrate it to this
/// version. The server must not be running. Refuses to replace an existing
/// database unless `force`.
pub async fn restore(config: &ServerConfig, archive: &Path, force: bool) -> anyhow::Result<Manifest> {
    let db_file = database_file(config)?;
    if db_file.exists() && !force {
        bail!(
            "there is a database at {} already; restoring replaces it and all its data (use --force to do that)",
            db_file.display()
        );
    }

    let data_dir = &config.server.data_dir;
    std::fs::create_dir_all(data_dir).with_context(|| format!("creating {}", data_dir.display()))?;
    let staging = data_dir.join(STAGING);
    let result = async {
        let manifest = unpack(archive, &staging)?;
        check_database(&staging.join(DATABASE)).await?;

        // the database last: a database without its keys would be worse than none
        for key in [SESSION_KEY, SECRETS_KEY] {
            move_file(&staging.join(key), &data_dir.join(key))?;
        }
        for suffix in ["-wal", "-shm", "-journal"] {
            remove_if_exists(&PathBuf::from(format!("{}{suffix}", db_file.display())))?;
        }
        move_file(&staging.join(DATABASE), &db_file)?;

        // bring it up to this version's schema
        db::connect(&config.database_url()).await?.close().await.ok();
        Ok(manifest)
    }
    .await;
    std::fs::remove_dir_all(&staging).ok();
    result
}

/// Read the manifest of a backup, without unpacking it.
pub fn inspect(archive: &Path) -> anyhow::Result<Manifest> {
    let mut tar = open_archive(archive)?;
    for entry in tar.entries()? {
        let entry = entry?;
        if entry.path()?.as_os_str() == MANIFEST {
            return parse_manifest(entry);
        }
    }
    bail!("{} has no manifest; is it a nomd backup?", archive.display())
}

fn open_archive(archive: &Path) -> anyhow::Result<tar::Archive<flate2::read::GzDecoder<File>>> {
    let file = File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    Ok(tar::Archive::new(flate2::read::GzDecoder::new(file)))
}

fn parse_manifest(reader: impl Read) -> anyhow::Result<Manifest> {
    #[derive(Deserialize)]
    struct Format {
        format: u32,
    }
    let mut bytes = Vec::new();
    // a manifest is small; don't read whatever else is there
    reader.take(1 << 20).read_to_end(&mut bytes)?;
    let Format { format } = serde_json::from_slice(&bytes).context("reading the backup's manifest")?;
    if format != FORMAT {
        bail!("this backup has format {format}, this version of nomd reads format {FORMAT}; use a newer nomd");
    }
    serde_json::from_slice(&bytes).context("reading the backup's manifest")
}

/// Unpack a backup into a fresh `staging` directory, checking its entries,
/// and make sure both keys are there (missing ones are generated).
fn unpack(archive: &Path, staging: &Path) -> anyhow::Result<Manifest> {
    if staging.exists() {
        std::fs::remove_dir_all(staging)?;
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(staging).with_context(|| format!("creating {}", staging.display()))?;

    let mut tar = open_archive(archive)?;
    let mut seen = BTreeSet::new();
    let mut manifest = None;
    for entry in tar.entries().with_context(|| format!("reading {}", archive.display()))? {
        let mut entry = entry.with_context(|| format!("reading {}", archive.display()))?;
        let path = entry.path()?.into_owned();
        // only the known names, never a path from the archive
        let Some(name) = ENTRIES.iter().find(|n| path.as_os_str() == **n) else {
            bail!("unexpected entry {} in the backup", path.display());
        };
        if entry.header().entry_type() != tar::EntryType::Regular {
            bail!("{name} in the backup is not a regular file");
        }
        if !seen.insert(*name) {
            bail!("{name} appears twice in the backup");
        }
        if *name == MANIFEST {
            manifest = Some(parse_manifest(&mut entry)?);
        } else {
            let mut out = create_private(&staging.join(name))?;
            std::io::copy(&mut entry, &mut out).with_context(|| format!("unpacking {name}"))?;
            out.sync_all()?;
        }
    }
    let manifest = manifest.context("the backup has no manifest; is it a nomd backup?")?;
    if !seen.contains(DATABASE) {
        bail!("the backup has no database");
    }
    // checks the keys, and makes those missing (from a server that never ran)
    crate::key::load_or_create(staging).context("the backup's session key")?;
    crate::integrations::secrets::Secrets::load_or_create(staging).context("the backup's secrets key")?;
    Ok(manifest)
}

/// Check an unpacked database: intact, and not from a newer nomd.
async fn check_database(file: &Path) -> anyhow::Result<()> {
    // plain options: leave the file's journal mode alone
    let url = nomd_common::config::sqlite_url(file).replace("mode=rwc", "mode=rw");
    let conn = sea_orm::Database::connect(sea_orm::ConnectOptions::new(url).sqlx_logging(false).to_owned())
        .await
        .context("opening the backup's database")?;
    let result = async {
        let row = conn
            .query_one_raw(Statement::from_string(conn.get_database_backend(), "PRAGMA integrity_check"))
            .await
            .context("checking the backup's database")?;
        let status: String = row.context("no answer to the integrity check")?.try_get_by_index(0)?;
        if status != "ok" {
            bail!("the backup's database is damaged: {status}");
        }
        let known: BTreeSet<String> = Migrator::migrations().iter().map(|m| m.name().to_string()).collect();
        let unknown: Vec<String> =
            applied_migrations(&conn).await?.into_iter().filter(|m| !known.contains(m)).collect();
        if !unknown.is_empty() {
            bail!(
                "the backup is from a newer version of nomd (its database has {}); restore it with that version or a newer one",
                unknown.join(", ")
            );
        }
        Ok(())
    }
    .await;
    conn.close().await.ok();
    result
}

async fn applied_migrations(conn: &DatabaseConnection) -> anyhow::Result<Vec<String>> {
    let rows = conn
        .query_all_raw(Statement::from_string(
            conn.get_database_backend(),
            "SELECT version FROM seaql_migrations ORDER BY version",
        ))
        .await
        .context("reading the database's migrations; is it a nomd database?")?;
    rows.into_iter().map(|r| Ok(r.try_get_by_index::<String>(0)?)).collect()
}

/// `path` with another extension appended: `x.tar.gz` → `x.tar.gz.<ext>`.
fn sibling(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".");
    s.push(ext);
    PathBuf::from(s)
}

fn create_private(path: &Path) -> anyhow::Result<File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path).with_context(|| format!("creating {}", path.display()))
}

fn remove_if_exists(path: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Move a file, also across file systems (a database outside the data directory).
fn move_file(from: &Path, to: &Path) -> anyhow::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = sibling(to, "nomd-tmp");
    let mut out = create_private(&tmp)?;
    std::io::copy(&mut File::open(from)?, &mut out).with_context(|| format!("writing {}", to.display()))?;
    out.sync_all()?;
    std::fs::rename(&tmp, to).with_context(|| format!("writing {}", to.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("nomd-backup-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&dir).ok();
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn config(dir: &Path) -> ServerConfig {
        let mut c = ServerConfig::default();
        c.server.data_dir = dir.to_path_buf();
        c
    }

    /// A server with a user and both keys, and a backup of it.
    async fn backed_up(tmp: &TempDir) -> (ServerConfig, PathBuf) {
        let a = config(&tmp.0.join("a"));
        let conn = db::connect(&a.database_url()).await.unwrap();
        crate::service::users::create(&conn, "alice", "correct-horse-battery").await.unwrap();
        crate::key::load_or_create(&a.server.data_dir).unwrap();
        crate::integrations::secrets::Secrets::load_or_create(&a.server.data_dir).unwrap();
        let out = tmp.0.join("backup.tar.gz");
        let manifest = create(&a, &out).await.unwrap();
        conn.close().await.unwrap();
        assert_eq!(manifest.format, FORMAT);
        assert_eq!(manifest.migrations.len(), Migrator::migrations().len());
        (a, out)
    }

    #[tokio::test]
    async fn restores_into_a_new_data_dir() {
        let tmp = TempDir::new("roundtrip");
        let (a, out) = backed_up(&tmp).await;
        assert_eq!(inspect(&out).unwrap().version, env!("CARGO_PKG_VERSION"));

        let b = config(&tmp.0.join("b"));
        restore(&b, &out, false).await.unwrap();
        let conn = db::connect(&b.database_url()).await.unwrap();
        assert_eq!(crate::service::users::count(&conn).await.unwrap(), 1);
        conn.close().await.unwrap();
        for key in [SESSION_KEY, SECRETS_KEY] {
            assert_eq!(
                std::fs::read(a.server.data_dir.join(key)).unwrap(),
                std::fs::read(b.server.data_dir.join(key)).unwrap()
            );
        }
        assert!(!b.server.data_dir.join(STAGING).exists());

        // a database is there now: only with force
        let err = restore(&b, &out, false).await.unwrap_err().to_string();
        assert!(err.contains("--force"), "{err}");
        restore(&b, &out, true).await.unwrap();
    }

    #[tokio::test]
    async fn refuses_a_backup_from_a_newer_version() {
        let tmp = TempDir::new("newer");
        let a = config(&tmp.0.join("a"));
        let conn = db::connect(&a.database_url()).await.unwrap();
        conn.execute_unprepared("INSERT INTO seaql_migrations (version, applied_at) VALUES ('m9999_future', 0)")
            .await
            .unwrap();
        let out = tmp.0.join("backup.tar.gz");
        create(&a, &out).await.unwrap();
        conn.close().await.unwrap();

        let b = config(&tmp.0.join("b"));
        let err = restore(&b, &out, false).await.unwrap_err().to_string();
        assert!(err.contains("newer version") && err.contains("m9999_future"), "{err}");
        assert!(!b.server.data_dir.join(DATABASE).exists());
    }

    #[tokio::test]
    async fn refuses_unknown_entries() {
        let tmp = TempDir::new("entries");
        let out = tmp.0.join("evil.tar.gz");
        let gz = flate2::write::GzEncoder::new(File::create(&out).unwrap(), flate2::Compression::default());
        let mut tar = tar::Builder::new(gz);
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        tar.append_data(&mut header, "escape", &b"x"[..]).unwrap();
        tar.into_inner().unwrap().finish().unwrap();

        let b = config(&tmp.0.join("b"));
        let err = restore(&b, &out, false).await.unwrap_err().to_string();
        assert!(err.contains("unexpected entry"), "{err}");
        assert!(!tmp.0.join("escape").exists());
        assert!(!b.server.data_dir.join(DATABASE).exists());
    }

    #[tokio::test]
    async fn refuses_a_missing_database() {
        let tmp = TempDir::new("nodb");
        let a = config(&tmp.0.join("a"));
        let err = create(&a, &tmp.0.join("x.tar.gz")).await.unwrap_err().to_string();
        assert!(err.contains("no database"), "{err}");
    }
}
