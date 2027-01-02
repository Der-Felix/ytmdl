use std::collections::BTreeSet;

// Keep the four byte bands and wrapping arithmetic compatible with the
// existing inverted index. A candidate still needs a full comparison.
pub(super) fn buckets(words: &[u32]) -> Vec<i32> {
    let mut keys = BTreeSet::new();
    for window in words.windows(4) {
        for shift in [0, 8, 16, 24] {
            let hash = window.iter().fold(2166136261_u32, |h, w| {
                (h ^ ((w >> shift) & 255)).wrapping_mul(16777619)
            });
            keys.insert((hash & 0x7fff_ffff) as i32);
        }
    }
    keys.into_iter().take(128).collect()
}

pub(super) fn usable(words: &[u32]) -> bool {
    (120..=1200).contains(&words.len()) && words.iter().collect::<BTreeSet<_>>().len() > 20
}

pub(super) fn similarity(a: &[u32], b: &[u32]) -> f64 {
    if !usable(a) || !usable(b) {
        return 0.0;
    }
    let mut best = 0.0_f64;
    let min_overlap = 120.max((85 * a.len().max(b.len())).div_ceil(100));
    for offset in -40_i32..=40 {
        let left = &a[offset.max(0) as usize..];
        let right = &b[(-offset).max(0) as usize..];
        let overlap = left.len().min(right.len());
        if overlap < min_overlap {
            continue;
        }
        let distance: u32 = left
            .iter()
            .zip(right)
            .map(|(x, y)| (x ^ y).count_ones())
            .sum();
        best = best.max(1.0 - f64::from(distance) / (overlap * 32) as f64);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_shift_and_noise() {
        let a: Vec<_> = (0..500_u32).map(|i| i.wrapping_mul(2654435761)).collect();
        let mut b = vec![0; 5];
        b.extend(a.iter().map(|w| w ^ 1));
        assert!(similarity(&a, &b) > 0.96);
        assert!(similarity(&a, &b[..390]) < 0.92);
        assert_eq!(similarity(&a[..80], &a[..80]), 0.);
        assert_eq!(similarity(&[0; 500], &[0; 500]), 0.);
        assert_eq!(buckets(&a).len(), 128);
        assert_eq!(buckets(&[0; 4]), vec![1268118805]);
    }
}
