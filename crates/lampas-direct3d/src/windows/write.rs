const MERGE_GAP: usize = 64;

pub(super) fn collect_changes(previous: &mut [u8], current: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let length = previous.len().min(current.len());
    let mut ranges = Vec::new();
    let mut index = 0usize;
    while index < length {
        if previous[index] == current[index] {
            index += 1;
            continue;
        }
        let start = index;
        let mut last_difference = index;
        index += 1;
        while index < length {
            if previous[index] != current[index] {
                last_difference = index;
                index += 1;
                continue;
            }
            let run_start = index;
            while index < length && previous[index] == current[index] {
                index += 1;
            }
            if index >= length || index - run_start >= MERGE_GAP {
                break;
            }
        }
        let end = last_difference + 1;
        previous[start..end].copy_from_slice(&current[start..end]);
        ranges.push((start as u64, current[start..end].to_vec()));
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::collect_changes;

    #[test]
    fn changes_are_merged_within_the_gap_and_update_the_shadow() {
        let mut shadow = vec![0u8; 256];
        let mut current = shadow.clone();
        current[4] = 1;
        current[8] = 2;
        current[200] = 3;
        let changes = collect_changes(&mut shadow, &current);
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].0, 4);
        assert_eq!(changes[0].1, vec![1, 0, 0, 0, 2]);
        assert_eq!(changes[1], (200, vec![3]));
        assert_eq!(shadow, current);
        assert!(collect_changes(&mut shadow, &current).is_empty());
        let mut spaced = vec![0u8; 256];
        let mut next = spaced.clone();
        next[0] = 1;
        next[100] = 2;
        let split = collect_changes(&mut spaced, &next);
        assert_eq!(split.len(), 2);
        assert_eq!(split[0], (0, vec![1]));
        assert_eq!(split[1], (100, vec![2]));
    }
}
