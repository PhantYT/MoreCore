use std::fmt;
use std::sync::Arc;

/// A namespaced identifier (`namespace:path`), e.g. `minecraft:stone`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Identifier {
    full: Arc<str>,
    colon: usize,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum IdentifierError {
    #[error("identifier is empty")]
    Empty,
    #[error("invalid character {0:?} in identifier namespace")]
    BadNamespaceChar(char),
    #[error("invalid character {0:?} in identifier path")]
    BadPathChar(char),
    #[error("identifier is longer than 32767 bytes")]
    TooLong,
}

fn valid_namespace_char(c: char) -> bool {
    matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '.')
}

fn valid_path_char(c: char) -> bool {
    valid_namespace_char(c) || c == '/'
}

impl Identifier {
    pub const DEFAULT_NAMESPACE: &'static str = "minecraft";

    /// Parses `namespace:path` or `path` (namespace defaults to `minecraft`).
    pub fn parse(s: &str) -> Result<Self, IdentifierError> {
        if s.is_empty() {
            return Err(IdentifierError::Empty);
        }
        if s.len() > 32767 {
            return Err(IdentifierError::TooLong);
        }
        let (ns, path) = match s.split_once(':') {
            Some((ns, path)) => (
                if ns.is_empty() {
                    Self::DEFAULT_NAMESPACE
                } else {
                    ns
                },
                path,
            ),
            None => (Self::DEFAULT_NAMESPACE, s),
        };
        if let Some(c) = ns.chars().find(|c| !valid_namespace_char(*c)) {
            return Err(IdentifierError::BadNamespaceChar(c));
        }
        if let Some(c) = path.chars().find(|c| !valid_path_char(*c)) {
            return Err(IdentifierError::BadPathChar(c));
        }
        Ok(Self::new_unchecked(ns, path))
    }

    /// Creates `minecraft:<path>` without validation (for trusted, generated names).
    pub fn vanilla(path: &str) -> Self {
        Self::new_unchecked(Self::DEFAULT_NAMESPACE, path)
    }

    fn new_unchecked(ns: &str, path: &str) -> Self {
        let mut full = String::with_capacity(ns.len() + 1 + path.len());
        full.push_str(ns);
        full.push(':');
        full.push_str(path);
        Self {
            colon: ns.len(),
            full: full.into(),
        }
    }

    pub fn namespace(&self) -> &str {
        &self.full[..self.colon]
    }

    pub fn path(&self) -> &str {
        &self.full[self.colon + 1..]
    }

    pub fn as_str(&self) -> &str {
        &self.full
    }

    pub fn is_vanilla(&self) -> bool {
        self.namespace() == Self::DEFAULT_NAMESPACE
    }
}

impl fmt::Display for Identifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.full)
    }
}

impl fmt::Debug for Identifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identifier({})", self.full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_identifiers() {
        let id = Identifier::parse("stone").unwrap();
        assert_eq!(id.as_str(), "minecraft:stone");
        let id = Identifier::parse("velocity:player_info").unwrap();
        assert_eq!(id.namespace(), "velocity");
        assert_eq!(id.path(), "player_info");
        assert_eq!(
            Identifier::parse("Bad:x"),
            Err(IdentifierError::BadNamespaceChar('B'))
        );
        assert!(Identifier::parse("").is_err());
        assert_eq!(Identifier::parse(":a/b").unwrap().as_str(), "minecraft:a/b");
    }
}
