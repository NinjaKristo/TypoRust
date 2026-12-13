//! Bricklayer (masonry) layout for the Cards view.
//!
//! Each font family becomes a card listing its typefaces. Cards are placed
//! left to right into the shortest column, so lower cards move up and no
//! empty rows remain. A family taller than the visible area is split into
//! continuation cards placed in the column to the right.

/// One placed card.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// Index of the family (group) this card shows.
    pub group: usize,
    /// Rows of that group shown on this card: `row_start..row_end`.
    pub row_start: usize,
    pub row_end: usize,
    /// True for the second and later cards of a split family.
    pub continued: bool,
    pub col: usize,
    pub y: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Metrics {
    pub cols: usize,
    pub row_h: f32,
    pub header_h: f32,
    /// Inner padding at the top and bottom of a card (each).
    pub pad: f32,
    /// Vertical gap between cards.
    pub gap: f32,
    /// Tallest allowed card (usually the visible height); larger families split.
    pub max_card_h: f32,
}

impl Metrics {
    pub fn card_h(&self, rows: usize) -> f32 {
        self.header_h + self.pad * 2.0 + rows as f32 * self.row_h
    }

    pub fn max_rows(&self) -> usize {
        (((self.max_card_h - self.header_h - self.pad * 2.0) / self.row_h).floor() as usize).max(1)
    }
}

fn shortest(col_h: &[f32]) -> usize {
    let mut best = 0;
    for (i, h) in col_h.iter().enumerate() {
        if *h < col_h[best] - 0.01 {
            best = i;
        }
    }
    best
}

/// Lay out groups with `rows[i]` typefaces each. Returns the cards and the
/// total content height.
pub fn masonry(rows: &[usize], m: &Metrics) -> (Vec<Card>, f32) {
    let cols = m.cols.max(1);
    let mut col_h = vec![0.0f32; cols];
    let mut cards = Vec::new();
    let max_rows = m.max_rows();
    for (g, &n) in rows.iter().enumerate() {
        if n == 0 {
            continue;
        }
        let mut start = 0;
        let mut prev_col: Option<usize> = None;
        while start < n {
            let end = (start + max_rows).min(n);
            let h = m.card_h(end - start);
            let col = match prev_col {
                // Continuation: the column to the right of the full card.
                Some(c) if c + 1 < cols => c + 1,
                _ => shortest(&col_h),
            };
            let y = col_h[col];
            col_h[col] = y + h + m.gap;
            cards.push(Card { group: g, row_start: start, row_end: end, continued: start > 0, col, y, h });
            prev_col = Some(col);
            start = end;
        }
    }
    let total = col_h.iter().cloned().fold(0.0, f32::max);
    (cards, total)
}

/// Equal-size grid used by the Categories view: `(col, row)` of item `i`.
pub fn grid_pos(i: usize, cols: usize) -> (usize, usize) {
    let cols = cols.max(1);
    (i % cols, i / cols)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(cols: usize, max_card_h: f32) -> Metrics {
        Metrics { cols, row_h: 10.0, header_h: 20.0, pad: 0.0, gap: 0.0, max_card_h }
    }

    #[test]
    fn first_row_goes_left_to_right() {
        let (c, _) = masonry(&[1, 1, 1], &m(3, 1000.0));
        assert_eq!(c.iter().map(|c| c.col).collect::<Vec<_>>(), vec![0, 1, 2]);
        assert!(c.iter().all(|c| c.y == 0.0));
    }

    #[test]
    fn lower_cards_fill_the_shortest_column() {
        // A tall, B short, C short: C goes under B (column 1), not under A.
        let (c, total) = masonry(&[10, 1, 1], &m(2, 1000.0));
        assert_eq!((c[2].col, c[2].y), (1, 30.0));
        assert_eq!(total, 120.0);
    }

    #[test]
    fn tall_family_splits_into_card_to_the_right() {
        // max 5 rows per card: 12 rows -> 5 + 5 + 2, placed in columns 0,1,2.
        let (c, _) = masonry(&[12], &m(3, 70.0));
        assert_eq!(c.len(), 3);
        assert_eq!(c.iter().map(|c| (c.col, c.row_start, c.row_end, c.continued)).collect::<Vec<_>>(), vec![(0, 0, 5, false), (1, 5, 10, true), (2, 10, 12, true)]);
    }

    #[test]
    fn split_in_last_column_wraps_to_shortest() {
        let (c, _) = masonry(&[1, 8], &m(2, 70.0));
        // family 1 starts in column 1, continues in shortest (column 0).
        assert_eq!((c[1].col, c[2].col), (1, 0));
    }

    #[test]
    fn grid_positions() {
        assert_eq!(grid_pos(4, 3), (1, 1));
    }
}
