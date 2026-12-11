//! Bounded command tags owned by an active player session, not by playerdata.
const LIMIT: usize = 32;

#[derive(Default)]
pub(super) struct PlayerTags(Vec<String>);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    Invalid,
    Existing,
    Missing,
    Full,
}

pub(super) fn valid_tag_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= LIMIT
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

impl PlayerTags {
    pub(super) fn values(&self) -> &[String] {
        &self.0
    }

    fn find(&self, name: &str) -> Result<Result<usize, usize>, Error> {
        if !valid_tag_name(name) {
            return Err(Error::Invalid);
        }
        Ok(self.0.binary_search_by(|tag| tag.as_str().cmp(name)))
    }

    pub(super) fn add(&mut self, name: &str) -> Result<(), Error> {
        let index = self.find(name)?.err().ok_or(Error::Existing)?;
        if self.0.len() >= LIMIT {
            return Err(Error::Full);
        }
        self.0.insert(index, name.to_owned());
        Ok(())
    }

    pub(super) fn remove(&mut self, name: &str) -> Result<(), Error> {
        let index = self.find(name)?.map_err(|_| Error::Missing)?;
        self.0.remove(index);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_tags_are_sorted_bounded_and_invalid_edits_are_transactional() {
        let mut tags = PlayerTags::default();
        for bad in ["", "with spaces", "@s", "slash/mark", "рус", "§c"] {
            assert_eq!(tags.add(bad), Err(Error::Invalid));
        }
        assert_eq!(tags.add(&"a".repeat(LIMIT + 1)), Err(Error::Invalid));
        for n in (0..LIMIT).rev() {
            assert_eq!(tags.add(&format!("plain{n:02}")), Ok(()));
        }
        assert_eq!(tags.values()[0], "plain00");
        assert_eq!(tags.add("plain00"), Err(Error::Existing));
        assert_eq!(tags.add("New-01.+"), Err(Error::Full));
        assert_eq!(tags.remove("PLAIN00"), Err(Error::Missing));
        assert_eq!(tags.remove("plain07"), Ok(()));
        assert_eq!(tags.add("New-01.+"), Ok(()));
        assert_eq!(tags.values()[0], "New-01.+");
        assert_eq!(tags.values().len(), LIMIT);
    }
}
