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
