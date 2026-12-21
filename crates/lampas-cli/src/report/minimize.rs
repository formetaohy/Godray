use super::*;

pub fn minimize(outcome: &lampas_minimize::Outcome, notes: &[String]) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "minimized {}
",
        outcome.path.display()
    ));
    out.push_str(&format!(
        "recordings {}/{}
",
        outcome.progress.kept, outcome.progress.total
    ));
    out.push_str(&format!(
        "commands {}/{}
",
        outcome.progress.units_kept, outcome.progress.units_total
    ));
    out.push_str(&format!(
        "bytes {} of {}
",
        bytes(outcome.progress.bytes),
        bytes(outcome.progress.original_bytes)
    ));
    out.push_str(&format!(
        "iterations {}
",
        outcome.progress.iterations
    ));
    for line in notes.iter().chain(outcome.progress.log.iter()) {
        out.push_str(&format!(
            "note {}
",
            quote(line)
        ));
    }
    out
}
