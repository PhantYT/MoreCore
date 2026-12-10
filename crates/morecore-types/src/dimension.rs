//! Built-in dimension identities and Java 1.21.x geometry.

use std::{fmt, str::FromStr};

use super::ProtocolVersion;

/// Built-in Minecraft dimension types. The name is also the default world key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Dimension {
    #[default]
    Overworld,
    Nether,
    End,
}

impl Dimension {
    pub const ALL: [Self; 3] = [Self::Overworld, Self::Nether, Self::End];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Overworld => "minecraft:overworld",
            Self::Nether => "minecraft:the_nether",
            Self::End => "minecraft:the_end",
        }
    }

    pub const fn min_y(self) -> i32 {
        match self {
            Self::Overworld => -64,
            Self::Nether | Self::End => 0,
        }
    }

    /// The full section span sent on the wire, distinct from portal logical height.
    pub const fn height(self) -> u32 {
        match self {
            Self::Overworld => 384,
            Self::Nether | Self::End => 256,
        }
    }

    pub const fn logical_height(self) -> u32 {
        match self {
            Self::Nether => 128,
            _ => self.height(),
        }
    }

    /// The canonical 1.21.11 simulation policy.
    pub const fn has_skylight(self) -> bool {
        self.has_skylight_for(ProtocolVersion::V1_21_11)
    }

    /// The End gained skylight in the newer registry; older clients must not receive it.
    pub const fn has_skylight_for(self, version: ProtocolVersion) -> bool {
        matches!(self, Self::Overworld)
            || (matches!(self, Self::End) && matches!(version, ProtocolVersion::V1_21_11))
    }

    pub const fn sea_level(self) -> i32 {
        match self {
            Self::Overworld => 63,
            Self::Nether => 32,
            Self::End => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownDimension;

impl fmt::Display for UnknownDimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("expected overworld, nether, or end")
    }
}

impl std::error::Error for UnknownDimension {}

impl FromStr for Dimension {
    type Err = UnknownDimension;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "overworld" | "minecraft:overworld" => Ok(Self::Overworld),
            "nether" | "the_nether" | "minecraft:the_nether" => Ok(Self::Nether),
            "end" | "the_end" | "minecraft:the_end" => Ok(Self::End),
            _ => Err(UnknownDimension),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_logical_and_wire_heights() {
        let spans = Dimension::ALL.map(|d| (d.min_y(), d.height(), d.logical_height(), d.has_skylight()));
        assert_eq!(
            spans,
            [(-64, 384, 384, true), (0, 256, 128, false), (0, 256, 256, true)]
        );
        assert!(!Dimension::End.has_skylight_for(ProtocolVersion::V1_16_5));
        assert!(!Dimension::End.has_skylight_for(ProtocolVersion::V1_21_4));
        for d in Dimension::ALL {
            assert_eq!(d.key().parse(), Ok(d));
        }
        assert!("minecraft:arbitrary_dimension".parse::<Dimension>().is_err());
    }
}
