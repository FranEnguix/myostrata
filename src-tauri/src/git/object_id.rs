//! Git object identifiers for SHA-1 and SHA-256 repositories.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use ts_rs::TS;

/// Hash algorithm used by a repository (`extensions.objectFormat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ObjectFormat {
    Sha1,
    Sha256,
}

impl ObjectFormat {
    pub fn hex_len(self) -> usize {
        match self {
            Self::Sha1 => 40,
            Self::Sha256 => 64,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "sha1" => Some(Self::Sha1),
            "sha256" => Some(Self::Sha256),
            _ => None,
        }
    }

    /// Object ID of the empty tree in this format.
    pub fn empty_tree(self) -> ObjectId {
        let hex = match self {
            Self::Sha1 => "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
            Self::Sha256 => "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321",
        };
        ObjectId(hex.into())
    }
}

/// A full, lowercase hexadecimal Git object ID (40 or 64 characters).
///
/// The full ID is the identity; short forms are for display only.
/// Serialized as its hexadecimal string; deserialization validates it.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, TS)]
#[ts(export, type = "string")]
pub struct ObjectId(Box<str>);

impl ObjectId {
    /// Parses a full object ID. Abbreviated IDs are rejected on purpose so that
    /// identity never depends on ambiguous prefixes.
    pub fn parse(value: &str) -> Option<Self> {
        let valid_len = value.len() == 40 || value.len() == 64;
        let valid_chars = value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        (valid_len && valid_chars).then(|| Self(value.into()))
    }

    pub fn parse_bytes(value: &[u8]) -> Option<Self> {
        std::str::from_utf8(value).ok().and_then(Self::parse)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Short display form (not an identity).
    pub fn short(&self) -> &str {
        &self.0[..7]
    }

    /// The all-zero ID Git uses for "no object".
    pub fn is_null(&self) -> bool {
        self.0.bytes().all(|b| b == b'0')
    }

    pub fn format(&self) -> ObjectFormat {
        if self.0.len() == 64 {
            ObjectFormat::Sha256
        } else {
            ObjectFormat::Sha1
        }
    }
}

impl fmt::Debug for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ObjectId({})", self.0)
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for ObjectId {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value).ok_or_else(|| "invalid object id".to_owned())
    }
}

impl From<ObjectId> for String {
    fn from(value: ObjectId) -> Self {
        value.0.into()
    }
}

impl Serialize for ObjectId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ObjectId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_full_sha1_and_sha256() {
        assert!(ObjectId::parse("4b825dc642cb6eb9a060e54bf8d69288fbee4904").is_some());
        assert!(ObjectId::parse(
            "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321"
        )
        .is_some());
    }

    #[test]
    fn rejects_abbreviated_uppercase_and_options() {
        assert!(ObjectId::parse("4b825dc").is_none());
        assert!(ObjectId::parse("4B825DC642CB6EB9A060E54BF8D69288FBEE4904").is_none());
        assert!(ObjectId::parse("--output=/tmp/x-------------------------").is_none());
    }

    #[test]
    fn null_id_detection() {
        let id = ObjectId::parse(&"0".repeat(40)).unwrap();
        assert!(id.is_null());
        assert_eq!(id.short(), "0000000");
    }
}
