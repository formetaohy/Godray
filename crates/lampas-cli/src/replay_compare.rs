use crate::Error;

pub(crate) fn failure(unresolved: u64, total: u64, proven: bool) -> Option<Error> {
    if unresolved > 0 {
        Some(Error::ReplayMismatch {
            differing: unresolved,
            total,
        })
    } else if !proven {
        Some(Error::ReplayNoBytes)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_maps_mismatch_and_unproven_results() {
        assert!(matches!(failure(0, 0, false), Some(Error::ReplayNoBytes)));
        assert!(matches!(
            failure(2, 4, true),
            Some(Error::ReplayMismatch {
                differing: 2,
                total: 4
            })
        ));
        assert!(failure(0, 4, true).is_none());
    }
}
