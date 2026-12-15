use std::collections::BTreeSet;
use std::path::Path;

use lampas_core::ObjectId;

use crate::oracle::Error;
use crate::scan::{Selection, Unit};
use crate::transform::Rewrite;

pub trait Plan {
    fn frame(&self) -> u32;

    fn roots(&self) -> &[u32];

    fn units(&self) -> &[Unit];

    fn full(&self) -> Selection;

    fn selection_from_roots(&self, roots: &BTreeSet<u32>) -> Selection;

    fn kept_recordings(&self, roots: &BTreeSet<u32>) -> BTreeSet<u32>;

    fn recording_closure(&self, root: u32) -> BTreeSet<u32> {
        let _ = root;
        BTreeSet::new()
    }

    fn live_resources(&self, selection: &Selection) -> BTreeSet<ObjectId>;

    fn rewrite(
        &self,
        input: &Path,
        output: &Path,
        selection: &Selection,
        prune_dead: bool,
        max_bytes: Option<u64>,
    ) -> Result<Rewrite, Error>;
}
