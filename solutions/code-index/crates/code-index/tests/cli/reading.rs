use std::collections::BTreeSet;
use std::fmt::Write;

use serde_json::Value;

use super::setup::Lab;

const MOST: usize = 21_000;

const STORE: &str = "use crate::clock::current_time;

pub struct Lease {
    pub id: u32,
}

pub fn claim_lease(id: u32) -> Lease {
    let version = current_time();
    renew_lease(version);
    Lease { id }
}

fn renew_lease(id: u32) {
    drop(id);
}

#[cfg(test)]
mod tests {
    fn claim_lease_twice() {}
}
";

fn shop() -> Lab {
    Lab::with(
        "shop",
        &[
            ("src/store.rs", STORE),
            ("src/clock.rs", "pub fn current_time() -> u32 {\n    1\n}\n"),
            ("src/api.rs", "fn serve() {\n    claim_lease(1);\n}\n"),
            (
                "tools/version.mjs",
                "export function print() {\n  const version = 1;\n  return version;\n}\n",
            ),
            (
                "src/tests/lease.rs",
                "fn lease_test() { claim_lease(2); }\n",
            ),
            ("docs/lease.md", "A claim lease is short.\n"),
        ],
    )
}

fn sections(output: &str) -> Vec<(&str, Vec<usize>)> {
    let mut sections = Vec::new();
    for part in output.split("== ").skip(1) {
        let (head, body) = part.split_once('\n').unwrap();
        let path = head.split([':', ' ']).next().unwrap();
        let body = body.split("\n\n").next().unwrap();
        let number = |line: &str| line.split(' ').next()?.parse().ok();
        sections.push((path, body.lines().filter_map(number).collect()));
    }
    sections
}

#[test]
fn context_prints_blocks_definitions_uses_tests_and_documents() {
    let lab = shop();
    let output = lab.ok("shop/src", &["context", "claim lease", "renew lease id"]);
    assert!(output.starts_with("== src/"), "{output}");
    assert!(
        output.contains(
            "7 pub fn claim_lease(id: u32) -> Lease {\n8   let version = current_time();\n"
        )
    );
    assert!(output.contains(
        "\nDefined elsewhere, used above:\nsrc/clock.rs:1-3 pub fn current_time() -> u32 {\n"
    ));
    assert!(!output.contains("version.mjs"), "{output}");
    assert!(!output.contains("claim_lease_twice"), "{output}");
    assert!(output.contains("\nTests: src/tests/lease.rs\n"));
    assert!(output.contains("\nDocuments: docs/lease.md\n"));

    let one = lab.ok(
        "shop",
        &["context", "claim lease version", "--path", "src/store.rs"],
    );
    assert_eq!(sections(&one).len(), 1);
    assert!(
        one.contains("\nUsed at:\n") && one.contains("claim_lease: src/api.rs:2\n"),
        "{one}"
    );
    assert!(!one.contains("Documents:"));
    let tests = lab.ok("shop", &["context", "claim lease", "--path", "src/tests"]);
    assert_eq!(sections(&tests), [("src/tests/lease.rs", vec![1])]);
    let nothing = lab.ok("shop", &["context", "absentword"]);
    assert!(nothing.starts_with("Nothing found."));
    lab.fails("shop", &["context", "+ -"], 2);
    lab.fails("shop", &["context"], 2);
}

#[test]
fn context_json_has_a_stable_shape() {
    let lab = shop();
    let output = lab.ok("shop", &["context", "claim lease", "--json"]);
    let report: Value = serde_json::from_str(&output).unwrap();
    let keys: Vec<&str> = report
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let expected = [
        "definitions",
        "documents",
        "files",
        "other_files",
        "project",
        "root",
        "schema_version",
        "tests",
        "uses",
    ];
    assert_eq!(BTreeSet::from_iter(keys), BTreeSet::from(expected));
    let files = report["files"].as_array().unwrap();
    let store = files
        .iter()
        .find(|file| file["path"] == "src/store.rs")
        .unwrap();
    assert_eq!(store["lines"], 20);
    let block = store["blocks"].as_array().unwrap().last().unwrap();
    let text = block["text"].as_str().unwrap();
    assert!(text.starts_with(&format!("{} ", block["from"])), "{text}");
    assert!(output.contains("7 pub fn claim_lease"));
    assert_eq!(report["definitions"][0]["path"], "src/clock.rs");
}

#[test]
fn output_never_exceeds_the_limit() {
    let mut files = Vec::new();
    for file in 0..30 {
        let mut text = String::new();
        for function in 0..40 {
            let name = format!("lease_{file}_{function}");
            writeln!(text, "pub fn {name}() {{").unwrap();
            for line in 0..(function * 7 % 60) {
                writeln!(
                    text,
                    "    lease(\"\\t\u{42f}\\\\ {line}\", lease_{line}_{function}());"
                )
                .unwrap();
            }
            writeln!(text, "}}\n").unwrap();
        }
        files.push((format!("src/{}/file{file}.rs", "deep".repeat(file)), text));
    }
    files.push((
        "src/wide.rs".into(),
        format!("fn wide() {{\n{}}}\n", "x".repeat(300) + "\n"),
    ));
    let lab = Lab::new();
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    lab.project("shop", &borrowed);
    for json in [&[][..], &["--json"]] {
        let arguments = [&["context", "lease", "lease 3 4", "lease 7 9"][..], json].concat();
        let output = lab.ok("shop", &arguments);
        assert!(
            (MOST / 2..=MOST).contains(&output.len()),
            "{}",
            output.len()
        );
    }
    let paths: Vec<String> = files
        .iter()
        .map(|(path, _)| format!("{path}:1-900"))
        .collect();
    let mut arguments = vec!["show", "gone.rs", "lease_gone"];
    arguments.extend(paths.iter().map(String::as_str));
    let output = lab.ok("shop", &arguments);
    assert!(
        (MOST / 2..=MOST).contains(&output.len()),
        "{}",
        output.len()
    );
    assert!(output.contains("gone.rs: not found"));
    assert!(output.contains("wide.rs") || output.contains(" more\n"));

    let mut wanted = vec![
        "src/file0.rs:1-9999".to_owned(),
        "src/deep/file1.rs:1-9999".to_owned(),
    ];
    let mut seen = Vec::new();
    for _ in 0..20 {
        let mut arguments = vec!["show"];
        arguments.extend(wanted.iter().map(String::as_str));
        let output = lab.ok("shop", &arguments);
        assert!(output.len() <= MOST);
        for (path, lines) in sections(&output) {
            seen.extend(lines.into_iter().map(|line| (path.to_owned(), line)));
        }
        let next = output
            .lines()
            .find_map(|line| line.split_once("Next: show "));
        let Some((_, next)) = next else { break };
        wanted = next.split(' ').map(str::to_owned).collect();
    }
    let count = |text: &str| text.lines().filter(|line| !line.trim().is_empty()).count();
    let unique: BTreeSet<_> = seen.iter().collect();
    assert_eq!(unique.len(), seen.len());
    assert_eq!(seen.len(), count(&files[0].1) + count(&files[1].1));
}

#[test]
fn show_prints_names_ranges_lines_and_files_once() {
    let lab = shop();
    let output = lab.ok(
        "shop",
        &[
            "show",
            "src/store.rs:3-9",
            "claim_lease",
            "src/store.rs:9",
            "src/store.rs:Lease",
            "src/store.rs",
            "src/clock.rs:900-1",
        ],
    );
    let mut lines: Vec<usize> = Vec::new();
    for (path, numbers) in sections(&output) {
        if path == "src/store.rs" {
            lines.extend(numbers);
        }
    }
    lines.sort_unstable();
    let expected: Vec<usize> = (1..=20)
        .filter(|line| ![2, 6, 12, 16].contains(line))
        .collect();
    assert_eq!(lines, expected, "{output}");
    assert!(
        output.contains("== src/clock.rs:1-3\n1 pub fn current_time()"),
        "{output}"
    );
}

#[test]
fn show_accepts_paths_from_the_root_or_the_current_directory() {
    let lab = shop();
    let expected = lab.ok("shop", &["show", "src/clock.rs"]);
    let absolute = lab.path("shop/src/clock.rs");
    for path in [
        "clock.rs",
        "src/clock.rs",
        "./clock.rs",
        "../src/clock.rs",
        absolute.to_str().unwrap(),
    ] {
        assert_eq!(lab.ok("shop/src", &["show", path]), expected, "{path}");
    }
    assert_eq!(lab.ok("shop/docs", &["show", "clock.rs"]), expected);
    let named = lab.ok(
        "shop/docs",
        &["show", "clock.rs:current_time", "clock::current_time"],
    );
    assert_eq!(sections(&named), [("src/clock.rs", vec![1, 2, 3])]);
}

#[test]
fn context_finds_a_plain_type_from_a_crate_with_a_hyphen_in_its_name() {
    let lab = Lab::with(
        "shop",
        &[
            (
                "crates/shop-core/src/model.rs",
                "pub struct Ticket {\n    pub id: u32,\n}\n",
            ),
            (
                "crates/shop-api/src/serve.rs",
                "use shop_core::Ticket;\n\npub fn print_receipt(ticket: &Ticket) -> u32 {\n    ticket.id\n}\n",
            ),
        ],
    );
    let output = lab.ok("shop", &["context", "print receipt"]);
    let defined =
        "Defined elsewhere, used above:\ncrates/shop-core/src/model.rs:1-3 pub struct Ticket {";
    assert!(output.contains(defined), "{output}");
}

#[test]
fn show_suggests_a_nested_file_without_an_extension() {
    let lab = Lab::with(
        "shop",
        &[
            ("deploy/images/Makefile", "all:\n"),
            ("src/a.rs", "fn a() {}\n"),
        ],
    );
    let missing = lab.fails("shop", &["show", "deploy/images/Makefil"], 4);
    assert!(
        missing.contains("closest: deploy/images/Makefile"),
        "{missing}"
    );
}

#[test]
fn show_explains_what_is_missing_and_goes_on() {
    let lab = shop();
    lab.write("shop/secrets/key.txt", "hidden");
    let output = lab.ok(
        "shop",
        &[
            "show",
            "claim_laese",
            "src/stor.rs",
            "src/store.rs:claim_leas",
            "src/clock.rs:40",
            "src",
            "current_time",
        ],
    );
    for line in [
        "claim_laese: not found; closest: claim_lease",
        "src/stor.rs: not found; closest: src/store.rs",
        "src/store.rs:claim_leas: no such definition; closest: src/store.rs:claim_lease",
        "src/clock.rs:40: the file has only 3 lines",
        "src: a directory with 4 files: ",
    ] {
        assert!(output.contains(&format!("\n{line}")), "{line}: {output}");
    }
    assert!(output.starts_with("== src/clock.rs:1-3\n"));
    let missing = lab.fails("shop", &["show", "claim_laese", "gone/away.kt"], 4);
    assert_eq!(missing.lines().count(), 2, "{missing}");
    for path in [
        "secrets/key.txt",
        "../home/registry.json",
        "/etc/hosts",
        ".git/config",
    ] {
        lab.fails("shop", &["show", path], 4);
    }
}

#[test]
fn big_files_are_printed_as_an_outline() {
    let body = "    work();\n".repeat(250);
    let text = format!("fn first() {{\n{body}}}\nfn second() {{}}\n");
    let lab = Lab::with("shop", &[("a.rs", &text)]);
    let output = lab.ok("shop", &["show", "a.rs"]);
    assert_eq!(
        output,
        "== a.rs (253 lines), outline\n1-252 fn first() {\n253-253 fn second() {}\n"
    );
}

#[test]
fn both_commands_see_the_files_as_they_are_now() {
    let lab = shop();
    lab.ok("shop", &["search", "lease"]);
    lab.write(
        "shop/src/store.rs",
        format!(
            "// moved\n{}",
            STORE.replace("Lease { id }", "Lease { id: 7 }")
        ),
    );
    lab.write(
        "shop/src/extra.rs",
        "pub fn claim_extra() {\n    claim_lease(3);\n}\n",
    );
    std::fs::remove_file(lab.path("shop/src/api.rs")).unwrap();
    let shown = lab.ok("shop", &["show", "claim_lease", "claim_extra"]);
    assert!(
        shown.contains("== src/store.rs:8-12\n8 pub fn claim_lease"),
        "{shown}"
    );
    assert!(shown.contains("11   Lease { id: 7 }\n"));
    assert!(shown.contains("== src/extra.rs:1-3\n") && !shown.contains("api.rs"));
    let context = lab.ok(
        "shop",
        &["context", "claim lease version", "--path", "src/store.rs"],
    );
    assert!(
        context.contains("8 pub fn claim_lease") && context.contains("src/extra.rs:2"),
        "{context}"
    );
    assert!(!context.contains("api.rs"));
}

#[test]
fn both_commands_need_a_registered_project() {
    let lab = Lab::new();
    lab.repo("other", &[("a.rs", "fn a() {}")]);
    lab.fails("other", &["context", "a word"], 3);
    lab.fails("other", &["show", "a"], 3);
}
