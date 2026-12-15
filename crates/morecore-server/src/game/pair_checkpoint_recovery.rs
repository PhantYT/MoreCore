//! Classify observations against an already validated pair of checkpoint images.
//! No journal encoding, disk I/O, recovery authorization, or writer activation.
use morecore_types::{ChunkPos, Dimension};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct TerrainImage([u8; 32]);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PlayerImage([u8; 32]);

impl TerrainImage {
    pub(super) fn digest(decoded: &[u8]) -> Self {
        Self(Sha256::digest(decoded).into())
    }
}

impl PlayerImage {
    pub(super) fn digest(decoded: &[u8]) -> Self {
        Self(Sha256::digest(decoded).into())
    }
}

/// World-root provenance is owned by the caller and must be checked separately.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PairIdentity {
    pub(super) dimension: Dimension,
    pub(super) chunk: ChunkPos,
    pub(super) player: u128,
}

pub(super) struct PairImages {
    terrain: (TerrainImage, TerrainImage),
    player: (PlayerImage, PlayerImage),
}

impl PairImages {
    /// Require both records to change. Otherwise an observed mixed state may
    /// be indistinguishable from an endpoint and is not supported here.
    pub(super) fn new(
        terrain: (TerrainImage, TerrainImage),
        player: (PlayerImage, PlayerImage),
    ) -> Option<Self> {
        (terrain.0 != terrain.1 && player.0 != player.1).then_some(Self { terrain, player })
    }

    pub(super) fn classify(
        &self,
        expected: PairIdentity,
        observed: PairIdentity,
        terrain: Option<TerrainImage>,
        player: Option<PlayerImage>,
    ) -> PairState {
        if expected != observed {
            return PairState::WrongIdentity;
        }
        let (Some(terrain), Some(player)) = (terrain, player) else {
            return PairState::Missing;
        };
        match (side(self.terrain, terrain), side(self.player, player)) {
            (Some(false), Some(false)) => PairState::Before,
            (Some(true), Some(true)) => PairState::After,
            (Some(true), Some(false)) => PairState::TerrainOnly,
            (Some(false), Some(true)) => PairState::PlayerOnly,
            _ => PairState::Unrecognized,
        }
    }
}

fn side<T: Eq>(pair: (T, T), actual: T) -> Option<bool> {
    if actual == pair.0 {
        Some(false)
    } else if actual == pair.1 {
        Some(true)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PairState {
    Before,
    After,
    TerrainOnly,
    PlayerOnly,
    Missing,
    Unrecognized,
    WrongIdentity,
}

const DESCRIPTOR_MAGIC: &[u8; 8] = b"MCPAIR00";
const DESCRIPTOR_VERSION: u8 = 1;
const DESCRIPTOR_BODY: usize = 194;
const DESCRIPTOR_LEN: usize = DESCRIPTOR_BODY + 32;

/// Durable world identity supplied by its owner. No filesystem enrollment or
/// authentication is provided by this codec; raw canonical path strings are
/// not trusted as identities and are not encoded here.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CheckpointWorldId([u8; 32]);

impl CheckpointWorldId {
    pub(super) fn from_registered_bytes(id: [u8; 32]) -> Option<Self> {
        (id != [0; 32]).then_some(Self(id))
    }
}

pub(super) struct CheckpointDescriptor {
    world: CheckpointWorldId,
    key: PairIdentity,
    images: PairImages,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DescriptorError {
    Framing,
    Checksum,
    WrongWorld,
    InvalidIdentity,
    UnchangedImages,
}

impl CheckpointDescriptor {
    pub(super) fn new(world: CheckpointWorldId, key: PairIdentity, images: PairImages) -> Self {
        Self { world, key, images }
    }

    pub(super) fn encode(&self) -> [u8; DESCRIPTOR_LEN] {
        let mut bytes = [0; DESCRIPTOR_LEN];
        bytes[..8].copy_from_slice(DESCRIPTOR_MAGIC);
        bytes[8] = DESCRIPTOR_VERSION;
        bytes[9..41].copy_from_slice(&self.world.0);
        bytes[41] = match self.key.dimension {
            Dimension::Overworld => 0,
            Dimension::Nether => 1,
            Dimension::End => 2,
        };
        bytes[42..46].copy_from_slice(&self.key.chunk.x.to_be_bytes());
        bytes[46..50].copy_from_slice(&self.key.chunk.z.to_be_bytes());
        bytes[50..66].copy_from_slice(&self.key.player.to_be_bytes());
        bytes[66..98].copy_from_slice(&self.images.terrain.0.0);
        bytes[98..130].copy_from_slice(&self.images.terrain.1.0);
        bytes[130..162].copy_from_slice(&self.images.player.0.0);
        bytes[162..194].copy_from_slice(&self.images.player.1.0);
        let tag = Sha256::digest(&bytes[..DESCRIPTOR_BODY]);
        bytes[DESCRIPTOR_BODY..].copy_from_slice(&tag);
        bytes
    }

    /// The checksum detects damage, not deliberate forgery. Valid descriptors
    /// must come from a future, independently trusted local journal owner.
    pub(super) fn decode(bytes: &[u8], trusted_world: CheckpointWorldId) -> Result<Self, DescriptorError> {
        if bytes.len() != DESCRIPTOR_LEN || &bytes[..8] != DESCRIPTOR_MAGIC || bytes[8] != DESCRIPTOR_VERSION
        {
            return Err(DescriptorError::Framing);
        }
        let tag: [u8; 32] = Sha256::digest(&bytes[..DESCRIPTOR_BODY]).into();
        if bytes[DESCRIPTOR_BODY..] != tag {
            return Err(DescriptorError::Checksum);
        }
        if bytes[9..41] != trusted_world.0 {
            return Err(DescriptorError::WrongWorld);
        }
        let dimension = match bytes[41] {
            0 => Dimension::Overworld,
            1 => Dimension::Nether,
            2 => Dimension::End,
            _ => return Err(DescriptorError::InvalidIdentity),
        };
        let key = PairIdentity {
            dimension,
            chunk: ChunkPos::new(
                i32::from_be_bytes(bytes[42..46].try_into().unwrap()),
                i32::from_be_bytes(bytes[46..50].try_into().unwrap()),
            ),
            player: u128::from_be_bytes(bytes[50..66].try_into().unwrap()),
        };
        let images = PairImages::new(
            (
                TerrainImage(bytes[66..98].try_into().unwrap()),
                TerrainImage(bytes[98..130].try_into().unwrap()),
            ),
            (
                PlayerImage(bytes[130..162].try_into().unwrap()),
                PlayerImage(bytes[162..194].try_into().unwrap()),
            ),
        )
        .ok_or(DescriptorError::UnchangedImages)?;
        Ok(Self::new(trusted_world, key, images))
    }

    pub(super) fn classify(
        &self,
        observed_world: CheckpointWorldId,
        observed: PairIdentity,
        terrain: Option<TerrainImage>,
        player: Option<PlayerImage>,
    ) -> PairState {
        if self.world != observed_world {
            return PairState::WrongIdentity;
        }
        self.images.classify(self.key, observed, terrain, player)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_checkpoint_descriptor_checks_fixed_frame_scope_and_image_digests() {
        let owner = CheckpointWorldId::from_registered_bytes([1; 32]).unwrap();
        let other = CheckpointWorldId::from_registered_bytes([2; 32]).unwrap();
        assert!(CheckpointWorldId::from_registered_bytes([0; 32]).is_none());
        let t = TerrainImage::digest;
        let p = PlayerImage::digest;
        let reject = |bytes: &[u8], world| CheckpointDescriptor::decode(bytes, world).err();
        for dimension in [Dimension::Overworld, Dimension::Nether, Dimension::End] {
            let key = PairIdentity {
                dimension,
                chunk: ChunkPos::new(-33, 7),
                player: u128::MAX,
            };
            let pair = PairImages::new((t(b"before"), t(b"after")), (p(b"old"), p(b"new"))).unwrap();
            let bytes = CheckpointDescriptor::new(owner, key, pair).encode();
            assert_eq!(bytes.len(), 226);
            let decoded = CheckpointDescriptor::decode(&bytes, owner).ok().unwrap();
            assert_eq!(decoded.encode(), bytes);
            assert_eq!(
                decoded.classify(owner, key, Some(t(b"after")), Some(p(b"old"))),
                PairState::TerrainOnly,
            );
            assert_eq!(decoded.classify(other, key, None, None), PairState::WrongIdentity);
            assert_eq!(reject(&bytes, other), Some(DescriptorError::WrongWorld));
            assert_eq!(reject(&bytes[..225], owner), Some(DescriptorError::Framing));
            assert_eq!(
                reject(&[bytes.as_slice(), &[0]].concat(), owner),
                Some(DescriptorError::Framing)
            );
            let mut bad = bytes;
            bad[8] = 2;
            assert_eq!(reject(&bad, owner), Some(DescriptorError::Framing));
            bad = bytes;
            bad[43] ^= 1;
            assert_eq!(reject(&bad, owner), Some(DescriptorError::Checksum));
            bad = bytes;
            bad[41] = 8;
            let tag = Sha256::digest(&bad[..DESCRIPTOR_BODY]);
            bad[DESCRIPTOR_BODY..].copy_from_slice(&tag);
            assert_eq!(reject(&bad, owner), Some(DescriptorError::InvalidIdentity));
            bad = bytes;
            bad.copy_within(66..98, 98);
            let tag = Sha256::digest(&bad[..DESCRIPTOR_BODY]);
            bad[DESCRIPTOR_BODY..].copy_from_slice(&tag);
            assert_eq!(reject(&bad, owner), Some(DescriptorError::UnchangedImages));
        }
    }

    #[test]
    fn paired_recovery_classifies_exact_endpoints_and_refuses_untrusted_images() {
        let t = TerrainImage::digest;
        let p = PlayerImage::digest;
        let key = PairIdentity {
            dimension: Dimension::Nether,
            chunk: ChunkPos::new(-33, 7),
            player: u128::MAX,
        };
        let terrain = (t(b"chunk before"), t(b"chunk after"));
        let player = (p(b"profile before"), p(b"profile after"));
        assert!(PairImages::new((terrain.0, terrain.0), player).is_none());
        assert!(PairImages::new(terrain, (player.1, player.1)).is_none());
        let pair = PairImages::new(terrain, player).unwrap();
        let classify = |actual, a, b| pair.classify(key, actual, a, b);
        for (a, b, state) in [
            (Some(terrain.0), Some(player.0), PairState::Before),
            (Some(terrain.1), Some(player.1), PairState::After),
            (Some(terrain.1), Some(player.0), PairState::TerrainOnly),
            (Some(terrain.0), Some(player.1), PairState::PlayerOnly),
            (None, Some(player.1), PairState::Missing),
            (Some(terrain.1), None, PairState::Missing),
            (None, None, PairState::Missing),
            (Some(t(b"chunk after\0")), Some(player.1), PairState::Unrecognized),
            (Some(terrain.1), Some(p(b"profile afer")), PairState::Unrecognized),
        ] {
            assert_eq!(classify(key, a, b), state);
        }
        for wrong in [
            PairIdentity {
                dimension: Dimension::Overworld,
                ..key
            },
            PairIdentity {
                chunk: ChunkPos::new(-32, 7),
                ..key
            },
            PairIdentity {
                player: u128::MAX - 1,
                ..key
            },
        ] {
            assert_eq!(
                classify(wrong, Some(terrain.1), Some(player.1)),
                PairState::WrongIdentity
            );
        }
    }
}
