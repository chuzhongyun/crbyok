//! Bounded top-k selection.
//!
//! Ranking a whole corpus to return five results costs `O(n log n)` per query
//! and grows with the index instead of the request. Selecting the first `k`
//! positions in place is `O(n)` on average, and only those `k` entries are
//! sorted, so query cost follows `top_k`, not repository size.

use std::cmp::Ordering;

/// Keeps the `limit` best items of `items` and sorts them best-first.
///
/// `compare` orders two items the same way the final output should be sorted:
/// `Ordering::Less` means the left item ranks first. The returned slice is
/// `items` after truncation; the caller keeps ownership.
pub(crate) fn top_k_by<T>(
    items: &mut Vec<T>,
    limit: usize,
    mut compare: impl FnMut(&T, &T) -> Ordering,
) {
    let limit = limit.min(items.len());
    if limit == 0 {
        items.clear();
        return;
    }
    if limit < items.len() {
        // After this call the first `limit` positions hold every item that
        // ranks before the item at `limit`, in arbitrary order.
        items.select_nth_unstable_by(limit, &mut compare);
        items.truncate(limit);
    }
    items.sort_unstable_by(compare);
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use super::top_k_by;

    fn descending(left: &i32, right: &i32) -> Ordering {
        right.cmp(left)
    }

    #[test]
    fn keeps_the_best_entries_in_order() {
        let mut values = vec![3, 1, 4, 1, 5, 9, 2, 6];
        top_k_by(&mut values, 3, descending);
        assert_eq!(values, vec![9, 6, 5]);
    }

    #[test]
    fn a_limit_at_or_above_the_length_sorts_everything() {
        let mut values = vec![2, 1];
        top_k_by(&mut values, 10, descending);
        assert_eq!(values, vec![2, 1]);
    }

    #[test]
    fn a_zero_limit_keeps_nothing() {
        let mut values = vec![1, 2, 3];
        top_k_by(&mut values, 0, descending);
        assert!(values.is_empty());
    }

    #[test]
    fn equal_items_keep_a_stable_tie_break_from_the_comparator() {
        let mut values = vec![(1, 0), (1, 1), (0, 2)];
        top_k_by(&mut values, 2, |left, right| {
            right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1))
        });
        assert_eq!(values, vec![(1, 0), (1, 1)]);
    }
}
