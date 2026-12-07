//! Computing Git blob IDs for captured bytes without invoking Git.
//!
//! The ID is computed over the raw bytes, exactly as captured; no clean filter
//! or end-of-line conversion is applied. Equal IDs therefore mean byte-identical
//! content, whichever snapshot the bytes came from.

use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::git::{ObjectFormat, ObjectId};

/// Returns the blob ID Git would assign to `bytes` stored verbatim.
pub fn blob_id(format: ObjectFormat, bytes: &[u8]) -> ObjectId {
    let mut hasher = BlobHasher::new(format, bytes.len() as u64);
    hasher.update(bytes);
    hasher.finish()
}

/// Streaming blob-ID computation for content whose length is known up front.
pub enum BlobHasher {
    Sha1(Sha1),
    Sha256(Sha256),
}

impl BlobHasher {
    pub fn new(format: ObjectFormat, len: u64) -> Self {
        let header = format!("blob {len}\0");
        let mut hasher = match format {
            ObjectFormat::Sha1 => Self::Sha1(Sha1::new()),
            ObjectFormat::Sha256 => Self::Sha256(Sha256::new()),
        };
        hasher.update(header.as_bytes());
        hasher
    }

    pub fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha1(hasher) => hasher.update(bytes),
            Self::Sha256(hasher) => hasher.update(bytes),
        }
    }

    pub fn finish(self) -> ObjectId {
        let (digest, format) = match self {
            Self::Sha1(hasher) => (hasher.finalize().to_vec(), ObjectFormat::Sha1),
            Self::Sha256(hasher) => (hasher.finalize().to_vec(), ObjectFormat::Sha256),
        };
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        // A digest of the right length always forms a valid ID.
        ObjectId::parse(&hex).unwrap_or_else(|| format.empty_tree())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_git_for_known_blobs() {
        assert_eq!(
            blob_id(ObjectFormat::Sha1, b"").as_str(),
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
        );
        assert_eq!(
            blob_id(ObjectFormat::Sha1, b"a\n").as_str(),
            "78981922613b2afb6025042ff6bd878ac1994e85"
        );
        assert_eq!(
            blob_id(ObjectFormat::Sha256, b"").as_str(),
            "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813"
        );
    }

    #[test]
    fn streaming_matches_one_shot() {
        let mut hasher = BlobHasher::new(ObjectFormat::Sha1, 2);
        hasher.update(b"a");
        hasher.update(b"\n");
        assert_eq!(hasher.finish(), blob_id(ObjectFormat::Sha1, b"a\n"));
    }
}
