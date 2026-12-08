//! Manual diagram positions, stored per repository in the application data
//! folder (never inside the repository). They are preferred positions: the
//! diagram applies what still fits and reports the rest.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

use crate::error::{AppError, AppResult};
use crate::settings::write_atomic;

pub const ARRANGEMENT_VERSION: u32 = 1;
/// Most positions kept for one repository.
pub const MAX_POSITIONS: usize = 20_000;
/// Longest component or group identifier accepted, in bytes.
pub const MAX_ID_BYTES: usize = 4096;
/// Largest offset accepted, in diagram units.
pub const MAX_OFFSET: f64 = 1.0e6;

/// Where the user placed a component, relative to the top-left corner of
/// the group frame it is drawn in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SavedPosition {
    /// The group the offset is relative to; none for the diagram itself.
    #[ts(optional = nullable)]
    pub frame: Option<String>,
    pub dx: f64,
    pub dy: f64,
}

/// Saved positions by stable component identity.
pub type Positions = BTreeMap<String, SavedPosition>;

#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    version: u32,
    /// The repository the file belongs to, checked on load.
    repository: String,
    positions: Positions,
}

/// The repository's file: a digest of its path, so names are safe and fixed
/// in length.
pub fn arrangement_path(data_dir: &Path, repository: &Path) -> PathBuf {
    let digest = Sha256::digest(repository.to_string_lossy().as_bytes());
    let name: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    data_dir.join("layouts").join(format!("{name}.json"))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_BYTES
}

fn valid(id: &str, position: &SavedPosition) -> bool {
    valid_id(id)
        && position.frame.as_deref().is_none_or(valid_id)
        && [position.dx, position.dy]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= MAX_OFFSET)
}

/// Rejects positions the diagram could not use.
pub fn validate(positions: &Positions) -> AppResult<()> {
    if positions.len() > MAX_POSITIONS {
        return Err(AppError::invalid_argument(format!(
            "At most {MAX_POSITIONS} positions can be saved for a repository."
        )));
    }
    if positions.iter().any(|(id, p)| !valid(id, p)) {
        return Err(AppError::invalid_argument("A saved position is not valid."));
    }
    Ok(())
}

/// Loads the repository's positions. A missing, unreadable or foreign file
/// gives none; invalid entries are dropped.
pub fn load(data_dir: &Path, repository: &Path) -> Positions {
    let Ok(bytes) = std::fs::read(arrangement_path(data_dir, repository)) else {
        return Positions::new();
    };
    match serde_json::from_slice::<Stored>(&bytes) {
        Ok(stored)
            if stored.version <= ARRANGEMENT_VERSION
                && stored.repository == repository.to_string_lossy() =>
        {
            stored
                .positions
                .into_iter()
                .filter(|(id, p)| valid(id, p))
                .take(MAX_POSITIONS)
                .collect()
        }
        _ => Positions::new(),
    }
}

/// Replaces the repository's positions; none removes the file.
pub fn save(data_dir: &Path, repository: &Path, positions: &Positions) -> AppResult<()> {
    validate(positions)?;
    let path = arrangement_path(data_dir, repository);
    if positions.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(AppError::io("Removing saved positions", &error))
            }
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| AppError::io("Creating the layouts folder", &e))?;
    }
    let stored = Stored {
        version: ARRANGEMENT_VERSION,
        repository: repository.to_string_lossy().into_owned(),
        positions: positions.clone(),
    };
    let bytes = serde_json::to_vec(&stored)
        .map_err(|_| AppError::internal("Saved positions could not be serialized."))?;
    write_atomic(&path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(frame: Option<&str>, dx: f64, dy: f64) -> SavedPosition {
        SavedPosition {
            frame: frame.map(str::to_owned),
            dx,
            dy,
        }
    }

    #[test]
    fn saves_loads_and_removes_positions_per_repository() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Path::new("/work/repo");
        let other = Path::new("/work/other");
        assert!(load(dir.path(), repo).is_empty());
        let mut positions = Positions::new();
        positions.insert("src/a.rs#struct:A".into(), at(Some("dir:src"), 40.0, 60.5));
        positions.insert("b.py#class:B".into(), at(None, 24.0, 24.0));
        save(dir.path(), repo, &positions).unwrap();
        assert_eq!(load(dir.path(), repo), positions);
        assert!(load(dir.path(), other).is_empty());
        let file = arrangement_path(dir.path(), repo);
        assert!(file.starts_with(dir.path().join("layouts")));
        assert_ne!(file, arrangement_path(dir.path(), other));
        save(dir.path(), repo, &Positions::new()).unwrap();
        assert!(!file.exists());
        // Removing what is already gone is fine.
        save(dir.path(), repo, &Positions::new()).unwrap();
    }

    #[test]
    fn rejects_invalid_positions() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Path::new("/work/repo");
        for bad in [
            at(None, f64::NAN, 0.0),
            at(None, 0.0, f64::INFINITY),
            at(None, MAX_OFFSET * 2.0, 0.0),
            at(Some(""), 0.0, 0.0),
        ] {
            let positions = Positions::from([("a".to_owned(), bad)]);
            assert!(save(dir.path(), repo, &positions).is_err());
        }
        let empty_id = Positions::from([(String::new(), at(None, 0.0, 0.0))]);
        assert!(save(dir.path(), repo, &empty_id).is_err());
        let long_id = Positions::from([("x".repeat(MAX_ID_BYTES + 1), at(None, 0.0, 0.0))]);
        assert!(save(dir.path(), repo, &long_id).is_err());
        let many: Positions = (0..=MAX_POSITIONS)
            .map(|i| (format!("n{i}"), at(None, 0.0, 0.0)))
            .collect();
        assert!(save(dir.path(), repo, &many).is_err());
        assert!(!arrangement_path(dir.path(), repo).exists());
    }

    #[test]
    fn ignores_damaged_or_foreign_files_and_drops_invalid_entries() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Path::new("/work/repo");
        let file = arrangement_path(dir.path(), repo);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"{not json").unwrap();
        assert!(load(dir.path(), repo).is_empty());
        let foreign =
            r#"{"version":1,"repository":"/elsewhere","positions":{"a":{"dx":1,"dy":2}}}"#;
        std::fs::write(&file, foreign).unwrap();
        assert!(load(dir.path(), repo).is_empty());
        let newer = r#"{"version":99,"repository":"/work/repo","positions":{"a":{"dx":1,"dy":2}}}"#;
        std::fs::write(&file, newer).unwrap();
        assert!(load(dir.path(), repo).is_empty());
        let mixed = r#"{"version":1,"repository":"/work/repo","positions":{"a":{"dx":1,"dy":2},"b":{"dx":1e300,"dy":0},"":{"dx":0,"dy":0}}}"#;
        std::fs::write(&file, mixed).unwrap();
        assert_eq!(
            load(dir.path(), repo),
            Positions::from([("a".to_owned(), at(None, 1.0, 2.0))])
        );
    }
}
