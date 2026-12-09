//! The companions Claude opened, on disk: one folder per name with the session it holds, the Claude Code session it belongs to,
//! and the marks that say which news Claude has already been given. A mark is a file created with `create_new`, so that the
//! server and a `mango-mcp wait` running beside it never deliver the same thing twice.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Who a companion belongs to: one running `mango-mcp` (Claude Code starts one for each of its sessions), by an id of its own,
/// and the process it is, so that a companion whose owner is gone can be told from one whose owner is only quiet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    pub client: String,
    pub pid: u32,
    /// When the process started (`engine::loan::running_since`): the number alone is reused by Windows.
    pub started: u64,
}

impl Owner {
    pub fn this_process() -> Result<Owner> {
        let pid = std::process::id();
        let started = engine::loan::running_since(pid).context("cannot read when this process started")?;
        Ok(Owner { client: mango_common::random_hex(8), pid, started })
    }

    pub fn alive(&self) -> bool {
        engine::loan::running_since(self.pid) == Some(self.started)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Companion {
    pub name: String,
    pub folder: PathBuf,
    pub session: String,
    pub owner: Owner,
}

pub struct Registry {
    root: PathBuf,
}

/// A name is a file name: lowercase letters, digits, `-` and `_`, starting with a letter or a digit.
pub fn check_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 32
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !valid {
        bail!("a name has 1 to 32 characters: lowercase letters, digits, '-' and '_', starting with a letter or a digit");
    }
    Ok(())
}

/// The file whole or not at all: whoever reads it beside the writer never sees half of it.
fn write_whole(file: &Path, text: &str) -> Result<()> {
    let part = file.with_extension(format!("{}.part", std::process::id()));
    std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, file)).with_context(|| format!("cannot save {}", file.display()))
}

impl Registry {
    pub fn new(data: &Path) -> Self {
        Registry { root: data.join("companions") }
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub fn add(&self, companion: &Companion) -> Result<()> {
        check_name(&companion.name)?;
        let folder = self.folder(&companion.name);
        std::fs::create_dir_all(&self.root)?;
        match std::fs::create_dir(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists && !folder.join("companion.json").exists() => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => bail!("a companion called {} is already open", companion.name),
            Err(e) => return Err(e).with_context(|| format!("cannot create {}", folder.display())),
        }
        std::fs::create_dir_all(folder.join("marks"))?;
        write_whole(&folder.join("companion.json"), &serde_json::to_string_pretty(companion)?)
    }

    /// Whether the companion has a record, readable or not.
    pub fn stored(&self, name: &str) -> bool {
        check_name(name).is_ok() && self.folder(name).join("companion.json").exists()
    }

    pub fn get(&self, name: &str) -> Result<Companion> {
        check_name(name)?;
        let file = self.folder(name).join("companion.json");
        let text = std::fs::read_to_string(&file).map_err(|e| match e.kind() {
            ErrorKind::NotFound => anyhow::anyhow!("there is no companion called {name}: mango_list shows the open ones"),
            _ => anyhow::anyhow!("cannot read {}: {e}", file.display()),
        })?;
        serde_json::from_str(&text).with_context(|| format!("{} is damaged: mango_stop {name} removes it", file.display()))
    }

    /// Every companion on disk, whoever's. A folder without its `companion.json` is not one; a file that cannot be read is an error.
    pub fn list(&self) -> Result<Vec<Companion>> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", self.root.display())),
        };
        let mut companions = Vec::new();
        for entry in entries {
            let entry = entry.with_context(|| format!("cannot read {}", self.root.display()))?;
            if !entry.path().join("companion.json").exists() {
                continue;
            }
            companions.push(self.get(entry.file_name().to_str().context("a companion's name is not text")?)?);
        }
        companions.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(companions)
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        check_name(name)?;
        std::fs::remove_dir_all(self.folder(name)).with_context(|| format!("cannot remove the companion {name}"))
    }

    /// Takes the companions whose owner is gone (`alive` says it is not) for `to`, and returns their names. Their marks stay: what
    /// was delivered is not delivered again, what was not is delivered to the new owner.
    pub fn adopt(&self, to: &Owner, alive: impl Fn(&Owner) -> bool) -> Result<Vec<String>> {
        let mut taken = Vec::new();
        for mut companion in self.list()? {
            if companion.owner.client == to.client || alive(&companion.owner) {
                continue;
            }
            companion.owner = to.clone();
            write_whole(&self.folder(&companion.name).join("companion.json"), &serde_json::to_string_pretty(&companion)?)?;
            taken.push(companion.name);
        }
        Ok(taken)
    }

    /// Takes the mark `key` of a companion. True: it was free and now is ours; false: someone took it before.
    pub fn claim(&self, name: &str, key: &str) -> Result<bool> {
        let marks = self.folder(name).join("marks");
        match std::fs::OpenOptions::new().write(true).create_new(true).open(marks.join(key)) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e).with_context(|| format!("cannot write the mark {key} of {name}")),
        }
    }

    /// Gives a mark back: what it stood for did not happen after all.
    pub fn release(&self, name: &str, key: &str) -> Result<()> {
        std::fs::remove_file(self.folder(name).join("marks").join(key)).with_context(|| format!("cannot give back the mark {key} of {name}"))
    }

    pub fn marked(&self, name: &str, key: &str) -> bool {
        self.folder(name).join("marks").join(key).exists()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(client: &str) -> Owner {
        Owner { client: client.into(), pid: std::process::id(), started: engine::loan::running_since(std::process::id()).unwrap() }
    }

    fn companion(name: &str) -> Companion {
        Companion { name: name.into(), folder: PathBuf::from("C:\\work"), session: "ses_1".into(), owner: owner("me") }
    }

    #[test]
    fn names_are_file_names() {
        for good in ["a", "web-2", "dev_1", "0x"] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in ["", "-a", "A", "a b", "a/b", "..", "a.b", &"x".repeat(33)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_companion_is_kept_listed_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path());
        assert!(registry.list().unwrap().is_empty());
        registry.add(&companion("b")).unwrap();
        registry.add(&companion("a")).unwrap();
        assert_eq!(registry.list().unwrap().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(registry.get("a").unwrap(), companion("a"));
        assert!(registry.add(&companion("a")).unwrap_err().to_string().contains("already open"));
        registry.remove("a").unwrap();
        assert!(registry.get("a").unwrap_err().to_string().contains("no companion called a"));
        registry.add(&companion("a")).unwrap();
    }

    #[test]
    fn a_mark_is_taken_once_and_can_be_given_back() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path());
        registry.add(&companion("a")).unwrap();
        assert!(!registry.marked("a", "report-1.taken"));
        assert!(registry.claim("a", "report-1.taken").unwrap());
        assert!(!registry.claim("a", "report-1.taken").unwrap());
        assert!(registry.marked("a", "report-1.taken"));
        assert!(registry.claim("a", "report-1.pushed").unwrap());
        registry.release("a", "report-1.taken").unwrap();
        assert!(registry.claim("a", "report-1.taken").unwrap());
    }

    #[test]
    fn a_damaged_file_is_told_and_not_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path());
        registry.add(&companion("a")).unwrap();
        registry.add(&companion("b")).unwrap();
        std::fs::write(dir.path().join("companions").join("b").join("companion.json"), "{ \"name\": ").unwrap();
        let listed = registry.list().unwrap_err().to_string();
        assert!(listed.contains("is damaged") && listed.contains("mango_stop b"), "{listed}");
        // a folder that is not a companion is not an error
        std::fs::create_dir(dir.path().join("companions").join("leftover")).unwrap();
        registry.remove("b").unwrap();
        assert_eq!(registry.list().unwrap().len(), 1);
        registry.add(&companion("leftover")).unwrap();
    }

    #[test]
    fn the_companions_of_an_owner_that_is_gone_go_to_the_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path());
        for (name, client) in [("mine", "me"), ("gone", "old"), ("busy", "other")] {
            registry.add(&Companion { owner: owner(client), ..companion(name) }).unwrap();
        }
        registry.claim("gone", "report-1.taken").unwrap();
        let taken = registry.adopt(&owner("me"), |o| o.client == "other").unwrap();
        assert_eq!(taken, ["gone"]);
        let owners: Vec<_> = registry.list().unwrap().iter().map(|c| (c.name.clone(), c.owner.client.clone())).collect();
        assert_eq!(owners, [("busy".into(), "other".into()), ("gone".into(), "me".into()), ("mine".into(), "me".into())]);
        assert!(registry.marked("gone", "report-1.taken"), "what was given stays given");
    }

    #[test]
    fn an_owner_is_alive_by_its_number_and_its_start_together() {
        let me = owner("me");
        assert!(me.alive());
        assert!(!Owner { started: me.started + 1, ..me.clone() }.alive(), "the same number started at another moment is another process");
        use std::os::windows::process::CommandExt;
        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0000_0008)
            .spawn()
            .unwrap();
        let other = Owner { client: "x".into(), pid: child.id(), started: engine::loan::running_since(child.id()).unwrap() };
        assert!(other.alive());
        child.kill().unwrap();
        let _ = child.wait();
        assert!(!other.alive());
    }
}
