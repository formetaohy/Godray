const MERGE_GAP: usize = 64;

fn first_difference(
    previous: *const u8,
    current: *const u8,
    mut index: usize,
    length: usize,
) -> usize {
    while index + 16 <= length {
        let a = unsafe { std::ptr::read_unaligned(previous.add(index).cast::<u128>()) };
        let b = unsafe { std::ptr::read_unaligned(current.add(index).cast::<u128>()) };
        if a != b {
            let end = index + 16;
            while index < end {
                let left = unsafe { *previous.add(index) };
                let right = unsafe { *current.add(index) };
                if left != right {
                    return index;
                }
                index += 1;
            }
            return index;
        }
        index += 16;
    }
    while index + 8 <= length {
        let a = unsafe { std::ptr::read_unaligned(previous.add(index).cast::<u64>()) };
        let b = unsafe { std::ptr::read_unaligned(current.add(index).cast::<u64>()) };
        if a != b {
            let end = index + 8;
            while index < end {
                let left = unsafe { *previous.add(index) };
                let right = unsafe { *current.add(index) };
                if left != right {
                    return index;
                }
                index += 1;
            }
            return index;
        }
        index += 8;
    }
    while index < length {
        let left = unsafe { *previous.add(index) };
        let right = unsafe { *current.add(index) };
        if left != right {
            return index;
        }
        index += 1;
    }
    length
}

pub(super) fn collect_changes(previous: &mut [u8], current: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let length = previous.len().min(current.len());
    let previous_pointer = previous.as_ptr();
    let current_pointer = current.as_ptr();
    let mut ranges = Vec::new();
    let mut index = 0usize;
    loop {
        let start = first_difference(previous_pointer, current_pointer, index, length);
        if start >= length {
            break;
        }
        let mut last_difference = start;
        loop {
            let next = first_difference(
                previous_pointer,
                current_pointer,
                last_difference + 1,
                length,
            );
            if next >= length || next - last_difference > MERGE_GAP {
                break;
            }
            last_difference = next;
        }
        let end = last_difference + 1;
        previous[start..end].copy_from_slice(&current[start..end]);
        ranges.push((start as u64, current[start..end].to_vec()));
        index = end;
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
