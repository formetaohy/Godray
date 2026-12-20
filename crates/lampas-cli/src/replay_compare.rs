use lampas_query::view::ReplayCompareState;

use crate::Error;

pub(crate) fn state(
    boundary: bool,
    skipped: bool,
    unresolved: u64,
    proven: bool,
    identical: bool,
) -> ReplayCompareState {
    if boundary {
        ReplayCompareState::NotApplicable
    } else if skipped {
        ReplayCompareState::Skipped
    } else if unresolved > 0 {
        ReplayCompareState::Differs
    } else if !proven {
        ReplayCompareState::Unproven
    } else if identical {
        ReplayCompareState::Identical
    } else {
        ReplayCompareState::Equivalent
    }
}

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
    fn comparison_state_aligns_equivalent_and_unproven_semantics() {
        assert_eq!(
            state(false, false, 2, true, false),
            ReplayCompareState::Differs
        );
        assert_eq!(
            state(false, false, 0, false, false),
            ReplayCompareState::Unproven
        );
        assert_eq!(
            state(false, false, 0, true, true),
            ReplayCompareState::Identical
        );
        assert_eq!(
            state(false, false, 0, true, false),
            ReplayCompareState::Equivalent
        );
        assert_eq!(
            state(true, false, 1, false, true),
            ReplayCompareState::NotApplicable
        );
        assert_eq!(
            state(false, true, 1, false, true),
            ReplayCompareState::Skipped
        );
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
