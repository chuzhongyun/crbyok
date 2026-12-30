//! Never treat a lost cursor as a new installation. The installer seeds it.
use super::Result;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
pub fn now() -> Result<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "invalid clock")?
        .as_millis()
        .try_into()
        .map_err(|_| "clock overflow")
}
pub fn read(path: &Path, time: i64) -> Result<i64> {
    let raw = fs::read_to_string(path).map_err(|_| "checkpoint unavailable")?;
    let cursor = raw
        .trim()
        .parse::<i64>()
        .map_err(|_| "invalid checkpoint")?;
    if cursor <= 0 || cursor > time || time - cursor > 28 * 86_400_000 {
        return Err("checkpoint outside retention window");
    }
    Ok(cursor)
}
pub fn save(path: &Path, time: i64) -> Result<()> {
    fn replace(path: &Path, time: i64) -> std::io::Result<()> {
        let tmp = path.with_extension("next");
        let mut opts = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.create(true).truncate(true).write(true).open(&tmp)?;
        write!(f, "{time}")?;
        f.sync_all()?;
        fs::rename(tmp, path)?;
        #[cfg(unix)]
        File::open(path.parent().unwrap())?.sync_all()?;
        Ok(())
    }
    replace(path, time).map_err(|_| "cannot commit checkpoint")
}
