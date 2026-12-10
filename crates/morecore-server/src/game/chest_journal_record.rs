//! Versioned, bounded codec for a prepared persistent chest transfer.
//!
//! The post-images are opaque encoded NBT. Consumers validate their actual NBT and
//! disk destinations separately. SHA-256 checks integrity/revisions, not authenticity.

use std::fmt;

use morecore_types::{BlockPos, Dimension};
use sha2::{Digest, Sha256};

const MAGIC: [u8; 4] = *b"MCJR";
const VERSION: u8 = 1;
const BORDER: u32 = 29_999_984;
const DIGEST_LEN: usize = 32;

// magic, version, dimension, three i32 coordinates, u128 player UUID,
// four revision digests, two u32 lengths, the post-images, then frame SHA-256.
const HEADER_LEN: usize = 4 + 1 + 1 + 3 * 4 + 16 + 4 * DIGEST_LEN + 2 * 4;
pub const MAX_CHUNK_NBT_LEN: usize = 16 * 1024 * 1024;
pub const MAX_PLAYER_NBT_LEN: usize = 2 * 1024 * 1024;
pub const MAX_RECORD_LEN: usize = HEADER_LEN + MAX_CHUNK_NBT_LEN + MAX_PLAYER_NBT_LEN + DIGEST_LEN;

#[derive(Clone, Copy, PartialEq, Eq, Debug, thiserror::Error)]
pub enum JournalError {
    #[error("bad chest journal magic")]
    Magic,
    #[error("unsupported chest journal version {0}")]
    Version(u8),
    #[error("invalid chest journal dimension")]
    Dimension,
    #[error("chest journal position outside the dimension bounds")]
    Position,
    #[error("chest journal post-image is empty or too large")]
    ImageLength,
    #[error("truncated chest journal")]
    Truncated,
    #[error("trailing bytes in chest journal")]
    Trailing,
    #[error("chest journal checksum mismatch")]
    Checksum,
    #[error("chest journal post-image digest mismatch")]
    ImageDigest,
    #[error("chest journal must change both revisions")]
    UnchangedRevision,
}

#[derive(Clone, PartialEq, Eq)]
pub struct JournalRecord {
    pub dimension: Dimension,
    pub pos: BlockPos,
    pub player_uuid: u128,
    pub chunk_before: [u8; DIGEST_LEN],
    pub player_before: [u8; DIGEST_LEN],
    pub chunk_after: [u8; DIGEST_LEN],
    pub player_after: [u8; DIGEST_LEN],
    chunk_nbt: Vec<u8>,
    player_nbt: Vec<u8>,
}

impl fmt::Debug for JournalRecord {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("JournalRecord")
            .field("dimension", &self.dimension)
            .field("pos", &self.pos)
            .field("chunk_nbt_len", &self.chunk_nbt.len())
            .field("player_nbt_len", &self.player_nbt.len())
            .finish_non_exhaustive()
    }
}

impl JournalRecord {
    pub fn new(
        dimension: Dimension,
        pos: BlockPos,
        player_uuid: u128,
        chunk_before: [u8; DIGEST_LEN],
        player_before: [u8; DIGEST_LEN],
        chunk_nbt: Vec<u8>,
        player_nbt: Vec<u8>,
    ) -> Result<Self, JournalError> {
        validate_position(dimension, pos)?;
        validate_lengths(chunk_nbt.len(), player_nbt.len())?;
        let chunk_after = digest(&chunk_nbt);
        let player_after = digest(&player_nbt);
        validate_change(chunk_before, chunk_after, player_before, player_after)?;
        Ok(Self {
            dimension,
            pos,
            player_uuid,
            chunk_before,
            player_before,
            chunk_after,
            player_after,
            chunk_nbt,
            player_nbt,
        })
    }

    pub fn chunk_nbt(&self) -> &[u8] {
        &self.chunk_nbt
    }

    pub fn player_nbt(&self) -> &[u8] {
        &self.player_nbt
    }

    /// Integers are big endian, and the final digest covers each preceding byte.
    pub fn encode(&self) -> Result<Vec<u8>, JournalError> {
        validate_position(self.dimension, self.pos)?;
        validate_lengths(self.chunk_nbt.len(), self.player_nbt.len())?;
        validate_change(
            self.chunk_before,
            self.chunk_after,
            self.player_before,
            self.player_after,
        )?;
        if self.chunk_after != digest(&self.chunk_nbt) || self.player_after != digest(&self.player_nbt) {
            return Err(JournalError::ImageDigest);
        }
        let mut frame =
            Vec::with_capacity(HEADER_LEN + self.chunk_nbt.len() + self.player_nbt.len() + DIGEST_LEN);
        frame.extend(MAGIC);
        frame.push(VERSION);
        frame.push(dimension_id(self.dimension));
        for coord in [self.pos.x, self.pos.y, self.pos.z] {
            frame.extend(coord.to_be_bytes());
        }
        frame.extend(self.player_uuid.to_be_bytes());
        frame.extend(self.chunk_before);
        frame.extend(self.player_before);
        frame.extend(self.chunk_after);
        frame.extend(self.player_after);
        frame.extend((self.chunk_nbt.len() as u32).to_be_bytes());
        frame.extend((self.player_nbt.len() as u32).to_be_bytes());
        frame.extend(&self.chunk_nbt);
        frame.extend(&self.player_nbt);
        frame.extend(digest(&frame));
        Ok(frame)
    }

    /// Validate structure, explicit bounds, checksums and revision identities
    /// before allocating any owned post-images.
    pub fn decode(frame: &[u8]) -> Result<Self, JournalError> {
        if frame.len() > MAX_RECORD_LEN {
            return Err(JournalError::ImageLength);
        }
        if frame.len() < HEADER_LEN + DIGEST_LEN {
            return Err(JournalError::Truncated);
        }
        let (mut header, _) = frame.split_at(HEADER_LEN);
        if array::<4>(&mut header)? != MAGIC {
            return Err(JournalError::Magic);
        }
        let [version] = array(&mut header)?;
        if version != VERSION {
            return Err(JournalError::Version(version));
        }
        let [dimension] = array(&mut header)?;
        let dimension = parse_dimension(dimension)?;
        let pos = BlockPos::new(
            i32::from_be_bytes(array(&mut header)?),
            i32::from_be_bytes(array(&mut header)?),
            i32::from_be_bytes(array(&mut header)?),
        );
        let player_uuid = u128::from_be_bytes(array(&mut header)?);
        let chunk_before = array(&mut header)?;
        let player_before = array(&mut header)?;
        let chunk_after = array(&mut header)?;
        let player_after = array(&mut header)?;
        let chunk_len = u32::from_be_bytes(array(&mut header)?) as usize;
        let player_len = u32::from_be_bytes(array(&mut header)?) as usize;
        validate_position(dimension, pos)?;
        validate_lengths(chunk_len, player_len)?;
        let data_len = HEADER_LEN + chunk_len + player_len;
        use std::cmp::Ordering::*;
        match frame.len().cmp(&(data_len + DIGEST_LEN)) {
            Less => return Err(JournalError::Truncated),
            Greater => return Err(JournalError::Trailing),
            Equal => (),
        }
        let (data, checksum) = frame.split_at(data_len);
        if digest(data) != checksum {
            return Err(JournalError::Checksum);
        }
        let (chunk_nbt, player_nbt) = data[HEADER_LEN..].split_at(chunk_len);
        if digest(chunk_nbt) != chunk_after || digest(player_nbt) != player_after {
            return Err(JournalError::ImageDigest);
        }
        validate_change(chunk_before, chunk_after, player_before, player_after)?;
        Ok(Self {
            dimension,
            pos,
            player_uuid,
            chunk_before,
            player_before,
            chunk_after,
            player_after,
            chunk_nbt: chunk_nbt.to_vec(),
            player_nbt: player_nbt.to_vec(),
        })
    }
}

fn array<const N: usize>(source: &mut &[u8]) -> Result<[u8; N], JournalError> {
    let (value, rest) = source.split_at_checked(N).ok_or(JournalError::Truncated)?;
    *source = rest;
    value.try_into().map_err(|_| JournalError::Truncated)
}

fn digest(bytes: &[u8]) -> [u8; DIGEST_LEN] {
    Sha256::digest(bytes).into()
}

fn validate_change(
    chunk_before: [u8; DIGEST_LEN],
    chunk_after: [u8; DIGEST_LEN],
    player_before: [u8; DIGEST_LEN],
    player_after: [u8; DIGEST_LEN],
) -> Result<(), JournalError> {
    if chunk_before == chunk_after || player_before == player_after {
        return Err(JournalError::UnchangedRevision);
    }
    Ok(())
}

fn validate_lengths(chunk: usize, player: usize) -> Result<(), JournalError> {
    if !(1..=MAX_CHUNK_NBT_LEN).contains(&chunk) || !(1..=MAX_PLAYER_NBT_LEN).contains(&player) {
        return Err(JournalError::ImageLength);
    }
    Ok(())
}

fn validate_position(dimension: Dimension, pos: BlockPos) -> Result<(), JournalError> {
    let min_y = dimension.min_y();
    let max_y = min_y + dimension.height() as i32;
    if pos.x.unsigned_abs() >= BORDER || pos.z.unsigned_abs() >= BORDER || !(min_y..max_y).contains(&pos.y) {
        return Err(JournalError::Position);
    }
    Ok(())
}

fn dimension_id(dimension: Dimension) -> u8 {
    match dimension {
        Dimension::Overworld => 0,
        Dimension::Nether => 1,
        Dimension::End => 2,
    }
}

fn parse_dimension(id: u8) -> Result<Dimension, JournalError> {
    match id {
        0 => Ok(Dimension::Overworld),
        1 => Ok(Dimension::Nether),
        2 => Ok(Dimension::End),
        _ => Err(JournalError::Dimension),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(dimension: Dimension) -> JournalRecord {
        JournalRecord::new(
            dimension,
            BlockPos::new(-15, dimension.min_y(), 26),
            0x0123_4567_89ab_cdef_fedc_ba98_7654_3210,
            digest(b"old chunk"),
            digest(b"old player"),
            b"new chunk".to_vec(),
            b"new player".to_vec(),
        )
        .unwrap()
    }

    fn update_checksum(frame: &mut [u8]) {
        let data_len = frame.len() - DIGEST_LEN;
        let (data, checksum) = frame.split_at_mut(data_len);
        checksum.copy_from_slice(&digest(data));
    }

    #[test]
    fn stable_roundtrip_preserves_all_dimensions_and_image_digests() {
        for dimension in Dimension::ALL {
            let input = record(dimension);
            let wire = input.encode().unwrap();
            assert_eq!(wire.len(), HEADER_LEN + 9 + 10 + DIGEST_LEN);
            assert_eq!(&wire[..4], &MAGIC);
            assert_eq!(wire[4], VERSION);
            assert_eq!(wire[5], dimension_id(dimension));
            let out = JournalRecord::decode(&wire).unwrap();
            assert_eq!(out, input);
            assert_eq!(out.chunk_after, digest(out.chunk_nbt()));
            assert_eq!(out.player_after, digest(out.player_nbt()));
            assert_eq!(out.encode().unwrap(), wire);
        }
    }

    #[test]
    fn rejects_truncation_trailing_unknown_header_and_unbounded_lengths() {
        let wire = record(Dimension::Overworld).encode().unwrap();
        for end in 0..wire.len() {
            assert!(JournalRecord::decode(&wire[..end]).is_err());
        }
        let mut extra = wire.clone();
        extra.push(0);
        assert_eq!(JournalRecord::decode(&extra), Err(JournalError::Trailing));
        let mut bad = wire.clone();
        bad[0] = b'Z';
        assert_eq!(JournalRecord::decode(&bad), Err(JournalError::Magic));
        bad = wire.clone();
        bad[4] = VERSION + 1;
        assert_eq!(
            JournalRecord::decode(&bad),
            Err(JournalError::Version(VERSION + 1))
        );
        bad = wire.clone();
        bad[5] = 128;
        assert_eq!(JournalRecord::decode(&bad), Err(JournalError::Dimension));
        for (start, max) in [
            (HEADER_LEN - 8, MAX_CHUNK_NBT_LEN),
            (HEADER_LEN - 4, MAX_PLAYER_NBT_LEN),
        ] {
            for length in [0, max as u32 + 1, u32::MAX] {
                bad = wire.clone();
                bad[start..start + 4].copy_from_slice(&length.to_be_bytes());
                assert_eq!(JournalRecord::decode(&bad), Err(JournalError::ImageLength));
            }
        }
        assert!(validate_lengths(MAX_CHUNK_NBT_LEN, MAX_PLAYER_NBT_LEN).is_ok());
    }

    #[test]
    fn validates_frame_checksum_and_both_post_image_hashes_independently() {
        let input = record(Dimension::Overworld);
        let wire = input.encode().unwrap();
        for offset in [HEADER_LEN, HEADER_LEN + input.chunk_nbt().len()] {
            let mut bad = wire.clone();
            bad[offset] ^= 1;
            assert_eq!(JournalRecord::decode(&bad), Err(JournalError::Checksum));
            update_checksum(&mut bad);
            assert_eq!(JournalRecord::decode(&bad), Err(JournalError::ImageDigest));
        }
        let mut bad = wire;
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(JournalRecord::decode(&bad), Err(JournalError::Checksum));

        let mut fake = input;
        fake.player_after = [0; DIGEST_LEN];
        assert_eq!(fake.encode(), Err(JournalError::ImageDigest));
    }

    #[test]
    fn requires_both_revisions_to_change_and_position_to_be_valid() {
        let mut candidate = record(Dimension::Nether);
        let wire = candidate.encode().unwrap();
        let mut invalid_pos = wire.clone();
        invalid_pos[6..10].copy_from_slice(&i32::MIN.to_be_bytes());
        update_checksum(&mut invalid_pos);
        assert_eq!(JournalRecord::decode(&invalid_pos), Err(JournalError::Position));
        for pos in [
            BlockPos::new(BORDER as i32, 1, 0),
            BlockPos::new(0, -1, 0),
            BlockPos::new(0, Dimension::Nether.height() as i32, 0),
            BlockPos::new(0, 0, -(BORDER as i32)),
        ] {
            candidate.pos = pos;
            assert_eq!(candidate.encode(), Err(JournalError::Position));
        }
        for which in [0, 1] {
            let mut same = wire.clone();
            let start = 4 + 1 + 1 + 12 + 16 + which * DIGEST_LEN;
            let after = start + 2 * DIGEST_LEN;
            same.copy_within(after..after + DIGEST_LEN, start);
            update_checksum(&mut same);
            assert_eq!(JournalRecord::decode(&same), Err(JournalError::UnchangedRevision));
        }
        let candidate = record(Dimension::Overworld);
        assert_eq!(
            JournalRecord::new(
                candidate.dimension,
                candidate.pos,
                candidate.player_uuid,
                candidate.chunk_after,
                candidate.player_before,
                candidate.chunk_nbt.clone(),
                candidate.player_nbt.clone(),
            ),
            Err(JournalError::UnchangedRevision)
        );
        assert_eq!(
            JournalRecord::new(
                candidate.dimension,
                candidate.pos,
                candidate.player_uuid,
                candidate.chunk_before,
                candidate.player_before,
                Vec::new(),
                candidate.player_nbt,
            ),
            Err(JournalError::ImageLength)
        );
    }
}
