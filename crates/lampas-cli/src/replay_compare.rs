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
