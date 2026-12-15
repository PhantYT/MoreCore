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

#[cfg(test)]
mod tests {
    use super::*;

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
