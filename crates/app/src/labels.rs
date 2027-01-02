//! Which button labels a toolbar shows when space is short. A tier says how long a label survives: tier 3 goes first, tier 1 last.
//! A level says how much has been dropped: 0 = all labels, 1 = no tier 3, 2 = no tiers 3 and 2, 3 = icons only.

/// Level with every label.
pub const ALL: usize = 0;
/// Level with icons only.
pub const ICONS: usize = 3;
/// Number of levels.
pub const LEVELS: usize = 4;

/// Whether a label of `tier` (1 to 3) is shown at `level`.
pub fn shows(level: usize, tier: u8) -> bool {
    level + usize::from(tier) <= ICONS
}

/// The level to use: the first (fewest hidden tiers) whose width fits in `available`, else icons only.
/// `widths[level]` is the width the toolbar needs at that level. A pure function of one frame's measurements, so it cannot oscillate.
pub fn pick(available: f32, widths: &[f32; LEVELS]) -> usize {
    // half a pixel of slack for rounding in layout
    widths
        .iter()
        .position(|w| *w <= available + 0.5)
        .unwrap_or(ICONS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_drop_from_three_to_one() {
        let shown = |l| [1, 2, 3].map(|t| shows(l, t));
        assert_eq!(shown(0), [true, true, true]);
        assert_eq!(shown(1), [true, true, false]);
        assert_eq!(shown(2), [true, false, false]);
        assert_eq!(shown(ICONS), [false, false, false]);
    }

    #[test]
    fn picks_the_fewest_hidden_tiers_that_fit() {
        let w = [400.0, 300.0, 200.0, 100.0];
        for (avail, level) in [
            (1000.0, 0),
            (400.0, 0),
            (399.0, 1),
            (300.0, 1),
            (299.0, 2),
            (200.0, 2),
            (199.0, 3),
            (100.0, 3),
            (10.0, 3),
        ] {
            assert_eq!(pick(avail, &w), level, "available {avail}");
        }
    }

    #[test]
    fn equal_widths_keep_the_labels() {
        // a toolbar with no tier 3 button needs the same width at level 0 and 1
        assert_eq!(pick(300.0, &[300.0, 300.0, 200.0, 100.0]), 0);
    }
}
