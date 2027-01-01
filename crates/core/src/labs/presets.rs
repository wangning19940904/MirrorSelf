//! The schema packs of `examples/schema/`, carried in the binary so that a
//! home can start from one without a copy of the repository.
//!
//! A preset is an ordinary pack. Once copied it belongs to the user: nothing
//! here updates, replaces or removes a file in `<home>/schema/`.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::packs::{check_candidate, Pack};
use super::PackInfo;
use crate::error::{conflict, not_found};

#[derive(Debug, Clone, Copy)]
pub struct Preset {
    /// Also the pack's name, and its file name without `.toml`.
    pub name: &'static str,
    pub text: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset { name: "receipt", text: include_str!("../../../../examples/schema/receipt.toml") },
    Preset { name: "ticket", text: include_str!("../../../../examples/schema/ticket.toml") },
    Preset { name: "book", text: include_str!("../../../../examples/schema/book.toml") },
    Preset { name: "specialist-tests", text: include_str!("../../../../examples/schema/specialist-tests.toml") },
];

impl Preset {
    pub fn pack(&self) -> Result<Pack> {
        Pack::parse(&format!("{}.toml", self.name), self.text.as_bytes())
    }
}

pub fn find(name: &str) -> Result<&'static Preset> {
    PRESETS.iter().find(|p| p.name == name).ok_or_else(|| {
        let names: Vec<&str> = PRESETS.iter().map(|p| p.name).collect();
        not_found(format!("no preset named '{name}' (there are: {})", names.join(", ")))
    })
}

/// Copies a preset to `<dir>/<name>.toml`, after checking that it loads
/// next to the packs already there. A file that exists is left as it is.
pub fn install(dir: &Path, name: &str) -> Result<(PathBuf, PackInfo)> {
    let preset = find(name)?;
    let path = dir.join(format!("{name}.toml"));
    let exists = || conflict(format!("{} already exists and was not changed; edit it, or move it away to start over", path.display()));
    if path.symlink_metadata().is_ok() {
        return Err(exists());
    }
    let info = check_candidate(dir, preset.text)?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(exists()),
        Err(e) => return Err(e).with_context(|| format!("writing {}", path.display())),
    };
    if let Err(e) = file.write_all(preset.text.as_bytes()).and_then(|()| file.sync_all()) {
        // Half a pack would stop every later command.
        let _ = fs::remove_file(&path);
        return Err(e).with_context(|| format!("writing {}", path.display()));
    }
    Ok((path, info))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{user_error, UserError};
    use crate::labs::Dictionary;

    #[test]
    fn the_presets_are_the_packs_in_examples_and_load_together() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/schema");
        let mut files: Vec<String> = fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        files.sort();
        let mut names: Vec<String> = PRESETS.iter().map(|p| format!("{}.toml", p.name)).collect();
        names.sort();
        assert_eq!(files, names);

        let d = Dictionary::load(&dir).unwrap();
        let packs: Vec<_> = d.all_packs().iter().map(|p| (p.name.as_str(), p.version.as_str(), p.analytes, p.collections)).collect();
        assert_eq!(packs, [("book", "1.0.0", 0, 1), ("receipt", "1.0.0", 0, 1), ("specialist-tests", "1.0.0", 9, 0), ("ticket", "1.0.0", 0, 1)]);
        let kinds: Vec<_> = d
            .collections()
            .iter()
            .map(|c| (c.id.as_str(), c.category.as_str(), c.key.join("+"), c.time.as_deref().unwrap(), c.title.as_str(), c.fields.len()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("book", "culture", "title+author".to_string(), "finished_on", "title", 12),
                ("receipt", "finance", "merchant+paid_at+total".to_string(), "paid_at", "merchant", 8),
                ("ticket", "travel", "kind+name+starts_at".to_string(), "starts_at", "name", 12),
            ]
        );
        assert_eq!(d.collection("ticket").unwrap().field("kind").unwrap().choices, ["train", "flight", "event"]);
        for p in PRESETS {
            assert_eq!(p.pack().unwrap().info.name, p.name);
        }
    }

    #[test]
    fn installing_writes_once_and_never_over_a_file() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("schema");
        let (path, info) = install(&dir, "book").unwrap();
        assert_eq!((path.clone(), info.name.as_str(), info.collections), (dir.join("book.toml"), "book", 1));
        assert_eq!(fs::read_to_string(&path).unwrap(), find("book").unwrap().text);

        fs::write(&path, "# mine\nname = \"book\"\nversion = \"2\"\n").unwrap();
        let e = install(&dir, "book").unwrap_err();
        assert!(matches!(user_error(&e), Some(UserError::Conflict(_))), "{e:#}");
        assert!(e.to_string().contains("book.toml already exists and was not changed"), "{e}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "# mine\nname = \"book\"\nversion = \"2\"\n");

        // A pack of the user's that already defines the collection.
        let mine = find("receipt").unwrap().text.replace("name = \"receipt\" ", "name = \"my-receipts\" ");
        fs::write(dir.join("mine.toml"), mine).unwrap();
        let e = install(&dir, "receipt").unwrap_err();
        assert!(e.to_string().contains("the collection 'receipt' is already defined by pack"), "{e}");
        assert!(!dir.join("receipt.toml").exists());

        let e = install(&dir, "../book").unwrap_err();
        assert_eq!(e.to_string(), "no preset named '../book' (there are: receipt, ticket, book, specialist-tests)");
        assert!(matches!(user_error(&e), Some(UserError::NotFound(_))));
    }
}
