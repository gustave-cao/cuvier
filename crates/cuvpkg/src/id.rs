//! Package identifiers.
//!
//! A package id has the form `server/namespace/name` (for example
//! `gustave-cad.org/fasteners/iso4762`); the namespace may itself contain several
//! segments. A [`PackageRef`] adds an immutable semantic version: `id@1.2.0`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::Error;

/// Maximum length of a full package id.
pub const MAX_ID_LEN: usize = 200;

/// A validated package identifier `server/namespace/name`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackageId {
    server: String,
    namespace: Vec<String>,
    name: String,
}

impl PackageId {
    /// Parses and validates an id.
    pub fn parse(input: &str) -> Result<Self, Error> {
        let err = |reason: &str| Error::InvalidId {
            input: input.to_owned(),
            reason: reason.to_owned(),
        };
        if input.is_empty() {
            return Err(err("empty id"));
        }
        if input.len() > MAX_ID_LEN {
            return Err(err("id too long"));
        }
        let segments: Vec<&str> = input.split('/').collect();
        if segments.len() < 3 {
            return Err(err("expected `server/namespace/name`"));
        }
        let server = segments[0];
        if !is_valid_server(server) {
            return Err(err(
                "server must be a lowercase host name (letters, digits, `-`, `.`)",
            ));
        }
        for seg in &segments[1..] {
            if !is_valid_segment(seg) {
                return Err(err(
                    "segments must match [a-z0-9][a-z0-9._-]* (lowercase, max 64 chars)",
                ));
            }
        }
        let name = segments[segments.len() - 1].to_owned();
        let namespace = segments[1..segments.len() - 1]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        Ok(Self {
            server: server.to_owned(),
            namespace,
            name,
        })
    }

    /// Server (or authority) part, e.g. `gustave-cad.org`.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// Namespace segments between the server and the name.
    pub fn namespace(&self) -> &[String] {
        &self.namespace
    }

    /// Last segment: the package name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

fn is_valid_server(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with(['.', '-'])
        && !s.ends_with(['.', '-'])
        && !s.contains("..")
        && s
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

fn is_valid_segment(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|&b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_' || b == b'.'
        })
        && !s.contains("..")
}

impl fmt::Display for PackageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.server)?;
        for ns in &self.namespace {
            write!(f, "/{ns}")?;
        }
        write!(f, "/{}", self.name)
    }
}

impl FromStr for PackageId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for PackageId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PackageId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// A fully qualified, immutable package reference `id@version`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackageRef {
    /// Package identifier.
    pub id: PackageId,
    /// Semantic version.
    pub version: semver::Version,
}

impl PackageRef {
    /// Builds a reference from its parts.
    pub fn new(id: PackageId, version: semver::Version) -> Self {
        Self { id, version }
    }

    /// Parses `server/namespace/name@x.y.z`.
    pub fn parse(input: &str) -> Result<Self, Error> {
        let (id, version) = input.rsplit_once('@').ok_or_else(|| Error::InvalidId {
            input: input.to_owned(),
            reason: "expected `id@version`".to_owned(),
        })?;
        let id = PackageId::parse(id)?;
        let version = semver::Version::parse(version).map_err(|e| Error::InvalidId {
            input: input.to_owned(),
            reason: format!("invalid semantic version: {e}"),
        })?;
        Ok(Self { id, version })
    }
}

impl fmt::Display for PackageRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.id, self.version)
    }
}

impl FromStr for PackageRef {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_ids() {
        let id = PackageId::parse("gustave-cad.org/fasteners/iso4762").expect("valid");
        assert_eq!(id.server(), "gustave-cad.org");
        assert_eq!(id.namespace(), ["fasteners".to_owned()]);
        assert_eq!(id.name(), "iso4762");
        assert_eq!(id.to_string(), "gustave-cad.org/fasteners/iso4762");
        let nested = PackageId::parse("local/acme/motors/m-200_x").expect("valid");
        assert_eq!(nested.namespace().len(), 2);
    }

    #[test]
    fn rejects_invalid_ids() {
        for bad in [
            "",
            "a/b",
            "Server/x/y",
            "srv/x/Y",
            "srv//y",
            "srv/x/../y",
            "srv/x/.hidden",
            "-srv/x/y",
            "srv/x/y z",
        ] {
            assert!(PackageId::parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn parses_refs() {
        let r = PackageRef::parse("gustave-cad.org/fasteners/iso4762@1.2.0").expect("valid");
        assert_eq!(r.version, semver::Version::new(1, 2, 0));
        assert_eq!(r.to_string(), "gustave-cad.org/fasteners/iso4762@1.2.0");
        assert!(PackageRef::parse("gustave-cad.org/fasteners/iso4762").is_err());
        assert!(PackageRef::parse("gustave-cad.org/fasteners/iso4762@1.2").is_err());
        let pre = PackageRef::parse("a.b/c/d@2.0.0-rc.1").expect("valid");
        assert_eq!(pre.version.pre.as_str(), "rc.1");
    }
}
