//! Longest-matching-block comparison, the part of Python's difflib that Lokalschrift relies on.

/// Total length of the matching blocks between two sequences.
pub fn matching_size<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut stack = vec![(0, a.len(), 0, b.len())];
    let mut total = 0;
    while let Some((a_low, a_high, b_low, b_high)) = stack.pop() {
        let (best_a, best_b, size) = longest_match(a, a_low, a_high, b, b_low, b_high);
        if size > 0 {
            total += size;
            stack.push((a_low, best_a, b_low, best_b));
            stack.push((best_a + size, a_high, best_b + size, b_high));
        }
    }
    total
}

fn longest_match<T: PartialEq>(
    a: &[T],
    a_low: usize,
    a_high: usize,
    b: &[T],
    b_low: usize,
    b_high: usize,
) -> (usize, usize, usize) {
    let (mut best_a, mut best_b, mut best_size) = (a_low, b_low, 0);
    let mut previous = vec![0usize; b_high - b_low + 1];
    let mut current = vec![0usize; b_high - b_low + 1];
    for (i, a_item) in a.iter().enumerate().take(a_high).skip(a_low) {
        for (j, b_item) in b.iter().enumerate().take(b_high).skip(b_low) {
            let slot = j - b_low + 1;
            current[slot] = if a_item == b_item {
                previous[slot - 1] + 1
            } else {
                0
            };
            if current[slot] > best_size {
                best_size = current[slot];
                best_a = i + 1 - best_size;
                best_b = j + 1 - best_size;
            }
        }
        std::mem::swap(&mut previous, &mut current);
        current.fill(0);
    }
    (best_a, best_b, best_size)
}

/// Similarity from 0 to 1, as `difflib.SequenceMatcher.ratio()` computes it.
pub fn ratio<T: PartialEq>(a: &[T], b: &[T]) -> f64 {
    let length = a.len() + b.len();
    if length == 0 {
        return 1.0;
    }
    2.0 * matching_size(a, b) as f64 / length as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python_results() {
        let a: Vec<char> = "abcd".chars().collect();
        let b: Vec<char> = "bcde".chars().collect();
        assert_eq!(matching_size(&a, &b), 3);
        assert!((ratio(&a, &b) - 0.75).abs() < 1e-9);
        assert_eq!(ratio::<char>(&[], &[]), 1.0);
        assert_eq!(matching_size(&["a", "b", "x", "c"], &["a", "b", "c"]), 3);
    }
}
