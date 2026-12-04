use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{PrismError, Result};

/// A strictly validated, normalized POSIX-style relative path safe for root-jailed
/// local filesystems and S3 object keys.
///
/// Guarantees:
/// - No leading or trailing slashes (except empty root `""`)
/// - No `..` or `.` segments
/// - No backslashes, NUL bytes, or Windows drive prefixes (`C:`)
/// - No consecutive slashes (`//`)
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelPath(String);

impl RelPath {
    pub fn root() -> Self {
        Self(String::new())
    }

    pub fn parse(input: impl AsRef<str>) -> Result<Self> {
        let raw = input.as_ref();
        if raw.contains('\0') {
            return Err(PrismError::InvalidPath("path contains NUL byte".into()));
        }
        if raw.contains('\\') {
            return Err(PrismError::InvalidPath("path contains backslash".into()));
        }
        if raw.starts_with('/') {
            return Err(PrismError::InvalidPath(
                "relative path must not start with '/'".into(),
            ));
        }

        let trimmed = raw.trim_end_matches('/');
        if trimmed.is_empty() {
            return Ok(Self(String::new()));
        }

        let mut segments = Vec::new();
        for seg in trimmed.split('/') {
            if seg.is_empty() {
                return Err(PrismError::InvalidPath(
                    "path contains empty segment ('//')".into(),
                ));
            }
            if seg == "." || seg == ".." {
                return Err(PrismError::InvalidPath(
                    "path traversal segment ('.' or '..') is forbidden".into(),
                ));
            }
            // Block Windows drive letters like "C:" or colon-prefixed UNC segments
            if segments.is_empty() && seg.len() >= 2 && seg.as_bytes()[1] == b':' {
                return Err(PrismError::InvalidPath(
                    "drive prefix is forbidden in relative path".into(),
                ));
            }
            segments.push(seg);
        }

        Ok(Self(segments.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn file_name(&self) -> Option<&str> {
        if self.0.is_empty() {
            None
        } else {
            self.0.rsplit('/').next()
        }
    }

    pub fn extension(&self) -> Option<&str> {
        let name = self.file_name()?;
        let (_, ext) = name.rsplit_once('.')?;
        if ext.is_empty() {
            None
        } else {
            Some(ext)
        }
    }

    pub fn parent(&self) -> Option<Self> {
        if self.0.is_empty() {
            return None;
        }
        match self.0.rsplit_once('/') {
            Some((parent, _)) => Some(Self(parent.to_string())),
            None => Some(Self::root()),
        }
    }

    pub fn join(&self, child: &RelPath) -> Self {
        if self.0.is_empty() {
            child.clone()
        } else if child.0.is_empty() {
            self.clone()
        } else {
            Self(format!("{}/{}", self.0, child.0))
        }
    }

    pub fn to_path_buf(&self, root: &Path) -> PathBuf {
        if self.0.is_empty() {
            root.to_path_buf()
        } else {
            let mut pb = root.to_path_buf();
            for seg in self.0.split('/') {
                pb.push(seg);
            }
            pb
        }
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for RelPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for RelPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        RelPath::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::RelPath;

    #[test]
    fn accepts_valid_paths() {
        assert_eq!(RelPath::parse("").unwrap().as_str(), "");
        assert_eq!(
            RelPath::parse("movies/Inception (2010)/Inception.mkv")
                .unwrap()
                .as_str(),
            "movies/Inception (2010)/Inception.mkv"
        );
        assert_eq!(
            RelPath::parse("movies/Inception/").unwrap().as_str(),
            "movies/Inception"
        );
        assert_eq!(RelPath::parse("a/b.mkv").unwrap().extension(), Some("mkv"));
        assert_eq!(
            RelPath::parse("a/b.mkv")
                .unwrap()
                .parent()
                .unwrap()
                .as_str(),
            "a"
        );
    }

    #[test]
    fn rejects_traversal_and_unsafe_paths() {
        for bad in [
            "/etc/passwd",
            "../secret",
            "movies/../../etc/passwd",
            "movies/./foo.mkv",
            "movies//foo.mkv",
            "movies\\foo.mkv",
            "C:/Windows/System32",
            "foo\0bar.mkv",
        ] {
            assert!(RelPath::parse(bad).is_err(), "expected error for {bad:?}");
        }
    }
}
