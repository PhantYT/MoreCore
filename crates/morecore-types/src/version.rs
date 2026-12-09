use std::fmt;

/// Client protocol versions supported by MoreCore.
///
/// The discriminant order is chronological, so `PartialOrd` compares versions by release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProtocolVersion {
    /// Minecraft 1.16.5 (protocol 754).
    V1_16_5,
    /// Minecraft 1.21.4 (protocol 769).
    V1_21_4,
    /// Minecraft 1.21.11 (protocol 774). This is the canonical (internal) version.
    V1_21_11,
}

impl ProtocolVersion {
    /// All supported versions, oldest first.
    pub const ALL: [ProtocolVersion; 3] = [Self::V1_16_5, Self::V1_21_4, Self::V1_21_11];
    /// The version whose content and ids the game logic uses internally.
    pub const CANONICAL: ProtocolVersion = Self::V1_21_11;
    /// Newest supported version.
    pub const LATEST: ProtocolVersion = Self::V1_21_11;

    pub fn from_protocol(protocol: i32) -> Option<Self> {
        Some(match protocol {
            754 => Self::V1_16_5,
            769 => Self::V1_21_4,
            774 => Self::V1_21_11,
            _ => return None,
        })
    }

    pub const fn protocol(self) -> i32 {
        match self {
            Self::V1_16_5 => 754,
            Self::V1_21_4 => 769,
            Self::V1_21_11 => 774,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::V1_16_5 => "1.16.5",
            Self::V1_21_4 => "1.21.4",
            Self::V1_21_11 => "1.21.11",
        }
    }

    pub const fn data_version(self) -> i32 {
        match self {
            Self::V1_16_5 => 2586,
            Self::V1_21_4 => 4189,
            Self::V1_21_11 => 4671,
        }
    }

    /// Index usable for per-version arrays (`[T; ProtocolVersion::COUNT]`).
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const COUNT: usize = 3;

    /// Whether the version has the configuration protocol state (1.20.2+).
    pub const fn has_configuration_state(self) -> bool {
        !matches!(self, Self::V1_16_5)
    }

    /// Whether text components are sent as NBT (1.20.3+) instead of JSON strings.
    pub const fn uses_nbt_text(self) -> bool {
        !matches!(self, Self::V1_16_5)
    }

    /// Whether network NBT has a nameless root compound (1.20.2+).
    pub const fn uses_nameless_network_nbt(self) -> bool {
        !matches!(self, Self::V1_16_5)
    }

    /// Whether text components use `click_event`/`hover_event` with inline fields (1.21.5+) instead of
    /// `clickEvent`/`hoverEvent` with `value`/`contents`.
    pub const fn snake_case_text_events(self) -> bool {
        matches!(self, Self::V1_21_11)
    }

    /// Whether text components support `shadow_color` (1.21.4+).
    pub const fn text_shadow_color(self) -> bool {
        !matches!(self, Self::V1_16_5)
    }

    /// Whether paletted container data arrays in chunk packets carry a length prefix (dropped in
    /// 1.21.5, protocol 770).
    pub const fn paletted_length_prefix(self) -> bool {
        self.protocol() < 770
    }

    /// Whether chunk packet heightmaps are an NBT compound (an `id → long array` list since 1.21.5).
    pub const fn heightmaps_as_nbt(self) -> bool {
        self.protocol() < 770
    }

    /// Whether chunk packets include light data and section biomes (1.18+); older versions use a
    /// separate light packet and a per-column biome array.
    pub const fn chunk_packet_has_light(self) -> bool {
        self.protocol() >= 757
    }

    /// Human readable list of supported versions, e.g. for disconnect messages.
    pub fn supported_list() -> String {
        Self::ALL.iter().map(|v| v.name()).collect::<Vec<_>>().join(", ")
    }
}

impl fmt::Display for ProtocolVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_protocol_numbers() {
        for v in ProtocolVersion::ALL {
            assert_eq!(ProtocolVersion::from_protocol(v.protocol()), Some(v));
        }
        assert_eq!(ProtocolVersion::from_protocol(47), None);
        assert!(ProtocolVersion::V1_16_5 < ProtocolVersion::V1_21_11);
        assert_eq!(ProtocolVersion::CANONICAL.index(), ProtocolVersion::COUNT - 1);
    }
}
