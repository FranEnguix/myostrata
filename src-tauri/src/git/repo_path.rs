//! Repository-relative paths stored losslessly as the bytes Git reports.

use std::fmt;
use std::path::{Path, PathBuf};

/// A repository-relative path using `/` separators, exactly as Git stores it.
///
/// Git paths are byte strings. They are usually UTF-8 but need not be, and they
/// may contain characters that the host OS cannot represent. The bytes are the
/// identity; [`RepoPath::display`] is a lossy rendering for the UI only.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RepoPath(Box<[u8]>);

impl RepoPath {
    /// Creates a path from Git output. Returns `None` for empty paths, absolute
    /// paths, NUL bytes or `.`/`..`/`.git` components, none of which Git emits for
    /// legitimate tracked entries.
    pub fn from_git_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.contains(&0) || bytes[0] == b'/' {
            return None;
        }
        for component in bytes.split(|&b| b == b'/') {
            if component.is_empty() || component == b"." || component == b".." {
                return None;
            }
            if component.eq_ignore_ascii_case(b".git") {
                return None;
            }
        }
        Some(Self(bytes.into()))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Whether the bytes are valid UTF-8 (and so can round-trip through IPC text).
    pub fn is_utf8(&self) -> bool {
        std::str::from_utf8(&self.0).is_ok()
    }

    /// Lossy display text. Invalid sequences become U+FFFD.
    pub fn display(&self) -> String {
        String::from_utf8_lossy(&self.0).into_owned()
    }

    /// Final path component.
    pub fn file_name(&self) -> &[u8] {
        match self.0.iter().rposition(|&b| b == b'/') {
            Some(index) => &self.0[index + 1..],
            None => &self.0,
        }
    }

    /// Parent directory (empty for top-level entries).
    pub fn parent(&self) -> &[u8] {
        match self.0.iter().rposition(|&b| b == b'/') {
            Some(index) => &self.0[..index],
            None => &[],
        }
    }

    /// Lowercase extension of the file name, if any.
    pub fn extension(&self) -> Option<String> {
        let name = self.file_name();
        let dot = name.iter().rposition(|&b| b == b'.')?;
        if dot == 0 {
            return None;
        }
        std::str::from_utf8(&name[dot + 1..])
            .ok()
            .map(|ext| ext.to_ascii_lowercase())
    }

    /// Maps the path onto a host directory, or `None` when the bytes cannot be
    /// represented as a host path (for example invalid UTF-8 on Windows, or
    /// characters Windows forbids). The caller must still validate that the
    /// result stays inside the authorized root when it touches the filesystem.
    pub fn to_host_path(&self, root: &Path) -> Option<PathBuf> {
        let text = std::str::from_utf8(&self.0).ok()?;
        let mut path = root.to_path_buf();
        for component in text.split('/') {
            if !is_representable_component(component) {
                return None;
            }
            path.push(component);
        }
        Some(path)
    }
}

/// Whether a single path component can be created on this OS without being
/// reinterpreted (drive letters, reserved names, separators, stream syntax).
fn is_representable_component(component: &str) -> bool {
    if component.is_empty() || component == "." || component == ".." {
        return false;
    }
    if cfg!(windows) {
        const FORBIDDEN: &[char] = &['<', '>', ':', '"', '\\', '|', '?', '*'];
        if component
            .chars()
            .any(|c| FORBIDDEN.contains(&c) || (c as u32) < 32)
        {
            return false;
        }
        if component.ends_with(' ') || component.ends_with('.') {
            return false;
        }
        let stem = component
            .split('.')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        const RESERVED: &[&str] = &[
            "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
            "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
        ];
        if RESERVED.contains(&stem.as_str()) {
            return false;
        }
    }
    true
}

impl fmt::Debug for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RepoPath({:?})", self.display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_git_metadata() {
        for bad in [
            &b""[..],
            b"/etc/passwd",
            b"a/../b",
            b"./a",
            b"a//b",
            b".git/config",
            b"sub/.GIT/hooks",
            b"a\0b",
        ] {
            assert!(RepoPath::from_git_bytes(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn keeps_non_utf8_bytes_losslessly() {
        let path = RepoPath::from_git_bytes(b"dir/caf\xe9.rs").unwrap();
        assert_eq!(path.as_bytes(), b"dir/caf\xe9.rs");
        assert!(!path.is_utf8());
        assert!(path.display().contains('\u{FFFD}'));
        assert!(path.to_host_path(Path::new("root")).is_none());
    }

    #[test]
    fn splits_name_parent_and_extension() {
        let path = RepoPath::from_git_bytes(b"src/lib/Main.TS").unwrap();
        assert_eq!(path.file_name(), b"Main.TS");
        assert_eq!(path.parent(), b"src/lib");
        assert_eq!(path.extension().as_deref(), Some("ts"));
        let dotfile = RepoPath::from_git_bytes(b".eslintrc").unwrap();
        assert_eq!(dotfile.extension(), None);
    }

    #[cfg(windows)]
    #[test]
    fn rejects_windows_unrepresentable_names() {
        for bad in ["con.txt", "a:b", "trailing.", "x\\y"] {
            let path = RepoPath::from_git_bytes(bad.as_bytes()).unwrap();
            assert!(path.to_host_path(Path::new("C:\\r")).is_none(), "{bad}");
        }
    }
}
