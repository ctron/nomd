//! Cookie signing key, generated once and kept in the data directory.

use actix_web::cookie::Key;
use std::io::Write;
use std::path::Path;

pub const FILE: &str = "session.key";

pub fn load_or_create(data_dir: &Path) -> anyhow::Result<Key> {
    let path = data_dir.join(FILE);
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Key::try_from(bytes.as_slice())?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(data_dir)?;
            let key = Key::generate();
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            opts.open(&path)?.write_all(key.master())?;
            tracing::info!(path = %path.display(), "generated session key");
            Ok(key)
        }
        Err(e) => Err(e.into()),
    }
}
