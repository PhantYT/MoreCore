use std::ops::Range;

/// Both runs are in original vector coordinates and nonempty. The caller has
/// already called the real predicate and supplies exactly two disjoint runs.
pub(super) fn extract_two_ordered<T>(
    values: &mut Vec<T>,
    first: Range<usize>,
    second: Range<usize>,
) -> Vec<T> {
    let count = first.len() + second.len();
    // Put both selected runs next to each other within the proved short span.
    // The following single drain then copies the long kept tail only once.
    values[first.end..second.end].rotate_right(second.len());
    values.drain(first.start..first.start + count).collect()
}

/// Only the narrow two-run shape where a long duplicate tail copy dominates.
/// Keep bulk-moving two drains for wider gaps/runs, dense or tail-end splits.
pub(super) fn use_extract_two<T>(len: usize, first: &Range<usize>, second: &Range<usize>) -> bool {
    std::mem::size_of::<T>() >= 2048
        && len - second.end >= 192
        && second.end - first.start <= 8
        && first.len() + second.len() <= 4
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn exact_order_original_allocation_and_no_extra_drop_for_every_two_run_mask() {
        struct Counted {
            id: usize,
            dropped: Rc<[Cell<u8>]>,
        }

        impl Drop for Counted {
            fn drop(&mut self) {
                let count = &self.dropped[self.id];
                count.set(count.get() + 1);
            }
        }

        for mask in 0..1u16 << 9 {
            let selected = |i| mask & (1u16 << i) != 0;
            let mut runs = Vec::new();
            for i in (0..9).filter(|&i| selected(i) && (i == 0 || !selected(i - 1))) {
                runs.push(i..(i..9).find(|&j| !selected(j)).unwrap_or(9));
            }
            let [first, second] = runs.as_slice() else {
                continue;
            };
            let dropped: Rc<[Cell<u8>]> = (0..9).map(|_| Cell::new(0)).collect();
            let mut input = Vec::with_capacity(32);
            input.extend((0..9).map(|id| Counted {
                id,
                dropped: dropped.clone(),
            }));
            let (pointer, cap) = (input.as_ptr(), input.capacity());
            let moved = extract_two_ordered(&mut input, first.clone(), second.clone());
            assert!(
                moved
                    .iter()
                    .map(|value| value.id)
                    .eq((0..9).filter(|&i| selected(i)))
            );
            assert!(
                input
                    .iter()
                    .map(|value| value.id)
                    .eq((0..9).filter(|&i| !selected(i)))
            );
            assert_eq!(input.as_ptr(), pointer);
            assert_eq!(input.capacity(), cap);
            assert!(dropped.iter().all(|count| count.get() == 0));
            drop(moved);
            for (id, count) in dropped.iter().enumerate() {
                assert_eq!(count.get(), u8::from(selected(id)));
            }
            drop(input);
            assert!(dropped.iter().all(|count| count.get() == 1));
        }
    }

    #[test]
    fn choice_is_narrow_at_each_threshold() {
        assert!(use_extract_two::<[u8; 2048]>(200, &(0..2), &(6..8)));
        assert!(!use_extract_two::<[u8; 2047]>(200, &(0..2), &(6..8)));
        assert!(!use_extract_two::<[u8; 2048]>(199, &(0..2), &(6..8)));
        assert!(!use_extract_two::<[u8; 2048]>(250, &(0..2), &(7..9)));
        assert!(!use_extract_two::<[u8; 2048]>(250, &(0..3), &(6..8)));
    }
}
