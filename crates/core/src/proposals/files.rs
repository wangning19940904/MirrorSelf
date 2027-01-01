//! Writing an approved pack or recipe: whole or not at all, and undone if
//! what follows fails.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::crypto::random_bytes;
use crate::error::conflict;

/// A file as it was before [`replace`].
#[derive(Debug)]
pub struct Written {
    path: PathBuf,
    before: Option<String>,
    made_dir: bool,
}

/// The text of `path`; `None` if there is no such file.
pub fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Writes `text` to `path`, provided the file still is `before`.
pub fn replace(path: &Path, before: Option<&str>, text: &str) -> Result<Written> {
    let now = read(path)?;
    if now.as_deref() != before {
        return Err(conflict(format!("{} changed while it was being approved; nothing was written", path.display())));
    }
    let dir = path.parent().expect("files go into a directory of the home");
    let made_dir = !dir.exists();
    if made_dir {
        create_private_dir(dir)?;
    }
    let written = Written { path: path.to_path_buf(), before: now, made_dir };
    match write_atomic(path, text) {
        Ok(()) => Ok(written),
        Err(e) => {
            written.remove_made_dir();
            Err(e)
        }
    }
}

impl Written {
    pub fn undo(self) -> Result<()> {
        match &self.before {
            Some(text) => write_atomic(&self.path, text)?,
            None => fs::remove_file(&self.path).with_context(|| format!("removing {}", self.path.display()))?,
        }
        self.remove_made_dir();
        Ok(())
    }

    fn remove_made_dir(&self) {
        if let (true, Some(dir)) = (self.made_dir, self.path.parent()) {
            // Fails if something else is in it by now, which is right.
            let _ = fs::remove_dir(dir);
        }
    }
}

/// A reader sees the old file or the new one. The temporary file's name
/// starts with a dot, so nothing that loads the directory reads it.
fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let name = path.file_name().expect("a file path").to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", hex::encode(random_bytes::<4>())));
    let result = write_new(&tmp, text).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.with_context(|| format!("writing {}", path.display()))
}

fn write_new(path: &Path, text: &str) -> std::io::Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

fn create_private_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).with_context(|| format!("creating {}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_is_whole_and_can_be_undone() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("recipes");
        let path = dir.join("a.toml");

        replace(&path, None, "one").unwrap().undo().unwrap();
        assert!(!dir.exists(), "a directory made for the file goes with it");

        replace(&path, None, "one").unwrap();
        assert_eq!(read(&path).unwrap().as_deref(), Some("one"));
        replace(&path, Some("one"), "two").unwrap().undo().unwrap();
        assert_eq!(read(&path).unwrap().as_deref(), Some("one"));
        let names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["a.toml"], "no temporary file stays behind");

        // Not what the caller looked at.
        for before in [None, Some("two")] {
            let e = replace(&path, before, "three").unwrap_err().to_string();
            assert!(e.contains("changed while it was being approved"), "{e}");
        }
        assert_eq!(read(&path).unwrap().as_deref(), Some("one"));
    }
}
