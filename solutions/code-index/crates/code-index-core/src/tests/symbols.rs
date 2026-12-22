use super::repo::Repo;
use crate::{Delta, Query, Segment, Source, Symbols};

fn with_symbols(source: &Source, segment: Option<&Segment>, check: impl Fn(&Symbols<'_>)) {
    let changes = source.changes(segment).unwrap();
    let delta = Delta::build(source, segment, changes, &Query::default()).unwrap();
    check(&Symbols::new(source, segment, &delta));
}

fn uses(symbols: &Symbols<'_>, name: &str) -> Vec<(String, Vec<usize>)> {
    let found = symbols.mentions(&[name], 10, |_, _| true, |_, _| 0);
    found.unwrap().remove(0).files
}

#[test]
fn names_and_uses_follow_edits() {
    let filler = "// filler\n".repeat(250);
    let mut repo = Repo::with(&[
        ("a.rs", &format!("{filler}pub fn claim_due() {{}}\n")),
        ("b.rs", "fn other() { claim_due(); not_claim_due(); }\n"),
        ("c.rs", "claim the due date"),
    ]);
    let source = repo.source();
    let segment = repo.index(&source);
    let check_first = |symbols: &Symbols<'_>| {
        assert_eq!(symbols.defining("claim_due").unwrap(), ["a.rs"]);
        assert!(symbols.defining("claim").unwrap().is_empty());
        assert!(symbols.defining("Claim_due").unwrap().is_empty());
        let found = uses(symbols, "claim_due");
        assert_eq!(
            found,
            [("a.rs".into(), vec![250]), ("b.rs".into(), vec![0])]
        );
        assert_eq!(
            symbols.closest_name("clam_due").unwrap().unwrap(),
            "claim_due"
        );
        assert_eq!(symbols.closest_name("unrelated").unwrap(), None);
        assert_eq!(symbols.closest_path("x/a.rs"), Some("a.rs"));
        assert_eq!(symbols.closest_path("nothing.rs"), None);
    };
    with_symbols(&source, Some(&segment), check_first);
    with_symbols(&source, None, check_first);

    repo.write("a.rs", "fn renamed() {}\n");
    repo.write("new.rs", "\nfn claim_due() {}\n");
    repo.remove("b.rs");
    let check_second = |symbols: &Symbols<'_>| {
        assert_eq!(symbols.defining("claim_due").unwrap(), ["new.rs"]);
        assert_eq!(symbols.defining("renamed").unwrap(), ["a.rs"]);
        assert!(symbols.defining("other").unwrap().is_empty());
        assert_eq!(uses(symbols, "claim_due"), [("new.rs".into(), vec![1])]);
        assert!(!symbols.has("b.rs") && symbols.has("new.rs"));
        assert!(symbols.page("b.rs").unwrap().is_none());
        assert_eq!(symbols.paths().collect::<Vec<_>>().len(), 3);
    };
    with_symbols(&source, Some(&segment), check_second);
    let rebuilt = repo.index(&source);
    with_symbols(&source, Some(&rebuilt), check_second);
}
