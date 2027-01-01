use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::backend::Plan;
use crate::oracle::{Error, Oracle, Verdict};
use crate::scan::Selection;

const PROBE_BATCH: usize = 16;

pub struct Progress {
    pub iterations: usize,
    pub kept: usize,
    pub total: usize,
    pub units_kept: usize,
    pub units_total: usize,
    pub bytes: u64,
    pub original_bytes: u64,
    pub log: Vec<String>,
}

pub struct Outcome {
    pub path: PathBuf,
    pub progress: Progress,
}

pub fn minimize(
    plan: &dyn Plan,
    input: &std::path::Path,
    output: &std::path::Path,
    oracle: &mut dyn Oracle,
) -> Result<Outcome, Error> {
    minimize_limited(plan, input, output, oracle, None)
}

pub fn minimize_limited(
    plan: &dyn Plan,
    input: &std::path::Path,
    output: &std::path::Path,
    oracle: &mut dyn Oracle,
    max_bytes: Option<u64>,
) -> Result<Outcome, Error> {
    if plan.roots().is_empty() {
        return Err(Error::EmptyUniverse);
    }
    if output.exists() {
        return Err(Error::DestinationExists(output.to_path_buf()));
    }
    if oracle.calibrate(input) != Verdict::Holds {
        return Err(Error::NeverHeld);
    }
    let scratch = scratch_dir(output);
    std::fs::create_dir_all(&scratch)?;
    let result = run(plan, input, output, oracle, &scratch, max_bytes);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&scratch);
    }
    result
}

struct Prober<'a> {
    plan: &'a dyn Plan,
    oracle: &'a mut dyn Oracle,
    pruned: &'a Path,
    scratch: &'a Path,
    next: usize,
    probes: usize,
}

impl Prober<'_> {
    fn test_selection(&mut self, selection: &Selection) -> Result<Verdict, Error> {
        let verdicts = self.test_selections(std::slice::from_ref(selection))?;
        Ok(verdicts[0])
    }

    fn test_selections(&mut self, selections: &[Selection]) -> Result<Vec<Verdict>, Error> {
        let mut paths = Vec::with_capacity(selections.len());
        let mut slots = Vec::with_capacity(selections.len());
        for selection in selections {
            let path = self.scratch.join(format!("candidate-{}.godray", self.next));
            self.next = self.next.saturating_add(1);
            paths.push(path);
            slots.push(selection);
        }
        let plan = self.plan;
        let pruned = self.pruned;
        let outcomes: Vec<Result<crate::transform::Rewrite, Error>> = std::thread::scope(|scope| {
            let handles: Vec<_> = paths
                .iter()
                .zip(slots.iter())
                .map(|(path, selection)| {
                    scope.spawn(move || plan.rewrite(pruned, path, selection, true, None, true))
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("candidate rewrite panics"))
                .collect()
        });
        for outcome in outcomes {
            outcome?;
        }
        let verdicts = self.oracle.test_batch(&paths);
        for path in &paths {
            let _ = std::fs::remove_file(path);
        }
        self.probes = self.probes.saturating_add(selections.len());
        Ok(verdicts)
    }
}

fn run(
    plan: &dyn Plan,
    input: &std::path::Path,
    output: &std::path::Path,
    oracle: &mut dyn Oracle,
    scratch: &std::path::Path,
    max_bytes: Option<u64>,
) -> Result<Outcome, Error> {
    let original_bytes = std::fs::metadata(input).map(|meta| meta.len()).unwrap_or(0);
    let mut log = vec!["oracle holds on the full capture".to_owned()];

    let full_selection = plan.full();
    let pruned_input = scratch.join("frame-pruned.godray");
    plan.rewrite(input, &pruned_input, &full_selection, false, None, false)?;
    if oracle.test(&pruned_input) != Verdict::Holds {
        return Err(Error::PruneUnsound);
    }
    log.push("frame level pruning preserves the oracle".to_owned());

    let root_order: Vec<u32> = plan.roots().to_vec();
    let (kept_roots, kept_actions, iterations) = {
        let mut prober = Prober {
            plan,
            oracle,
            pruned: &pruned_input,
            scratch,
            next: 0,
            probes: 1,
        };
        let mut kept_roots: BTreeSet<u32> = root_order.iter().copied().collect();
        if root_order.len() >= 2 {
            let mut stage_probe = |sets: &[BTreeSet<u32>]| -> Result<Vec<Verdict>, Error> {
                let selections: Vec<Selection> = sets
                    .iter()
                    .map(|kept| prober.plan.selection_from_roots(kept))
                    .collect();
                prober.test_selections(&selections)
            };
            kept_roots = minimize_set(&root_order, &mut stage_probe, &mut log, "recording(s)")?;
        }

        let surviving: BTreeSet<u32> = plan.kept_recordings(&kept_roots);
        let unit_order: Vec<(u32, u32)> = plan
            .units()
            .iter()
            .filter(|unit| surviving.contains(&unit.key.0))
            .map(|unit| unit.key)
            .collect();
        let mut kept_actions: BTreeSet<(u32, u32)> = unit_order.iter().copied().collect();
        if unit_order.len() >= 2 {
            let roots = kept_roots.clone();
            let mut stage_probe = |sets: &[BTreeSet<(u32, u32)>]| -> Result<Vec<Verdict>, Error> {
                let selections: Vec<Selection> = sets
                    .iter()
                    .map(|actions| Selection {
                        roots: roots.clone(),
                        actions: actions.clone(),
                    })
                    .collect();
                prober.test_selections(&selections)
            };
            kept_actions = minimize_set(&unit_order, &mut stage_probe, &mut log, "command(s)")?;
        }

        let mut swept = 0usize;
        for root in &root_order {
            if !kept_roots.contains(root) {
                continue;
            }
            let mut closure = BTreeSet::from([*root]);
            closure.extend(plan.recording_closure(*root));
            if kept_actions
                .iter()
                .any(|(recording, _)| closure.contains(recording))
            {
                continue;
            }
            let mut candidate = kept_roots.clone();
            candidate.remove(root);
            if prober.test_selection(&plan.selection_from_roots(&candidate))? == Verdict::Holds {
                kept_roots = candidate;
                swept += 1;
            }
        }
        if swept > 0 {
            log.push(format!(
                "swept {swept} root recording(s) left empty by command level minimization"
            ));
        }
        let iterations = prober.probes.saturating_add(1);
        (kept_roots, kept_actions, iterations)
    };

    let final_selection = Selection {
        roots: kept_roots.clone(),
        actions: kept_actions.clone(),
    };
    let final_path = scratch.join("final.godray");
    let result = plan.rewrite(
        &pruned_input,
        &final_path,
        &final_selection,
        true,
        max_bytes,
        true,
    )?;
    if oracle.test(&final_path) != Verdict::Holds {
        return Err(Error::FinalOracle);
    }
    if output.exists() {
        return Err(Error::DestinationExists(output.to_path_buf()));
    }
    std::fs::rename(&final_path, output)?;
    let _ = std::fs::remove_dir_all(scratch);
    log.push(format!(
        "minimized to {} recording(s) of {}, {} command(s) of {}, {} bytes of {}",
        kept_roots.len(),
        plan.roots().len(),
        kept_actions.len(),
        plan.units().len(),
        result.written,
        original_bytes
    ));
    Ok(Outcome {
        path: output.to_path_buf(),
        progress: Progress {
            iterations,
            kept: kept_roots.len(),
            total: plan.roots().len(),
            units_kept: kept_actions.len(),
            units_total: plan.units().len(),
            bytes: result.written,
            original_bytes,
            log,
        },
    })
}

type ProbeBatch<'a, K> = dyn FnMut(&[BTreeSet<K>]) -> Result<Vec<Verdict>, Error> + 'a;

fn trace(message: impl AsRef<str>) {
    if std::env::var_os("GODRAY_MINIMIZE_TRACE").is_some() {
        eprintln!("minimize {}", message.as_ref());
    }
}

fn minimize_set<K: Copy + Ord>(
    universe: &[K],
    probe: &mut ProbeBatch<'_, K>,
    log: &mut Vec<String>,
    noun: &str,
) -> Result<BTreeSet<K>, Error> {
    let mut current: BTreeSet<K> = universe.iter().copied().collect();
    trace(format!("{noun} universe {}", current.len()));
    while current.len() >= 2 {
        let mut reduced = false;
        let mut parts = 2usize;
        while parts <= 16 && current.len() >= 2 {
            let elements: Vec<K> = current.iter().copied().collect();
            let chunk = elements.len().div_ceil(parts).max(1);
            if chunk <= 1 {
                break;
            }
            let mut subsets = Vec::new();
            for part in elements.chunks(chunk) {
                subsets.push(part.iter().copied().collect::<BTreeSet<K>>());
            }
            if subsets.len() <= 1 {
                break;
            }
            let candidates: Vec<BTreeSet<K>> = subsets
                .iter()
                .map(|subset| current.difference(subset).copied().collect::<BTreeSet<K>>())
                .filter(|candidate| !candidate.is_empty() && candidate.len() < current.len())
                .collect();
            let mut found = None;
            for batch in candidates.chunks(PROBE_BATCH) {
                let verdicts = probe(batch)?;
                for (candidate, verdict) in batch.iter().zip(verdicts) {
                    if verdict == Verdict::Holds {
                        found = Some(candidate.clone());
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            if let Some(next) = found {
                trace(format!(
                    "{noun} parts={parts} dropped {} remain {}",
                    current.len() - next.len(),
                    next.len()
                ));
                log.push(format!(
                    "dropping {} {noun} preserves the oracle, {} remain",
                    current.len() - next.len(),
                    next.len()
                ));
                current = next;
                reduced = true;
                break;
            }
            trace(format!("{noun} parts={parts} failed"));
            parts = parts.saturating_mul(2);
        }
        if reduced {
            continue;
        }
        let elements: Vec<K> = current.iter().copied().collect();
        let mut removable: Vec<K> = Vec::new();
        for batch in elements.chunks(PROBE_BATCH) {
            let candidates: Vec<BTreeSet<K>> = batch
                .iter()
                .map(|element| {
                    let mut candidate = current.clone();
                    candidate.remove(element);
                    candidate
                })
                .collect();
            let verdicts = probe(&candidates)?;
            for (element, verdict) in batch.iter().zip(verdicts) {
                if verdict == Verdict::Holds {
                    removable.push(*element);
                }
            }
        }
        trace(format!(
            "{noun} scan {} elements removable {}",
            current.len(),
            removable.len()
        ));
        if removable.is_empty() {
            break;
        }
        let mut combined = current.clone();
        for element in &removable {
            combined.remove(element);
        }
        let verdicts = probe(std::slice::from_ref(&combined))?;
        if verdicts[0] == Verdict::Holds {
            trace(format!(
                "{noun} combined dropped {} remain {}",
                removable.len(),
                combined.len()
            ));
            log.push(format!(
                "dropping {} {noun} preserves the oracle, {} remain",
                removable.len(),
                combined.len()
            ));
            current = combined;
            continue;
        }
        let mut committed = 0usize;
        for element in &removable {
            if !current.contains(element) {
                continue;
            }
            let mut candidate = current.clone();
            candidate.remove(element);
            let verdicts = probe(std::slice::from_ref(&candidate))?;
            if verdicts[0] == Verdict::Holds {
                current = candidate;
                committed += 1;
            }
        }
        trace(format!(
            "{noun} committed {committed} remain {}",
            current.len()
        ));
        if committed == 0 {
            break;
        }
        log.push(format!(
            "dropping {committed} {noun} preserves the oracle, {} remain",
            current.len()
        ));
        break;
    }
    Ok(current)
}

fn scratch_dir(output: &std::path::Path) -> PathBuf {
    let mut base = output.as_os_str().to_owned();
    base.push(format!(".{}.scratch", std::process::id()));
    PathBuf::from(base)
}
