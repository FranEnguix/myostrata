//! Parsing raw commit objects read through `cat-file`.
//!
//! Commit metadata (messages, names, e-mail addresses) is untrusted plain text.
//! It is decoded lossily and never interpreted as markup.

use serde::Serialize;
use ts_rs::TS;

use crate::git::ObjectId;

/// Author or committer identity with its original timezone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Signature {
    pub name: String,
    pub email: String,
    /// Seconds since the Unix epoch.
    #[ts(type = "number")]
    pub time: i64,
    /// Offset from UTC in minutes, as recorded in the commit.
    pub tz_offset_minutes: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitObject {
    pub tree: ObjectId,
    pub parents: Vec<ObjectId>,
    pub author: Option<Signature>,
    pub committer: Option<Signature>,
    pub message: String,
}

impl CommitObject {
    /// Git's subject: the first paragraph of the message joined into one line.
    pub fn subject(&self) -> String {
        self.message
            .trim_start_matches('\n')
            .split("\n\n")
            .next()
            .unwrap_or("")
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Parses a raw commit object. Returns `None` if mandatory headers are absent.
pub fn parse_commit(raw: &[u8]) -> Option<CommitObject> {
    let header_end = find_subslice(raw, b"\n\n");
    let (headers, body) = match header_end {
        Some(index) => (&raw[..index], &raw[index + 2..]),
        None => (raw, &raw[raw.len()..]),
    };

    let mut tree = None;
    let mut parents = Vec::new();
    let mut author = None;
    let mut committer = None;
    for line in headers.split(|&b| b == b'\n') {
        // Continuation lines (for example in `gpgsig`) start with a space.
        if line.first() == Some(&b' ') {
            continue;
        }
        let Some(space) = line.iter().position(|&b| b == b' ') else {
            continue;
        };
        let (key, value) = (&line[..space], &line[space + 1..]);
        match key {
            b"tree" => tree = ObjectId::parse_bytes(value),
            b"parent" => parents.push(ObjectId::parse_bytes(value)?),
            b"author" => author = parse_signature(value),
            b"committer" => committer = parse_signature(value),
            _ => {}
        }
    }

    Some(CommitObject {
        tree: tree?,
        parents,
        author,
        committer,
        message: String::from_utf8_lossy(body).into_owned(),
    })
}

/// Parses `Name <email> 1700000000 +0100`.
pub fn parse_signature(value: &[u8]) -> Option<Signature> {
    let open = value.iter().position(|&b| b == b'<')?;
    let close = value.iter().rposition(|&b| b == b'>')?;
    if close < open {
        return None;
    }
    let name = String::from_utf8_lossy(&value[..open]).trim().to_owned();
    let email = String::from_utf8_lossy(&value[open + 1..close]).into_owned();
    let rest = String::from_utf8_lossy(&value[close + 1..]);
    let mut parts = rest.split_whitespace();
    let time = parts.next()?.parse::<i64>().ok()?;
    let tz = parts.next().unwrap_or("+0000");
    Some(Signature {
        name,
        email,
        time,
        tz_offset_minutes: parse_tz(tz).unwrap_or(0),
    })
}

fn parse_tz(value: &str) -> Option<i32> {
    let (sign, digits) = match value.as_bytes().first()? {
        b'+' => (1, &value[1..]),
        b'-' => (-1, &value[1..]),
        _ => return None,
    };
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits[2..].parse().ok()?;
    Some(sign * (hours * 60 + minutes))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
    const P1: &str = "1111111111111111111111111111111111111111";
    const P2: &str = "2222222222222222222222222222222222222222";

    #[test]
    fn parses_merge_commit_with_signature_block() {
        let raw = format!(
            "tree {TREE}\nparent {P1}\nparent {P2}\nauthor Ada Lovelace <ada@example.com> 1700000000 +0130\ncommitter Bob <bob@example.com> 1700000100 -0800\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n abc\n -----END PGP SIGNATURE-----\n\nMerge branch 'x'\n\nDetails here.\n"
        );
        let commit = parse_commit(raw.as_bytes()).unwrap();
        assert_eq!(commit.tree.as_str(), TREE);
        assert_eq!(commit.parents.len(), 2);
        let author = commit.author.unwrap();
        assert_eq!(author.name, "Ada Lovelace");
        assert_eq!(author.email, "ada@example.com");
        assert_eq!(author.time, 1_700_000_000);
        assert_eq!(author.tz_offset_minutes, 90);
        assert_eq!(commit.committer.unwrap().tz_offset_minutes, -480);
        assert_eq!(commit.message, "Merge branch 'x'\n\nDetails here.\n");
    }

    #[test]
    fn subject_joins_first_paragraph() {
        let raw = format!("tree {TREE}\n\nFirst line\ncontinued\n\nBody");
        let commit = parse_commit(raw.as_bytes()).unwrap();
        assert_eq!(commit.subject(), "First line continued");
    }

    #[test]
    fn root_commit_without_message_and_bad_author() {
        let raw = format!("tree {TREE}\nauthor broken\n");
        let commit = parse_commit(raw.as_bytes()).unwrap();
        assert!(commit.parents.is_empty());
        assert!(commit.author.is_none());
        assert_eq!(commit.subject(), "");
    }

    #[test]
    fn rejects_commit_without_tree() {
        assert!(parse_commit(b"parent 1111111111111111111111111111111111111111\n\nx").is_none());
    }

    #[test]
    fn non_utf8_message_is_lossy_not_fatal() {
        let mut raw = format!("tree {TREE}\n\n").into_bytes();
        raw.extend_from_slice(b"caf\xe9");
        let commit = parse_commit(&raw).unwrap();
        assert!(commit.message.starts_with("caf"));
    }
}
