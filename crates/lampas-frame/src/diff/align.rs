use std::collections::HashMap;
use std::hash::Hash;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Matched { left: usize, right: usize },
    Removed(usize),
    Inserted(usize),
}

#[derive(Default)]
struct Occurrence {
    left: Option<usize>,
    left_count: u32,
    right: Option<usize>,
    right_count: u32,
}

const MYERS_LIMIT: usize = 1024;

pub(crate) fn align<T: Eq + Hash>(left: &[T], right: &[T]) -> Vec<Step> {
    let mut steps = Vec::with_capacity(left.len().max(right.len()));
    align_range(left, 0, left.len(), right, 0, right.len(), &mut steps);
    steps
}

fn align_range<T: Eq + Hash>(
    left: &[T],
    mut left_start: usize,
    mut left_end: usize,
    right: &[T],
    mut right_start: usize,
    mut right_end: usize,
    steps: &mut Vec<Step>,
) {
    while left_start < left_end && right_start < right_end && left[left_start] == right[right_start]
    {
        steps.push(Step::Matched {
            left: left_start,
            right: right_start,
        });
        left_start += 1;
        right_start += 1;
    }
    let mut suffix = Vec::new();
    while left_start < left_end
        && right_start < right_end
        && left[left_end - 1] == right[right_end - 1]
    {
        left_end -= 1;
        right_end -= 1;
        suffix.push(Step::Matched {
            left: left_end,
            right: right_end,
        });
    }
    if left_start == left_end {
        steps.extend((right_start..right_end).map(Step::Inserted));
    } else if right_start == right_end {
        steps.extend((left_start..left_end).map(Step::Removed));
    } else {
        let anchors = patience_anchors(left, left_start, left_end, right, right_start, right_end);
        if anchors.is_empty() {
            match myers(&left[left_start..left_end], &right[right_start..right_end]) {
                Some(local) => {
                    steps.extend(local.into_iter().map(|step| match step {
                        Step::Matched { left, right } => Step::Matched {
                            left: left + left_start,
                            right: right + right_start,
                        },
                        Step::Removed(left) => Step::Removed(left + left_start),
                        Step::Inserted(right) => Step::Inserted(right + right_start),
                    }));
                }
                None => {
                    steps.extend((left_start..left_end).map(Step::Removed));
                    steps.extend((right_start..right_end).map(Step::Inserted));
                }
            }
        } else {
            let mut cursor_left = left_start;
            let mut cursor_right = right_start;
            for (left_anchor, right_anchor) in anchors {
                align_range(
                    left,
                    cursor_left,
                    left_anchor,
                    right,
                    cursor_right,
                    right_anchor,
                    steps,
                );
                steps.push(Step::Matched {
                    left: left_anchor,
                    right: right_anchor,
                });
                cursor_left = left_anchor + 1;
                cursor_right = right_anchor + 1;
            }
            align_range(
                left,
                cursor_left,
                left_end,
                right,
                cursor_right,
                right_end,
                steps,
            );
        }
    }
    steps.extend(suffix.into_iter().rev());
}

fn patience_anchors<T: Eq + Hash>(
    left: &[T],
    left_start: usize,
    left_end: usize,
    right: &[T],
    right_start: usize,
    right_end: usize,
) -> Vec<(usize, usize)> {
    let mut occurrences: HashMap<&T, Occurrence> = HashMap::new();
    for (index, key) in left[left_start..left_end].iter().enumerate() {
        let entry = occurrences.entry(key).or_default();
        entry.left = Some(left_start + index);
        entry.left_count += 1;
    }
    for (index, key) in right[right_start..right_end].iter().enumerate() {
        let entry = occurrences.entry(key).or_default();
        entry.right = Some(right_start + index);
        entry.right_count += 1;
    }
    let mut pairs: Vec<(usize, usize)> = occurrences
        .values()
        .filter(|entry| entry.left_count == 1 && entry.right_count == 1)
        .filter_map(|entry| Some((entry.left?, entry.right?)))
        .collect();
    pairs.sort_unstable();
    if pairs.is_empty() {
        return pairs;
    }
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; pairs.len()];
    for (index, pair) in pairs.iter().enumerate() {
        let position = tails.partition_point(|&tail| pairs[tail].1 < pair.1);
        if position > 0 {
            previous[index] = Some(tails[position - 1]);
        }
        if position == tails.len() {
            tails.push(index);
        } else {
            tails[position] = index;
        }
    }
    let mut anchors = Vec::new();
    let mut cursor = tails.last().copied();
    while let Some(index) = cursor {
        anchors.push(pairs[index]);
        cursor = previous[index];
    }
    anchors.reverse();
    anchors
}

fn myers<T: Eq>(left: &[T], right: &[T]) -> Option<Vec<Step>> {
    let left_len = left.len();
    let right_len = right.len();
    let max = left_len + right_len;
    let limit = max.min(MYERS_LIMIT);
    let offset = max as isize;
    let mut farthest = vec![0isize; 2 * max + 1];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    'search: for distance in 0..=limit {
        let reach = distance as isize;
        let mut snapshot = Vec::with_capacity(distance + 1);
        for diagonal in (-reach..=reach).step_by(2) {
            let index = (offset + diagonal) as usize;
            let mut x = if diagonal == -reach
                || (diagonal != reach && farthest[index - 1] < farthest[index + 1])
            {
                farthest[index + 1]
            } else {
                farthest[index - 1] + 1
            };
            let mut y = x - diagonal;
            while (x as usize) < left_len
                && (y as usize) < right_len
                && left[x as usize] == right[y as usize]
            {
                x += 1;
                y += 1;
            }
            farthest[index] = x;
            snapshot.push(x);
            if x as usize >= left_len && y as usize >= right_len {
                trace.push(snapshot);
                found = Some(distance);
                break 'search;
            }
        }
        trace.push(snapshot);
    }
    let distance = found?;
    let mut steps = Vec::with_capacity(left_len + right_len);
    let mut x = left_len as isize;
    let mut y = right_len as isize;
    for depth in (1..=distance).rev() {
        let previous = &trace[depth - 1];
        let reach = depth as isize;
        let diagonal = x - y;
        let prior = |candidate: isize| -> isize {
            if candidate < -reach + 1 || candidate > reach - 1 {
                return 0;
            }
            let index = (candidate + reach - 1) / 2;
            previous.get(index as usize).copied().unwrap_or(0)
        };
        let from_above =
            diagonal == -reach || (diagonal != reach && prior(diagonal - 1) < prior(diagonal + 1));
        let prior_diagonal = if from_above {
            diagonal + 1
        } else {
            diagonal - 1
        };
        let prior_x = prior(prior_diagonal);
        let prior_y = prior_x - prior_diagonal;
        while x > prior_x && y > prior_y {
            x -= 1;
            y -= 1;
            steps.push(Step::Matched {
                left: x as usize,
                right: y as usize,
            });
        }
        if x == prior_x {
            y -= 1;
            steps.push(Step::Inserted(y as usize));
        } else {
            x -= 1;
            steps.push(Step::Removed(x as usize));
        }
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        steps.push(Step::Matched {
            left: x as usize,
            right: y as usize,
        });
    }
    while x > 0 {
        x -= 1;
        steps.push(Step::Removed(x as usize));
    }
    while y > 0 {
        y -= 1;
        steps.push(Step::Inserted(y as usize));
    }
    steps.reverse();
    Some(steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matched(left: usize, right: usize) -> Step {
        Step::Matched { left, right }
    }

    #[test]
    fn align_matches_identical_sequences() {
        let sequence = ["a", "b", "c"];
        assert_eq!(
            align(&sequence, &sequence),
            vec![matched(0, 0), matched(1, 1), matched(2, 2)]
        );
    }

    #[test]
    fn align_reports_inserted_and_removed_events_without_shifting_matches() {
        assert_eq!(
            align(&["a", "b"], &["a", "x", "b"]),
            vec![matched(0, 0), Step::Inserted(1), matched(1, 2)]
        );
        assert_eq!(
            align(&["a", "x", "b"], &["a", "b"]),
            vec![matched(0, 0), Step::Removed(1), matched(2, 1)]
        );
    }

    #[test]
    fn align_handles_moved_and_repeated_events() {
        let steps = align(&["a", "b", "c"], &["a", "c", "b"]);
        let matches = steps
            .iter()
            .filter(|step| matches!(step, Step::Matched { .. }))
            .count();
        assert_eq!(matches, 2);
        assert_eq!(
            steps
                .iter()
                .filter(|step| matches!(step, Step::Removed(_)))
                .count(),
            1
        );
        assert_eq!(
            steps
                .iter()
                .filter(|step| matches!(step, Step::Inserted(_)))
                .count(),
            1
        );
        let repeated = align(&["d", "d", "d"], &["d", "d"]);
        assert_eq!(
            repeated,
            vec![matched(0, 0), matched(1, 1), Step::Removed(2)]
        );
        let alternating = align(&["a", "b", "a", "b"], &["b", "a", "b", "a"]);
        assert_eq!(
            alternating
                .iter()
                .filter(|step| matches!(step, Step::Matched { .. }))
                .count(),
            3
        );
    }

    #[test]
    fn align_conserves_every_index_in_order() {
        let left = ["a", "b", "c", "d", "a", "e"];
        let right = ["x", "a", "c", "d", "b", "a", "e", "y"];
        let steps = align(&left, &right);
        let mut left_cursor = 0;
        let mut right_cursor = 0;
        for step in steps {
            match step {
                Step::Matched {
                    left: left_index,
                    right: right_index,
                } => {
                    assert_eq!(left_index, left_cursor);
                    assert_eq!(right_index, right_cursor);
                    assert_eq!(left[left_index], right[right_index]);
                    left_cursor += 1;
                    right_cursor += 1;
                }
                Step::Removed(index) => {
                    assert_eq!(index, left_cursor);
                    left_cursor += 1;
                }
                Step::Inserted(index) => {
                    assert_eq!(index, right_cursor);
                    right_cursor += 1;
                }
            }
        }
        assert_eq!(left_cursor, left.len());
        assert_eq!(right_cursor, right.len());
    }

    #[test]
    fn align_falls_back_when_edit_distance_exceeds_myers_limit() {
        let left: Vec<u32> = (0..(MYERS_LIMIT as u32 + 64)).collect();
        let right: Vec<u32> = (0..(MYERS_LIMIT as u32 + 64))
            .map(|value| value + 10_000)
            .collect();
        let steps = align(&left, &right);
        assert_eq!(steps.len(), left.len() + right.len());
        assert!(
            steps
                .iter()
                .all(|step| !matches!(step, Step::Matched { .. }))
        );
    }
}
