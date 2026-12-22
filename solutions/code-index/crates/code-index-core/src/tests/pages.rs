use crate::page::Page;

fn blocks(path: &str, text: &str) -> Vec<String> {
    let page = Page::new(path, text.into());
    page.blocks()
        .iter()
        .map(|block| {
            let (from, to) = (block.lines.start + 1, block.lines.end);
            format!("{} {from}-{to}", block.name)
        })
        .collect()
}

fn definitions(path: &str, text: &str) -> Vec<String> {
    let page = Page::new(path, text.into());
    let name = |found: &crate::page::Definition| {
        format!("{} {}-{}", found.name, found.line + 1, found.lines.end)
    };
    page.definitions.iter().map(name).collect()
}

fn long(line: &str) -> String {
    format!("{line}\n").repeat(80)
}

#[test]
fn rust_blocks_survive_strings_and_long_signatures() {
    let text = r##"use std::{
    fmt,
};

/// Claims.
#[must_use]
pub(crate) const unsafe fn claim<'a, T>(
    left: &'a T,
) -> Option<&'a str>
where
    T: Clone,
{
    let text = "}
fn fake() {
";
    let raw = r#"
}
"#;
    let brace = '{';
    None
}

pub const NAMES: [&str; 2] = [
    "a",
    "b",
];
pub struct Unit;
impl<T: Clone> fmt::Display for Unit<T> {
    fn fmt(&self) {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn hidden() {}
}
"##;
    assert_eq!(
        blocks("a.rs", text),
        ["claim 5-21", "NAMES 23-26", "Unit 27-27", "Unit 28-30"]
    );
    let page = Page::new("a.rs", text.into());
    assert_eq!(page.imports.len(), 1);
    assert_eq!(page.imports[0], 0..3);
    let tests: Vec<bool> = page.definitions.iter().map(|found| found.is_test).collect();
    assert_eq!(tests, [false, false, false, false, false, true, true]);
}

#[test]
fn big_containers_give_their_members() {
    let body = long("        work();");
    let text = format!(
        "impl Store {{\n    fn first() {{\n{body}    }}\n\n    fn second() {{\n        a();\n    }}\n}}\n"
    );
    assert_eq!(blocks("a.rs", &text), ["first 2-83", "second 85-87"]);
    let small = "impl Store {\n    fn first() {}\n}\nfn other() {}\n";
    assert_eq!(blocks("a.rs", small), ["Store 1-3", "other 4-4"]);
    let nested =
        format!("fn outer() {{\n    fn inner() {{\n        a();\n    }}\n{body}}}\nfn b() {{}}\n");
    assert_eq!(blocks("a.rs", &nested), ["outer 1-85", "b 86-86"]);
}

#[test]
fn kotlin_blocks() {
    let text = r#"package a.b

import c.D

@Composable
internal fun <T> List<T>.show(
    text: String = "${map["}"]} {",
): Unit = remember {
    val local = 1
}
    .also { }

/**
 * Doc {
 */
data class Alarm(val id: String) {
    val limit = """
{ "raw": 1
"""
    var size: Int
        get() = 1
        set(value) { }
    companion object {
        const val MAX_SIZE = 3
    }
    init {
        val hidden = 2
    }
}
enum class Mode { On, Off }
fun `says hello`() = Unit
"#;
    assert_eq!(
        blocks("A.kt", text),
        ["show 5-11", "Alarm 13-29", "Mode 30-30", "says hello 31-31"]
    );
    let all = definitions("A.kt", text).join(",");
    assert!(
        all.contains("limit 17-19") && all.contains("size 20-22"),
        "{all}"
    );
    assert!(all.contains("MAX_SIZE") && !all.contains("hidden") && !all.contains("local"));
}

#[test]
fn script_blocks() {
    let text = r"import { a } from './a.mjs';
import {
  b,
} from './b.mjs';
export const pattern = /['{]/g;
const load = async (path) => {
  const version = `${path ? `{` : '}'} {`;
  return version;
};
export default class Queue extends Base {
  #jobs = [];
  async take(count) {
    if (count) {
      return 1;
    }
  }
}
type Row = { id: number };
export function* walk(
  root,
) {
  yield root;
}
start();
const code = run(1);
if (code) {
  stop(code);
  exit();
}
";
    assert_eq!(
        blocks("a.ts", text),
        [
            "pattern 5-5",
            "load 6-9",
            "Queue 10-17",
            "Row 18-18",
            "walk 19-23",
            "code 25-25",
        ]
    );
    let all = definitions("a.ts", text).join(",");
    assert!(all.contains("take 12-16") && !all.contains("version") && !all.contains("if "));
    let gap = format!("{text}{}", "work();\n".repeat(6));
    assert_eq!(blocks("a.ts", &gap).last().unwrap(), " 26-35");
}

#[test]
fn python_blocks() {
    let text = r#"import os
LIMIT = {
    "a": 1,
}

@cache
@retry(times=3)
def claim(
    left,
    right,
):
    """
def fake():
"""
    value = 1

    return value

class Store:
    SIZE = 1

    async def get(self):
        def inner():
            pass
        return inner
"#;
    assert_eq!(
        blocks("a.py", text),
        ["LIMIT 2-4", "claim 6-17", "Store 19-25"]
    );
    let page = Page::new("a.py", text.into());
    let local: Vec<&str> = page
        .definitions
        .iter()
        .filter(|found| found.is_local)
        .map(|found| found.name.as_str())
        .collect();
    assert_eq!(local, ["inner"]);
}

#[test]
fn shell_blocks() {
    let text = "#!/bin/sh\nLIMIT=3\n# Loads.\nload() {\n  cat <<'EOF'\n}\nEOF\n  echo '{'\n}\nfunction stop {\n  exit\n}\nshort() { echo; }\n";
    for path in ["a.sh", "bin/run"] {
        assert_eq!(
            blocks(path, text),
            ["LIMIT 2-2", "load 3-9", "stop 10-12", "short 13-13"]
        );
    }
}

#[test]
fn c_and_proto_blocks() {
    let text = "#include <a.h>\n#define LIMIT 3\nstruct item {\n  int id;\n};\nstatic const char *names[] = {\n  \"{\",\n};\nint declared(void);\nstatic int\nread_all(struct item *item,\n         int count)\n{\n  if (count) {\n    return '}';\n  }\n  return 0;\n}\n";
    assert_eq!(
        blocks("a.c", text),
        ["LIMIT 2-2", "item 3-5", "names 6-8", "read_all 11-18"]
    );
    let proto = "syntax = \"proto3\";\n// A lease.\nmessage Lease {\n  string id = 1;\n  enum State { A = 0; }\n}\nservice Queue {\n  rpc Take(Lease) returns (Lease);\n  rpc Put(Lease) returns (Lease) {\n  }\n}\n";
    assert_eq!(blocks("a.proto", proto), ["Lease 2-6", "Queue 7-11"]);
    let all = definitions("a.proto", proto);
    assert_eq!(all[2..], ["Queue 7-11", "Take 8-8", "Put 9-10"]);
}

#[test]
fn yaml_and_toml_blocks() {
    let yaml = "# Deploy\nname: deploy\non:\n  push:\n    branches: [main]\njobs:\n  build:\n    run: |\n      fake: value\n    steps:\n      - name: Check out\n        uses: a\n        with: b\n";
    assert_eq!(blocks("a.yaml", yaml), ["name 1-2", "on 3-5", "jobs 6-13"]);
    let all = definitions("a.yaml", yaml).join(",");
    assert!(
        all.contains("Check out 11-13") && !all.contains("fake"),
        "{all}"
    );
    let documents =
        "kind: Service\nmetadata:\n  name: web\n---\nkind: Job\nmetadata:\n  name: tick\n";
    assert_eq!(
        blocks("a.yaml", documents),
        ["Service web 1-3", "Job tick 5-7"]
    );
    let big = format!(
        "jobs:\n  one:\n{}  two:\n    a: 1\n    b: 2\n",
        long("    x: 1")
    );
    assert_eq!(blocks("a.yml", &big), ["one 2-82", "two 83-85"]);
    let toml = "top = 1\n\n# Tools.\n[tools]\na = [\n  [1, 2],\n]\n\n[[bin]] # x\nname = \"b\"\n";
    assert_eq!(blocks("a.toml", toml), ["tools 3-7", "bin 9-10"]);
}

#[test]
fn files_without_definitions_give_windows() {
    let lines = |count: usize| "word\n".repeat(count);
    assert_eq!(blocks("a.json", &lines(3)), [" 1-3"]);
    assert_eq!(blocks("a.json", &lines(25)), [" 1-25"]);
    assert_eq!(blocks("a.json", &lines(50)), [" 1-25", " 21-45", " 41-50"]);
    assert!(blocks("a.json", "").is_empty() && blocks("a.rs", "").is_empty());
}

#[test]
fn unbalanced_code_falls_back_to_indentation() {
    let text = "fn first() {\n    let broken = {{;\n}\n\nfn second() {\n    a();\n}\n";
    assert_eq!(blocks("a.rs", text), ["first 1-3", "second 5-7"]);
}

#[test]
fn any_bytes_are_read_without_panic() {
    let samples = [
        "fn f<'a>(x: &'a str) { r#\"\"# '\\'' \"\\\"\" }\n/* /* */ */",
        "`${`${a}`}` /[/]/ 'x\n\"\\",
        "\"\"\"${\"\"\" ' #[a(",
        "def f(:\n  '''\n[[a]]\n---\nkey: |\n  x\n- a: b",
        "impl<\nfn \nstruct\nenum {\n@\n#[\nconst fn\nextern \"",
    ];
    let paths = [
        "a.rs", "a.kt", "a.ts", "a.py", "a.sh", "a.c", "a.proto", "a.yaml", "a.toml",
    ];
    for sample in samples {
        for path in paths {
            for start in 0..sample.len() {
                for end in start..=sample.len() {
                    let page = Page::new(path, sample.as_bytes()[start..end].to_vec());
                    let count = page.line_count();
                    assert!(page.blocks().iter().all(|block| block.lines.end <= count));
                }
            }
        }
    }
}
