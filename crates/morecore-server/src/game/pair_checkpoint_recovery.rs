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

const MAX_RETAINED_IMAGE: usize = 8 * 1024 * 1024;
const IMAGE_FRAME_MAGIC: &[u8; 8] = b"MCIMGS01";
const IMAGE_FRAME_HEADER: usize = 8 + DESCRIPTOR_LEN + 8;

/// Decoded codec images only. Owning these bytes is not proof of durable
/// retention, authorization to overwrite either side, or recovery readiness.
pub(super) struct RetainedPairAfterimages {
    descriptor: [u8; DESCRIPTOR_LEN],
    terrain: Box<[u8]>,
    player: Box<[u8]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AfterimageError {
    Framing,
    Descriptor(DescriptorError),
    Size,
    TerrainCodec,
    PlayerCodec,
    Binding,
}

impl RetainedPairAfterimages {
    #[cfg(all(test, target_os = "linux"))]
    pub(super) const MAX_FRAME_LEN: usize = IMAGE_FRAME_HEADER + MAX_RETAINED_IMAGE * 2;

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn classify_observation(
        &self,
        world: CheckpointWorldId,
        key: PairIdentity,
        terrain: Option<TerrainImage>,
        player: Option<PlayerImage>,
    ) -> PairState {
        CheckpointDescriptor::decode(&self.descriptor, world).map_or(PairState::WrongIdentity, |descriptor| {
            descriptor.classify(world, key, terrain, player)
        })
    }

    pub(super) fn validate(
        descriptor: &CheckpointDescriptor,
        terrain: &[u8],
        player: &[u8],
        default_biome: u16,
    ) -> Result<Self, AfterimageError> {
        if [terrain.len(), player.len()]
            .into_iter()
            .any(|len| !(1..=MAX_RETAINED_IMAGE).contains(&len))
        {
            return Err(AfterimageError::Size);
        }
        let key = descriptor.key;
        let document = morecore_world::chunk_nbt::ChunkNbt::decode_in_dimension(
            terrain,
            key.chunk,
            key.dimension.min_y(),
            key.dimension.height(),
            default_biome,
            key.dimension,
        )
        .map_err(|_| AfterimageError::TerrainCodec)?;
        if !document.permits_terrain_edit() {
            return Err(AfterimageError::TerrainCodec);
        }
        let profile =
            super::playerdata::PlayerData::decode(player).map_err(|_| AfterimageError::PlayerCodec)?;
        if !profile.inventory_supported() {
            return Err(AfterimageError::PlayerCodec);
        }
        if profile.uuid() != key.player
            || profile.dimension != key.dimension.key()
            || TerrainImage::digest(terrain) != descriptor.images.terrain.1
            || PlayerImage::digest(player) != descriptor.images.player.1
        {
            return Err(AfterimageError::Binding);
        }
        Ok(Self {
            descriptor: descriptor.encode(),
            terrain: terrain.into(),
            player: player.into(),
        })
    }

    /// Preserve the already-validated decoded NBT bytes verbatim. Lengths
    /// are fixed-width big-endian; neither compression headers nor Anvil
    /// offsets/timestamps are part of this frame or the descriptor hashes.
    pub(super) fn encode_frame(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(IMAGE_FRAME_HEADER + self.terrain.len() + self.player.len());
        bytes.extend_from_slice(IMAGE_FRAME_MAGIC);
        bytes.extend_from_slice(&self.descriptor);
        bytes.extend_from_slice(&(self.terrain.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&(self.player.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&self.terrain);
        bytes.extend_from_slice(&self.player);
        bytes
    }

    /// The caller still supplies a trusted world identity. A valid frame is
    /// neither authenticated nor a proof that any durable file exists.
    pub(super) fn decode_frame(
        bytes: &[u8],
        world: CheckpointWorldId,
        default_biome: u16,
    ) -> Result<Self, AfterimageError> {
        if !(IMAGE_FRAME_HEADER..=IMAGE_FRAME_HEADER + MAX_RETAINED_IMAGE * 2).contains(&bytes.len())
            || &bytes[..8] != IMAGE_FRAME_MAGIC
        {
            return Err(AfterimageError::Framing);
        }
        let length_offset = 8 + DESCRIPTOR_LEN;
        let terrain =
            u32::from_be_bytes(bytes[length_offset..length_offset + 4].try_into().unwrap()) as usize;
        let player =
            u32::from_be_bytes(bytes[length_offset + 4..IMAGE_FRAME_HEADER].try_into().unwrap()) as usize;
        if [terrain, player]
            .into_iter()
            .any(|len| !(1..=MAX_RETAINED_IMAGE).contains(&len))
        {
            return Err(AfterimageError::Size);
        }
        if IMAGE_FRAME_HEADER + terrain + player != bytes.len() {
            return Err(AfterimageError::Framing);
        }
        let descriptor = CheckpointDescriptor::decode(&bytes[8..length_offset], world)
            .map_err(AfterimageError::Descriptor)?;
        let split = IMAGE_FRAME_HEADER + terrain;
        Self::validate(
            &descriptor,
            &bytes[IMAGE_FRAME_HEADER..split],
            &bytes[split..],
            default_biome,
        )
    }

    pub(super) fn decoded_images(&self) -> (&[u8], &[u8]) {
        (&self.terrain, &self.player)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_afterimages_require_real_codecs_bounds_identity_and_descriptor_digests() {
        use morecore_types::GameMode;
        use morecore_world::{chunk::Chunk, chunk_nbt::ChunkNbt};
        let key = PairIdentity {
            dimension: Dimension::Overworld,
            chunk: ChunkPos::new(-33, 7),
            player: 12,
        };
        let terrain = |pos| {
            ChunkNbt::from_chunk(Chunk::new(pos, key.dimension.min_y(), key.dimension.height(), 0))
                .encode()
                .unwrap()
        };
        let profile = |uuid| {
            super::super::playerdata::PlayerData::new(
                uuid,
                [0.0, 64.0, 0.0],
                [0.0, 0.0],
                GameMode::Survival,
                key.dimension.key(),
            )
            .encode()
            .unwrap()
        };
        let t = terrain(key.chunk);
        let p = profile(key.player);
        let descriptor = |terrain: &[u8], profile: &[u8]| {
            let pair = PairImages::new(
                (
                    TerrainImage::digest(b"before terrain"),
                    TerrainImage::digest(terrain),
                ),
                (
                    PlayerImage::digest(b"before player"),
                    PlayerImage::digest(profile),
                ),
            )
            .unwrap();
            let owner = CheckpointWorldId::from_registered_bytes([1; 32]).unwrap();
            let frame = CheckpointDescriptor::new(owner, key, pair).encode();
            CheckpointDescriptor::decode(&frame, owner).ok().unwrap()
        };
        let d = descriptor(&t, &p);
        let retained = RetainedPairAfterimages::validate(&d, &t, &p, 0).ok().unwrap();
        assert_eq!(retained.decoded_images(), (t.as_slice(), p.as_slice()));
        let frame = retained.encode_frame();
        let owner = CheckpointWorldId::from_registered_bytes([1; 32]).unwrap();
        let other_owner = CheckpointWorldId::from_registered_bytes([2; 32]).unwrap();
        let decoded = RetainedPairAfterimages::decode_frame(&frame, owner, 0)
            .ok()
            .unwrap();
        assert_eq!(decoded.encode_frame(), frame);
        assert_eq!(decoded.decoded_images(), (t.as_slice(), p.as_slice()));
        let reject = |bytes: &[u8]| RetainedPairAfterimages::decode_frame(bytes, owner, 0).err();
        assert_eq!(
            RetainedPairAfterimages::decode_frame(&frame, other_owner, 0).err(),
            Some(AfterimageError::Descriptor(DescriptorError::WrongWorld))
        );
        assert_eq!(reject(&frame[..frame.len() - 1]), Some(AfterimageError::Framing));
        let mut bad = frame.clone();
        bad.push(0);
        assert_eq!(reject(&bad), Some(AfterimageError::Framing));
        bad.pop();
        let length_offset = 8 + DESCRIPTOR_LEN;
        bad[length_offset..length_offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(reject(&bad), Some(AfterimageError::Size));
        bad = frame.clone();
        bad[IMAGE_FRAME_HEADER] = 0xff;
        assert_eq!(reject(&bad), Some(AfterimageError::TerrainCodec));
        bad = frame.clone();
        bad[18] ^= 1;
        assert_eq!(
            reject(&bad),
            Some(AfterimageError::Descriptor(DescriptorError::Checksum))
        );

        let validate = |d: &CheckpointDescriptor, t: &[u8], p: &[u8]| {
            RetainedPairAfterimages::validate(d, t, p, 0).err()
        };
        assert_eq!(
            validate(&d, &vec![0; MAX_RETAINED_IMAGE + 1], &p),
            Some(AfterimageError::Size)
        );
        assert_eq!(
            validate(&descriptor(b"invalid", &p), b"invalid", &p),
            Some(AfterimageError::TerrainCodec)
        );
        assert_eq!(
            validate(&descriptor(&t, b"invalid"), &t, b"invalid"),
            Some(AfterimageError::PlayerCodec)
        );
        let other_profile = profile(13);
        assert_eq!(
            validate(&descriptor(&t, &other_profile), &t, &other_profile),
            Some(AfterimageError::Binding)
        );
        assert_eq!(
            validate(&descriptor(&t, &other_profile), &t, &p),
            Some(AfterimageError::Binding)
        );
        let other_chunk = terrain(ChunkPos::new(-32, 7));
        assert_eq!(
            validate(&descriptor(&other_chunk, &p), &other_chunk, &p),
            Some(AfterimageError::TerrainCodec)
        );
    }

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
