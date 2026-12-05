//! Atomic file writes: a temp file in the same folder, flushed to disk, then renamed over the target.
//!
//! NOTE: A crash mid-write leaves either the old file or the new one, never a truncated one.
//! NOTE: Temp names are `.<prefix><random>.tmp`, the same pattern the Python hub leaves behind, so either build ignores the other's leftovers.

use std::io::Write;
use std::path::Path;

pub fn write_atomic(path: &Path, prefix: &str, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut rnd = [0u8; 6];
    getrandom::getrandom(&mut rnd).map_err(|e| std::io::Error::other(e.to_string()))?;
    let suffix: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = dir.join(format!("{prefix}{suffix}.tmp"));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn replaces_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.json");
        super::write_atomic(&p, ".x-", b"one").unwrap();
        super::write_atomic(&p, ".x-", b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
