//! The samples of each pair kept as JSON, so that a run after the first takes seconds. An entry
//! is used only while the version of the cache and the name, size and modification time of both
//! files are what they were. Folders inside a repository must be ignored by git: the samples come
//! from private photographs.

use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use gtp_core::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};

use crate::points::sample::{Measured, Today};

/// Raise when what is taken from the files changes.
pub const CACHE_VERSION: u32 = 3;

/// What identifies a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileKey {
    pub name: String,
    pub size: u64,
    /// Nanoseconds since 1970.
    pub modified: u64,
}

fn io(message: &str, path: &Path, err: impl std::fmt::Display) -> AppError {
    AppError::new(ErrorCode::Io, message).with_details(format!("{}: {err}", path.display()))
}

/// The key of a file on disk.
pub fn file_key(path: &Path) -> Result<FileKey, AppError> {
    let meta = std::fs::metadata(path).map_err(|e| io("A file could not be read.", path, e))?;
    let modified = meta
        .modified()
        .map_err(|e| io("A file has no modification time.", path, e))?
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    Ok(FileKey {
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size: meta.len(),
        modified,
    })
}

/// One pair's entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub version: u32,
    pub scan: FileKey,
    pub reference: FileKey,
    pub measured: Measured,
    pub today: Today,
}

/// A folder of entries.
#[derive(Debug, Clone)]
pub struct Cache {
    folder: PathBuf,
}

impl Cache {
    /// The cache in `folder`, which must be outside any repository or ignored by it.
    pub fn open(folder: &Path) -> Result<Self, AppError> {
        check_private_folder(folder)?;
        std::fs::create_dir_all(folder)
            .map_err(|e| io("The cache folder could not be made.", folder, e))?;
        Ok(Self {
            folder: folder.to_path_buf(),
        })
    }

    fn path(&self, scan: &FileKey) -> PathBuf {
        let stem = scan.name.rsplit_once('.').map_or(&*scan.name, |(s, _)| s);
        self.folder
            .join(format!("{stem}-{:x}-{:x}.json", scan.size, scan.modified))
    }

    /// The entry of these files, when there is one that still holds.
    pub fn load(&self, scan: &FileKey, reference: &FileKey) -> Option<Entry> {
        let text = std::fs::read_to_string(self.path(scan)).ok()?;
        let entry: Entry = serde_json::from_str(&text).ok()?;
        (entry.version == CACHE_VERSION && entry.scan == *scan && entry.reference == *reference)
            .then_some(entry)
    }

    pub fn store(&self, entry: &Entry) -> Result<(), AppError> {
        let path = self.path(&entry.scan);
        let text = serde_json::to_string(entry).map_err(AppError::internal)?;
        let part = path.with_extension("part");
        std::fs::write(&part, text)
            .and_then(|()| std::fs::rename(&part, &path))
            .map_err(|e| io("A cache entry could not be written.", &path, e))
    }
}

/// `path` made absolute, with `.` and `..` resolved by their names.
fn absolute(path: &Path) -> Result<PathBuf, AppError> {
    let joined = std::env::current_dir()
        .map_err(|e| io("There is no current folder.", path, e))?
        .join(path);
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

/// Fails when `folder` lies inside a git repository that would not ignore what is written there,
/// or when git cannot say.
pub fn check_private_folder(folder: &Path) -> Result<(), AppError> {
    let folder = absolute(folder)?;
    let Some(root) = folder.ancestors().find(|a| a.join(".git").exists()) else {
        return Ok(());
    };
    let refused = |why: &str| {
        AppError::new(
            ErrorCode::InvalidInput,
            "Pictures of private photographs may only be written inside the repository where git ignores them (samples/private, .cache).",
        )
        .with_details(format!("{}: {why}", folder.display()))
    };
    let inside = folder
        .strip_prefix(root)
        .map_err(|_| refused("not under the repository"))?
        .join("probe.tif");
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "--quiet", "--"])
        .arg(&inside)
        .status()
        .map_err(|e| refused(&format!("git could not be run: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(refused("not ignored"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::sample::Cells;
    use gtp_core::testing::TempDir;

    fn entry(scan: FileKey, reference: FileKey) -> Entry {
        Entry {
            version: CACHE_VERSION,
            scan,
            reference,
            measured: Measured {
                own_base: [0.9, 0.5, 0.3],
                own_confidence: 0.8,
                score: Some(0.9),
                refined: None,
                placement: None,
                grid: Cells::default(),
            },
            today: Today {
                base: [0.9, 0.5, 0.3],
                trusted: true,
                black: [0.1; 3],
                white: [1.1; 3],
                crop: [0.0, 0.0, 1.0, 1.0],
                levels: Default::default(),
            },
        }
    }

    #[test]
    fn an_entry_is_found_until_a_file_or_the_version_changes() {
        let dir = TempDir::new("points-cache");
        let (scan, reference) = (dir.join("scan 0001.tif"), dir.join("ref.tif"));
        std::fs::write(&scan, b"scan").unwrap();
        std::fs::write(&reference, b"ref").unwrap();
        let cache = Cache::open(&dir.join("cache")).unwrap();
        let (a, b) = (file_key(&scan).unwrap(), file_key(&reference).unwrap());
        assert!(cache.load(&a, &b).is_none());
        let stored = entry(a.clone(), b.clone());
        cache.store(&stored).unwrap();
        assert_eq!(cache.load(&a, &b), Some(stored.clone()));

        // A file of another size, or another time, is another file.
        std::fs::write(&reference, b"reference").unwrap();
        let changed = file_key(&reference).unwrap();
        assert!(cache.load(&a, &changed).is_none());
        let later = FileKey {
            modified: a.modified + 1,
            ..a.clone()
        };
        assert!(cache.load(&later, &b).is_none());
        let old = Entry {
            version: CACHE_VERSION - 1,
            ..stored
        };
        cache.store(&old).unwrap();
        assert!(cache.load(&a, &b).is_none());
        assert!(file_key(&dir.join("gone.tif")).is_err());
    }

    #[test]
    fn a_folder_in_the_repository_must_be_ignored_by_it() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(check_private_folder(&root.join(".cache/r08")).is_ok());
        assert!(check_private_folder(&root.join("samples/private/r08")).is_ok());
        assert!(check_private_folder(&root.join("docs/r08")).is_err());
        assert!(check_private_folder(&root.join(".cache/../docs")).is_err());
        assert!(check_private_folder(&root).is_err());
        let outside = TempDir::new("points-outside");
        assert!(check_private_folder(&outside.join("renders")).is_ok());
    }
}
