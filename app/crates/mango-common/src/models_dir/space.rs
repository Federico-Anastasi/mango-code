//! What the models really take, by drive. The models folder may hold links to files kept on other drives (a model too
//! large for the system drive), and the user may have moved a model's files elsewhere: the size of the folder alone says
//! nothing true about either.

use super::is_link;
use crate::{model_files, tr, user_error, Paths};
use anyhow::Result;
use serde::Serialize;
use std::path::{Component, Path, Prefix};

/// The bytes the models have on one drive: «C:», or the share («\\server\share») of a network folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Drive {
    pub drive: String,
    pub bytes: u64,
}

/// The drive of a path as the user names it. A path that names none is a folder of another kind of system: it names itself.
pub fn drive_of(path: &Path) -> String {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => format!("{}:", (letter as char).to_ascii_uppercase()),
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                format!("\\\\{}\\{}", server.to_string_lossy(), share.to_string_lossy())
            }
            _ => prefix.as_os_str().to_string_lossy().into_owned(),
        },
        _ => path.display().to_string(),
    }
}

/// Where the file a link leads to is, as the link names it: a mapped network drive keeps its letter there, which
/// `canonicalize` would turn into the share's name.
fn named_target(link: &Path) -> Option<std::path::PathBuf> {
    let target = std::fs::read_link(link).ok()?;
    Some(if target.is_absolute() { target } else { link.parent()?.join(target) })
}

/// The bytes of the real files of the models, the largest drive first: the files in the models folder, the files a link
/// in it leads to (counted where the file is, once however many links lead to it), and the files of Mango Code's own
/// models that the user moved out of it. A link to a folder is not followed (it may be another program's, or lead back);
/// a link that leads nowhere holds nothing.
pub fn used(paths: &Paths) -> Result<Vec<Drive>> {
    let mut drives: Vec<Drive> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // `named`: the file as the user would name it, for its drive; `real`: where it really is, so that a file is counted once
    let mut add = |named: &Path, real: &Path, bytes: u64| {
        if !seen.insert(real.to_string_lossy().to_lowercase()) {
            return;
        }
        let drive = drive_of(named);
        match drives.iter_mut().find(|d| d.drive == drive) {
            Some(found) => found.bytes += bytes,
            None => drives.push(Drive { drive, bytes }),
        }
    };
    walk(&paths.models, &mut add).map_err(|e| {
        user_error(&tr!("Non riesco a leggere la cartella dei modelli.", "I can't read the models folder."), format!("{}: {e}", paths.models.display()))
    })?;
    for place in model_files::read(&paths.data)?.values().filter(|p| p.own) {
        let Ok(real) = std::fs::canonicalize(&place.at) else { continue };
        if std::fs::metadata(&real).is_ok_and(|m| m.is_file()) {
            add(&place.at, &real, std::fs::metadata(&real).map_or(0, |m| m.len()));
        }
    }
    drives.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    Ok(drives)
}

fn walk(dir: &Path, add: &mut impl FnMut(&Path, &Path, u64)) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        match entry.metadata() {
            Ok(m) if is_link(&m) => {
                // the file a link leads to; a link to a folder, or to nothing, adds nothing
                let real = std::fs::canonicalize(&path).ok();
                let target = real.as_deref().and_then(|real| std::fs::metadata(real).ok()).filter(|t| t.is_file());
                if let (Some(real), Some(target)) = (real, target) {
                    add(&named_target(&path).unwrap_or_else(|| real.clone()), &real, target.len());
                }
            }
            Ok(m) if m.is_dir() => walk(&path, add)?,
            Ok(m) => add(&path, &std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone()), m.len()),
            // A file that goes away while we count (a download that ends) is not there.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(root: &Path) -> Paths {
        Paths { dist: root.join("dist"), engines: root.join("engines"), models: root.join("models"), opencode: root.join("opencode"), data: root.join("data") }
    }

    fn sized(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn a_path_names_its_drive() {
        assert_eq!(drive_of(Path::new(r"d:\models\a.gguf")), "D:");
        assert_eq!(drive_of(Path::new(r"\\?\C:\models\a.gguf")), "C:");
        assert_eq!(drive_of(Path::new(r"\\nas\share\models")), r"\\nas\share");
    }

    #[test]
    fn the_files_a_link_leads_to_count_where_they_are() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let p = paths(root.path());
        sized(&p.models.join("owner").join("small.gguf"), 1000);
        sized(&outside.path().join("big.gguf"), 5000);
        std::os::windows::fs::symlink_file(outside.path().join("big.gguf"), p.models.join("owner").join("big.gguf")).unwrap();
        let used = used(&p).unwrap();
        assert_eq!(used.iter().map(|d| d.bytes).sum::<u64>(), 6000, "the link counts as the file it leads to, not as nothing");
    }

    #[test]
    fn a_file_is_counted_once_however_many_links_lead_to_it() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let p = paths(root.path());
        sized(&outside.path().join("big.gguf"), 5000);
        std::fs::create_dir_all(&p.models).unwrap();
        for name in ["one.gguf", "two.gguf"] {
            std::os::windows::fs::symlink_file(outside.path().join("big.gguf"), p.models.join(name)).unwrap();
        }
        // a link to a file that is in the folder itself is that file
        sized(&p.models.join("inside.gguf"), 70);
        std::os::windows::fs::symlink_file(p.models.join("inside.gguf"), p.models.join("alias.gguf")).unwrap();
        assert_eq!(used(&p).unwrap().iter().map(|d| d.bytes).sum::<u64>(), 5070);
    }

    #[test]
    fn a_link_is_told_by_the_drive_it_names() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("elsewhere").join("big.gguf");
        sized(&target, 10);
        let link = root.path().join("big.gguf");
        std::os::windows::fs::symlink_file(&target, &link).unwrap();
        assert_eq!(named_target(&link).unwrap(), target);
        assert_eq!(drive_of(&named_target(&link).unwrap()), drive_of(root.path()));
        assert!(named_target(&target).is_none(), "a file that is not a link names nothing");
    }

    #[test]
    fn a_link_to_a_folder_or_to_nothing_adds_nothing() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let p = paths(root.path());
        sized(&p.models.join("a.gguf"), 300);
        sized(&outside.path().join("other").join("x.gguf"), 9000);
        std::os::windows::fs::symlink_dir(outside.path().join("other"), p.models.join("folder")).unwrap();
        std::os::windows::fs::symlink_file(outside.path().join("gone.gguf"), p.models.join("gone.gguf")).unwrap();
        assert_eq!(used(&p).unwrap().iter().map(|d| d.bytes).sum::<u64>(), 300);
    }

    #[test]
    fn the_files_the_user_moved_out_of_the_folder_count_once() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let p = paths(root.path());
        sized(&p.models.join("a.gguf"), 100);
        sized(&elsewhere.path().join("moved.gguf"), 4000);
        sized(&p.models.join("inside.gguf"), 20);
        model_files::update(&p.data, |places| {
            places.insert("owner/moved.gguf".into(), model_files::Place { at: elsewhere.path().join("moved.gguf"), own: true });
            places.insert("owner/inside.gguf".into(), model_files::Place { at: p.models.join("inside.gguf"), own: true });
            places.insert("owner/theirs.gguf".into(), model_files::Place { at: elsewhere.path().join("moved.gguf"), own: false });
        })
        .unwrap();
        assert_eq!(used(&p).unwrap().iter().map(|d| d.bytes).sum::<u64>(), 100 + 4000 + 20);
    }
}
