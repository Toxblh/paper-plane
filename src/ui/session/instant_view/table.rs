//! Placement of table cells with column and row spans on a grid.

/// Where a cell goes on the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placement {
    pub(crate) column: i32,
    pub(crate) row: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

/// Places the cells of a table given as rows of `(colspan, rowspan)`, the way
/// HTML tables do: each cell takes the first free column of its row, and a
/// cell spanning rows blocks its columns in the rows below. Spans below 1
/// count as 1.
pub(crate) fn place_cells(rows: &[Vec<(i32, i32)>]) -> Vec<Vec<Placement>> {
    let mut occupied = std::collections::HashSet::new();
    let mut result = Vec::with_capacity(rows.len());
    for (row_index, row) in rows.iter().enumerate() {
        let row_index = row_index as i32;
        let mut column = 0;
        let mut placements = Vec::with_capacity(row.len());
        for (colspan, rowspan) in row {
            let width = (*colspan).clamp(1, 1000);
            let height = (*rowspan).clamp(1, 1000);
            while occupied.contains(&(column, row_index)) {
                column += 1;
            }
            for dx in 0..width {
                for dy in 0..height {
                    occupied.insert((column + dx, row_index + dy));
                }
            }
            placements.push(Placement {
                column,
                row: row_index,
                width,
                height,
            });
            column += width;
        }
        result.push(placements);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(rows: &[Vec<(i32, i32)>]) -> Vec<Vec<i32>> {
        place_cells(rows)
            .into_iter()
            .map(|row| row.into_iter().map(|cell| cell.column).collect())
            .collect()
    }

    #[test]
    fn plain_tables_fill_left_to_right() {
        assert_eq!(
            columns(&[vec![(1, 1), (1, 1)], vec![(1, 1), (1, 1)]]),
            [[0, 1], [0, 1]]
        );
    }

    #[test]
    fn column_spans_shift_the_following_cells() {
        assert_eq!(columns(&[vec![(2, 1), (1, 1)]]), [[0, 2]]);
    }

    #[test]
    fn row_spans_block_the_rows_below() {
        // The first cell spans two rows, so the second row starts at column 1.
        assert_eq!(
            columns(&[vec![(1, 2), (1, 1)], vec![(1, 1)], vec![(1, 1)]]),
            [vec![0, 1], vec![1], vec![0]]
        );
    }

    #[test]
    fn a_span_in_the_middle_is_skipped_over() {
        assert_eq!(
            columns(&[vec![(1, 1), (1, 2), (1, 1)], vec![(1, 1), (1, 1)]]),
            [vec![0, 1, 2], vec![0, 2]]
        );
    }

    #[test]
    fn invalid_spans_count_as_one() {
        let placed = place_cells(&[vec![(0, -3)]]);
        assert_eq!(
            placed[0][0],
            Placement {
                column: 0,
                row: 0,
                width: 1,
                height: 1
            }
        );
    }
}
