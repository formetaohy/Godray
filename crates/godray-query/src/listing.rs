use std::fmt::Write as _;

#[derive(Clone, Debug)]
pub struct Listing<'a> {
    label: &'a str,
    columns: &'a str,
    rows: Vec<String>,
    shown: usize,
    selected: usize,
    total: Option<usize>,
    available: Option<usize>,
    limit: Option<usize>,
}

impl<'a> Listing<'a> {
    pub fn new(label: &'a str, columns: &'a str) -> Self {
        Self {
            label,
            columns,
            rows: Vec::new(),
            shown: 0,
            selected: 0,
            total: None,
            available: None,
            limit: None,
        }
    }

    pub fn limit(mut self, limit: Option<usize>) -> Self {
        self.limit = limit;
        self
    }

    pub fn total(mut self, total: usize) -> Self {
        self.total = Some(total);
        self
    }

    pub fn available(mut self, available: usize) -> Self {
        self.available = Some(available);
        self
    }

    fn room(&self) -> bool {
        self.limit.is_none_or(|limit| self.shown < limit)
    }

    pub fn row(&mut self, build: impl FnOnce() -> String) {
        self.selected += 1;
        if self.room() {
            self.shown += 1;
            self.rows.push(build());
        }
    }

    pub fn row_with(
        &mut self,
        build: impl FnOnce() -> String,
        details: impl FnOnce() -> Vec<String>,
    ) {
        self.selected += 1;
        if self.room() {
            self.shown += 1;
            self.rows.push(build());
            self.rows.extend(details());
        }
    }

    pub fn push(&mut self, row: String) {
        self.row(move || row);
    }

    pub fn is_empty(&self) -> bool {
        self.selected == 0
    }

    pub fn text(&self) -> String {
        let selected = self.total.unwrap_or(self.selected);
        if selected == 0 {
            return format!("{} 0\n", self.label);
        }
        let mut out = String::new();
        out.push_str(self.columns);
        out.push('\n');
        for row in &self.rows {
            out.push_str(row);
            out.push('\n');
        }
        if self.shown < selected {
            let _ = writeln!(out, "more {}", selected - self.shown);
        }
        match self.available {
            Some(available) if available > selected => {
                let _ = writeln!(out, "{} {selected} of {available}", self.label);
            }
            _ => {
                let _ = writeln!(out, "{} {selected}", self.label);
            }
        }
        out
    }
}

pub fn more(counts: &[(&str, usize)]) -> String {
    let shown = counts
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(label, count)| format!("{label}={count}"))
        .collect::<Vec<_>>();
    if shown.is_empty() {
        return String::new();
    }
    format!("more {}\n", shown.join(" "))
}

pub fn vocabulary(held: impl IntoIterator<Item = String>) -> String {
    let mut names = held.into_iter().collect::<Vec<_>>();
    names.sort_unstable();
    names.dedup();
    names.join(" ")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownKind {
    subject: &'static str,
    kind: String,
    held: Vec<String>,
}

impl UnknownKind {
    pub fn new(
        subject: &'static str,
        kind: impl Into<String>,
        held: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut held = held.into_iter().collect::<Vec<_>>();
        held.sort_unstable();
        held.dedup();
        Self {
            subject,
            kind: kind.into(),
            held,
        }
    }
}

const HELD_LIMIT: usize = 24;

impl std::fmt::Display for UnknownKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.held.is_empty() {
            return write!(
                formatter,
                "unknown {} {:?}; this capture holds none",
                self.subject, self.kind
            );
        }
        if self.held.len() > HELD_LIMIT {
            let shown = self.held[..HELD_LIMIT].join(" ");
            return write!(
                formatter,
                "unknown {} {:?}; this capture holds {} values: {shown} ...",
                self.subject,
                self.kind,
                self.held.len()
            );
        }
        write!(
            formatter,
            "unknown {} {:?}; this capture holds {}",
            self.subject,
            self.kind,
            self.held.join(" ")
        )
    }
}

impl std::error::Error for UnknownKind {}

pub fn resolve_vocabulary(
    subject: &'static str,
    requested: &[String],
    held: impl IntoIterator<Item = String>,
) -> Result<Vec<String>, UnknownKind> {
    if requested.is_empty() {
        return Ok(Vec::new());
    }
    let mut vocabulary = held.into_iter().collect::<Vec<_>>();
    vocabulary.sort_unstable();
    vocabulary.dedup();
    let mut selected = Vec::with_capacity(requested.len());
    for kind in requested {
        let normalized = kind.trim().to_ascii_lowercase();
        if !vocabulary.contains(&normalized) {
            return Err(UnknownKind::new(subject, normalized, vocabulary.clone()));
        }
        selected.push(normalized);
    }
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(count: usize) -> Listing<'static> {
        let mut listing = Listing::new("rows", "id name");
        for index in 0..count {
            listing.push(format!("{index} row{index}"));
        }
        listing
    }

    fn limited(count: usize, limit: Option<usize>) -> Listing<'static> {
        let mut listing = Listing::new("rows", "id name").limit(limit);
        for index in 0..count {
            listing.push(format!("{index} row{index}"));
        }
        listing
    }

    #[test]
    fn empty_listing_reports_only_the_count() {
        assert_eq!(rows(0).text(), "rows 0\n");
    }

    #[test]
    fn complete_listing_reports_the_total_without_truncating() {
        assert_eq!(rows(2).text(), "id name\n0 row0\n1 row1\nrows 2\n");
    }

    #[test]
    fn limit_truncates_rows_and_reports_the_remainder() {
        assert_eq!(
            limited(5, Some(2)).text(),
            "id name\n0 row0\n1 row1\nmore 3\nrows 5\n"
        );
    }

    #[test]
    fn declared_total_keeps_the_summary_honest_after_truncation() {
        let mut listing = Listing::new("rows", "id name").limit(Some(2)).total(9);
        for index in 0..9 {
            listing.push(format!("{index} row{index}"));
        }
        assert_eq!(listing.text(), "id name\n0 row0\n1 row1\nmore 7\nrows 9\n");
    }

    #[test]
    fn unknown_filter_values_name_the_vocabulary() {
        let error = resolve_vocabulary(
            "sync operation kind",
            &["barrier".to_owned(), "bogus".to_owned()],
            ["transition".to_owned(), "barrier".to_owned()],
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "unknown sync operation kind \"bogus\"; this capture holds barrier transition"
        );
        assert_eq!(
            resolve_vocabulary(
                "sync operation kind",
                &["barrier".to_owned(), " BARRIER ".to_owned()],
                ["barrier".to_owned()],
            )
            .unwrap(),
            ["barrier", "barrier"]
        );
    }

    #[test]
    fn details_follow_their_row_without_counting_as_entries() {
        let mut listing = Listing::new("rows", "id name").limit(Some(1));
        listing.row_with(|| "0 kept".to_owned(), || vec!["detail 0".to_owned()]);
        listing.row_with(|| "1 dropped".to_owned(), || vec!["detail 1".to_owned()]);
        assert_eq!(
            listing.text(),
            "id name\n0 kept\ndetail 0\nmore 1\nrows 2\n"
        );
    }

    #[test]
    fn filtered_listing_reports_the_visible_share_of_the_vocabulary() {
        let mut listing = Listing::new("rows", "id name").available(9);
        listing.push("1 kept".to_owned());
        assert_eq!(listing.text(), "id name\n1 kept\nrows 1 of 9\n");
    }

    #[test]
    fn truncation_reuses_one_vocabulary_for_every_section() {
        assert_eq!(more(&[("allocations", 0), ("resources", 0)]), "");
        assert_eq!(
            more(&[("allocations", 2), ("resources", 0)]),
            "more allocations=2\n"
        );
    }

    #[test]
    fn vocabulary_sorts_and_deduplicates() {
        assert_eq!(
            vocabulary(["b".to_owned(), "a".to_owned(), "b".to_owned()]),
            "a b"
        );
    }

    #[test]
    fn long_vocabularies_are_truncated_in_unknown_filter_errors() {
        let held: Vec<String> = (0..40).map(|index| format!("v{index:02}")).collect();
        let error = resolve_vocabulary("shader", &["bogus".to_owned()], held).unwrap_err();
        let text = error.to_string();
        assert!(
            text.starts_with("unknown shader \"bogus\"; this capture holds 40 values: v00 v01 "),
            "{text}"
        );
        assert!(text.contains(" v23 ..."), "{text}");
        assert!(!text.contains("v24"), "{text}");
    }
}
