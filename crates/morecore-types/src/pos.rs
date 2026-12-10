/// Block position. Encoded on the wire (1.14+) as `x:26 | z:26 | y:12` packed into an `i64`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub const fn pack(self) -> i64 {
        ((self.x as i64 & 0x3FF_FFFF) << 38) | ((self.z as i64 & 0x3FF_FFFF) << 12) | (self.y as i64 & 0xFFF)
    }

    pub const fn unpack(v: i64) -> Self {
        Self {
            x: (v >> 38) as i32,
            y: ((v << 52) >> 52) as i32,
            z: ((v << 26) >> 38) as i32,
        }
    }

    pub const fn chunk(self) -> ChunkPos {
        ChunkPos {
            x: self.x >> 4,
            z: self.z >> 4,
        }
    }

    pub fn offset(self, dx: i32, dy: i32, dz: i32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            z: self.z + dz,
        }
    }

    /// The neighbouring position in `dir`.
    pub fn relative(self, dir: Direction) -> Self {
        let [dx, dy, dz] = dir.normal();
        self.offset(dx, dy, dz)
    }
}

/// A block face direction, in the order of its wire id (0 down … 5 east).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Down = 0,
    Up = 1,
    North = 2,
    South = 3,
    West = 4,
    East = 5,
}

impl Direction {
    pub const ALL: [Direction; 6] = [
        Self::Down,
        Self::Up,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];

    pub fn from_id(id: i32) -> Option<Self> {
        usize::try_from(id).ok().and_then(|i| Self::ALL.get(i)).copied()
    }

    pub const fn id(self) -> i32 {
        self as i32
    }

    /// Unit vector `[x, y, z]`; north is −z, west is −x.
    pub const fn normal(self) -> [i32; 3] {
        match self {
            Self::Down => [0, -1, 0],
            Self::Up => [0, 1, 0],
            Self::North => [0, 0, -1],
            Self::South => [0, 0, 1],
            Self::West => [-1, 0, 0],
            Self::East => [1, 0, 0],
        }
    }

    pub const fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
            Self::North => Self::South,
            Self::South => Self::North,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }

    /// Lower-case name, as in block state properties (`north`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::Down => "down",
            Self::Up => "up",
            Self::North => "north",
            Self::South => "south",
            Self::West => "west",
            Self::East => "east",
        }
    }

    /// Axis name, as in block state properties (`x`, `y` or `z`).
    pub const fn axis(self) -> &'static str {
        match self {
            Self::Down | Self::Up => "y",
            Self::North | Self::South => "z",
            Self::West | Self::East => "x",
        }
    }

    pub const fn is_horizontal(self) -> bool {
        !matches!(self, Self::Down | Self::Up)
    }

    /// The horizontal direction 90° clockwise seen from above (north → east); vertical ones stay.
    pub const fn clockwise(self) -> Self {
        match self {
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
            other => other,
        }
    }
}

/// Chunk column position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    pub fn from_block_coords(x: f64, z: f64) -> Self {
        Self {
            x: (x.floor() as i32) >> 4,
            z: (z.floor() as i32) >> 4,
        }
    }

    /// Chebyshev distance in chunks.
    pub fn distance(self, other: ChunkPos) -> i32 {
        (self.x - other.x).abs().max((self.z - other.z).abs())
    }

    pub const fn as_u64(self) -> u64 {
        ((self.x as u32 as u64) << 32) | (self.z as u32 as u64)
    }
}

/// Double precision position or velocity.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn distance_squared(self, o: Vec3) -> f64 {
        let (dx, dy, dz) = (self.x - o.x, self.y - o.y, self.z - o.z);
        dx * dx + dy * dy + dz * dz
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    pub fn block(self) -> BlockPos {
        BlockPos::new(
            self.x.floor() as i32,
            self.y.floor() as i32,
            self.z.floor() as i32,
        )
    }

    pub fn chunk(self) -> ChunkPos {
        ChunkPos::from_block_coords(self.x, self.z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_unpack_positions() {
        for pos in [
            BlockPos::new(0, 0, 0),
            BlockPos::new(-1, -64, -1),
            BlockPos::new(33_554_431, 2047, -33_554_432),
            BlockPos::new(-30_000_000, 319, 30_000_000),
        ] {
            assert_eq!(BlockPos::unpack(pos.pack()), pos);
        }
        assert_eq!(BlockPos::new(-17, 5, 31).chunk(), ChunkPos::new(-2, 1));
    }

    #[test]
    fn directions() {
        for (i, d) in Direction::ALL.into_iter().enumerate() {
            assert_eq!(Direction::from_id(i as i32), Some(d));
            assert_eq!(d.opposite().opposite(), d);
            let [x, y, z] = d.normal();
            assert_eq!(d.opposite().normal(), [-x, -y, -z]);
        }
        assert_eq!(Direction::from_id(6), None);
        assert_eq!(Direction::from_id(-1), None);
        assert_eq!(
            BlockPos::new(1, 2, 3).relative(Direction::North),
            BlockPos::new(1, 2, 2)
        );
        let mut d = Direction::North;
        for _ in 0..4 {
            assert!(d.is_horizontal());
            d = d.clockwise();
        }
        assert_eq!(d, Direction::North);
        assert_eq!(Direction::West.clockwise(), Direction::North);
        assert_eq!(
            (
                Direction::Up.axis(),
                Direction::East.axis(),
                Direction::South.axis()
            ),
            ("y", "x", "z")
        );
        assert_eq!(Direction::Down.name(), "down");
    }
}
