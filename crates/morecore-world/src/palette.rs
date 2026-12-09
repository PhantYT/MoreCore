//! Paletted containers: compact storage for the block states (4096) and biomes (64) of a section.
//!
//! In memory a container is either one value for every entry, indices into a palette packed with the
//! smallest width that fits (1–8 bits; vanilla layout: entries never span two longs, entry 0 in the
//! low bits of long 0), or raw `u16` values once more than 256 distinct values are present. When the
//! width matches what a client or Anvil expects (4–8 bits for block states), the packed longs are
//! written as they are; other widths are repacked by [`crate::net`].

/// Largest palette kept before switching to raw values.
pub const MAX_PALETTE: usize = 256;

/// `N` values of type `u16` (canonical block state ids or biome ids).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PalettedContainer<const N: usize> {
    repr: Repr<N>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Repr<const N: usize> {
    Single(u16),
    Packed(Packed),
    Direct(Box<[u16; N]>),
}

/// Entries per long and the multiplier that divides an index by it: `i / per_long ==
/// (i * magic) >> 32` exactly for every index below 2^16 (the error term stays below `1 / per_long`).
const fn layout(bits: u32) -> (usize, u64) {
    let per_long = 64 / bits as u64;
    (per_long as usize, (1u64 << 32).div_ceil(per_long))
}

const LAYOUTS: [(usize, u64); 17] = {
    let mut t = [(0usize, 0u64); 17];
    let mut b = 1;
    while b <= 16 {
        t[b] = layout(b as u32);
        b += 1;
    }
    t
};

/// Number of longs holding `entries` values of `bits` each.
pub const fn longs_for(entries: usize, bits: u32) -> usize {
    entries.div_ceil(64 / bits as usize)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Packed {
    bits: u8,
    palette: Vec<u16>,
    data: Box<[u64]>,
}

impl Packed {
    fn new(bits: u8, palette: Vec<u16>, entries: usize) -> Self {
        debug_assert!((1..=8).contains(&bits));
        Self {
            bits,
            palette,
            data: vec![0; longs_for(entries, bits as u32)].into_boxed_slice(),
        }
    }

    #[inline]
    fn capacity(&self) -> usize {
        1 << self.bits
    }

    #[inline]
    fn locate(&self, i: usize) -> (usize, u32) {
        let (per_long, magic) = LAYOUTS[self.bits as usize];
        let long = ((i as u64 * magic) >> 32) as usize;
        (long, ((i - long * per_long) * self.bits as usize) as u32)
    }

    #[inline]
    fn index(&self, i: usize) -> usize {
        let (long, offset) = self.locate(i);
        ((self.data[long] >> offset) & ((1u64 << self.bits) - 1)) as usize
    }

    #[inline]
    fn set_index(&mut self, i: usize, idx: usize) {
        let (long, offset) = self.locate(i);
        let mask = ((1u64 << self.bits) - 1) << offset;
        let cell = &mut self.data[long];
        *cell = (*cell & !mask) | ((idx as u64) << offset);
    }

    fn widened(&self, entries: usize) -> Packed {
        let mut p = Packed::new(self.bits + 1, self.palette.clone(), entries);
        for i in 0..entries {
            p.set_index(i, self.index(i));
        }
        p
    }
}

/// Reads entry `i` of a packed long array with `bits` per entry (vanilla layout).
#[inline]
pub fn packed_get(data: &[u64], bits: u32, i: usize) -> u64 {
    let (per_long, magic) = LAYOUTS[bits as usize];
    let long = ((i as u64 * magic) >> 32) as usize;
    let offset = (i - long * per_long) as u32 * bits;
    (data[long] >> offset) & ((1u64 << bits) - 1)
}

/// Packs `values` with `bits` per entry (vanilla layout) and passes each finished long to `emit`.
pub fn pack_with(bits: u32, values: impl Iterator<Item = u64>, mut emit: impl FnMut(u64)) {
    let per_long = 64 / bits;
    let (mut cur, mut n) = (0u64, 0u32);
    for v in values {
        cur |= v << (n * bits);
        n += 1;
        if n == per_long {
            emit(cur);
            cur = 0;
            n = 0;
        }
    }
    if n > 0 {
        emit(cur);
    }
}

/// Smallest width (1–8 bits) whose palette holds `len` entries (`len` ≤ [`MAX_PALETTE`]).
fn bits_for(len: usize) -> u8 {
    (usize::BITS - len.saturating_sub(1).leading_zeros()).max(1) as u8
}

/// Read-only view of a container's representation (used by network encoders).
#[derive(Clone, Copy, Debug)]
pub enum View<'a, const N: usize> {
    Single(u16),
    /// `data` holds palette indices, `bits` per entry, entry 0 in the low bits of long 0.
    Packed {
        bits: u32,
        palette: &'a [u16],
        data: &'a [u64],
    },
    Direct(&'a [u16; N]),
}

impl<const N: usize> PalettedContainer<N> {
    /// Every entry is `value`.
    pub const fn new(value: u16) -> Self {
        Self {
            repr: Repr::Single(value),
        }
    }

    /// Builds a container from raw values, choosing the most compact representation.
    pub fn from_values(values: &[u16; N]) -> Self {
        let mut c = Self {
            repr: Repr::Direct(Box::new(*values)),
        };
        c.compact();
        c
    }

    #[inline]
    pub fn get(&self, i: usize) -> u16 {
        match &self.repr {
            Repr::Single(v) => *v,
            Repr::Packed(p) => p.palette[p.index(i)],
            Repr::Direct(d) => d[i],
        }
    }

    /// Sets entry `i` and returns the previous value.
    pub fn set(&mut self, i: usize, value: u16) -> u16 {
        match &mut self.repr {
            Repr::Single(v) => {
                let old = *v;
                if old != value {
                    let mut p = Packed::new(1, vec![old, value], N);
                    p.set_index(i, 1);
                    self.repr = Repr::Packed(p);
                }
                old
            }
            Repr::Packed(p) => {
                let old = p.palette[p.index(i)];
                if old == value {
                    return old;
                }
                let idx = match p.palette.iter().position(|&v| v == value) {
                    Some(idx) => idx,
                    None if p.palette.len() < p.capacity() => {
                        p.palette.push(value);
                        p.palette.len() - 1
                    }
                    None if p.bits < 8 => {
                        *p = p.widened(N);
                        p.palette.push(value);
                        p.palette.len() - 1
                    }
                    None => {
                        let mut raw = Box::new([0u16; N]);
                        for (j, slot) in raw.iter_mut().enumerate() {
                            *slot = p.palette[p.index(j)];
                        }
                        raw[i] = value;
                        self.repr = Repr::Direct(raw);
                        return old;
                    }
                };
                p.set_index(i, idx);
                old
            }
            Repr::Direct(d) => std::mem::replace(&mut d[i], value),
        }
    }

    /// Sets every entry to `value`.
    pub fn fill(&mut self, value: u16) {
        self.repr = Repr::Single(value);
    }

    /// The value if every entry is the same (only detected for the single-value representation;
    /// call [`compact`](Self::compact) first for an exact answer).
    pub fn single(&self) -> Option<u16> {
        match self.repr {
            Repr::Single(v) => Some(v),
            _ => None,
        }
    }

    pub fn view(&self) -> View<'_, N> {
        match &self.repr {
            Repr::Single(v) => View::Single(*v),
            Repr::Packed(p) => View::Packed {
                bits: p.bits as u32,
                palette: &p.palette,
                data: &p.data,
            },
            Repr::Direct(d) => View::Direct(d),
        }
    }

    /// Calls `f(value, count)` for each distinct palette value (values not present may be reported
    /// with a count of 0 until [`compact`](Self::compact) runs).
    pub fn for_each_count(&self, mut f: impl FnMut(u16, usize)) {
        match &self.repr {
            Repr::Single(v) => f(*v, N),
            Repr::Packed(p) => {
                let mut counts = vec![0usize; p.palette.len()];
                for i in 0..N {
                    counts[p.index(i)] += 1;
                }
                for (v, c) in p.palette.iter().zip(counts) {
                    f(*v, c);
                }
            }
            Repr::Direct(d) => {
                let mut sorted = d.to_vec();
                sorted.sort_unstable();
                let mut i = 0;
                while i < sorted.len() {
                    let v = sorted[i];
                    let start = i;
                    while i < sorted.len() && sorted[i] == v {
                        i += 1;
                    }
                    f(v, i - start);
                }
            }
        }
    }

    /// Drops unused palette entries and picks the smallest representation.
    pub fn compact(&mut self) {
        let values: Vec<u16> = match &self.repr {
            Repr::Single(_) => return,
            Repr::Packed(p) => (0..N).map(|i| p.palette[p.index(i)]).collect(),
            Repr::Direct(d) => d.to_vec(),
        };
        let mut palette: Vec<u16> = Vec::new();
        let mut indices = vec![0u16; N];
        // Small palettes are the common case: linear search beats hashing here.
        let mut lookup: Option<std::collections::HashMap<u16, u16>> = None;
        for (i, &v) in values.iter().enumerate() {
            let idx = if let Some(map) = &mut lookup {
                *map.entry(v).or_insert_with(|| {
                    palette.push(v);
                    (palette.len() - 1) as u16
                })
            } else if let Some(p) = palette.iter().position(|&x| x == v) {
                p as u16
            } else {
                palette.push(v);
                if palette.len() > 32 {
                    lookup = Some(palette.iter().enumerate().map(|(i, &v)| (v, i as u16)).collect());
                }
                (palette.len() - 1) as u16
            };
            indices[i] = idx;
            if palette.len() > MAX_PALETTE {
                break;
            }
        }
        self.repr = if palette.len() == 1 {
            Repr::Single(palette[0])
        } else if palette.len() > MAX_PALETTE {
            let mut raw = Box::new([0u16; N]);
            raw.copy_from_slice(&values);
            Repr::Direct(raw)
        } else {
            let mut p = Packed::new(bits_for(palette.len()), palette, N);
            for (i, idx) in indices.iter().enumerate() {
                p.set_index(i, *idx as usize);
            }
            Repr::Packed(p)
        };
    }

    /// Approximate heap bytes used.
    pub fn heap_size(&self) -> usize {
        match &self.repr {
            Repr::Single(_) => 0,
            Repr::Packed(p) => p.palette.capacity() * 2 + p.data.len() * 8,
            Repr::Direct(_) => N * 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_division_is_exact() {
        for bits in 1..=16u32 {
            let (per_long, magic) = LAYOUTS[bits as usize];
            assert_eq!(per_long, 64 / bits as usize);
            for i in 0..65536u64 {
                assert_eq!((i * magic) >> 32, i / per_long as u64, "bits={bits} i={i}");
            }
        }
    }

    #[test]
    fn exact_widths() {
        assert_eq!(bits_for(1), 1);
        assert_eq!(bits_for(2), 1);
        assert_eq!(bits_for(3), 2);
        assert_eq!(bits_for(16), 4);
        assert_eq!(bits_for(17), 5);
        assert_eq!(bits_for(256), 8);
        assert_eq!(longs_for(4096, 5), 342);
        assert_eq!(longs_for(4096, 15), 1024);
        assert_eq!(longs_for(64, 3), 4);
    }

    #[test]
    fn grows_through_all_widths_and_back() {
        let mut c = PalettedContainer::<4096>::new(0);
        assert_eq!(c.heap_size(), 0);
        for i in 0..4096 {
            c.set(i, (i % 300) as u16);
        }
        assert!(matches!(c.view(), View::Direct(_)));
        for i in 0..4096 {
            assert_eq!(c.get(i), (i % 300) as u16);
        }
        for i in 0..4096 {
            c.set(i, (i % 3) as u16 + 7);
        }
        c.compact();
        match c.view() {
            View::Packed { bits, palette, .. } => {
                assert_eq!(bits, 2);
                assert_eq!(palette.len(), 3);
            }
            other => panic!("unexpected {other:?}"),
        }
        for i in 0..4096 {
            assert_eq!(c.get(i), (i % 3) as u16 + 7);
        }
        c.fill(5);
        assert_eq!(c.single(), Some(5));
    }

    #[test]
    fn every_width_round_trips() {
        for distinct in [2usize, 3, 4, 5, 16, 17, 255, 256, 257] {
            let mut c = PalettedContainer::<4096>::new(1000);
            for i in 0..4096 {
                c.set(i, (i % distinct) as u16);
            }
            for i in (0..4096).rev() {
                assert_eq!(c.get(i), (i % distinct) as u16, "distinct={distinct} i={i}");
            }
            let before: Vec<u16> = (0..4096).map(|i| c.get(i)).collect();
            c.compact();
            let after: Vec<u16> = (0..4096).map(|i| c.get(i)).collect();
            assert_eq!(before, after);
        }
    }

    #[test]
    fn set_returns_old_value_and_counts() {
        let mut c = PalettedContainer::<64>::new(3);
        assert_eq!(c.set(10, 4), 3);
        assert_eq!(c.set(10, 4), 4);
        assert_eq!(c.set(11, 5), 3);
        let mut counts = Vec::new();
        c.for_each_count(|v, n| counts.push((v, n)));
        counts.sort();
        assert_eq!(counts, [(3, 62), (4, 1), (5, 1)]);
        let values: [u16; 64] = std::array::from_fn(|i| c.get(i));
        assert_eq!(PalettedContainer::from_values(&values), {
            let mut d = c.clone();
            d.compact();
            d
        });
    }

    #[test]
    fn biome_sized_container_never_goes_direct_below_64_values() {
        let mut c = PalettedContainer::<64>::new(0);
        for i in 0..64 {
            c.set(i, i as u16 + 1);
        }
        // 65 palette entries (the initial 0 stays until compaction): 7 bits.
        assert!(matches!(c.view(), View::Packed { bits: 7, .. }));
        for i in 0..64 {
            assert_eq!(c.get(i), i as u16 + 1);
        }
    }
}
