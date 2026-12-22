use std::os::unix::fs::symlink;

use super::repo::{EVERYTHING, Repo, paths, search};

fn header(kind: &str) -> String {
    format!("-----BEGIN {kind} KEY-----")
}

#[test]
fn excludes_secret_names_and_keeps_code_about_secrets() {
    let secret = [
        "secrets/openbao/addr",
        "secrets/README.md",
        "certs/server.pem",
        "a/server.KEY",
        "a/store.p12",
        "a/store.jks",
        "a/ha.token",
        "a/private.env",
        ".env",
        "a/.env.local",
        ".npmrc",
        "a/.netrc",
        "ssh/id_ed25519",
        "ssh/id_ed25519.bak",
        "ssh/ID_RSA",
        "ssh/id_rsa_work",
        "ssh/id_rsa2",
        "ssh/id_dsa",
        "ssh/id_ecdsa_sk",
        "ssh/id_ed25519_sk.pub",
        "kubeconfig",
        "kubeconfig-home",
        "a/kubeconfig.yaml",
    ];
    let code = [
        "features/secrets/api/SecretsRepository.kt",
        "solutions/secrets-gateway/src/main.rs",
        "secrets.rs",
        "src/environment.rs",
        "src/env.rs",
        "src/token.rs",
        "src/keyboard.key.rs",
        "src/grid_id.rs",
        "src/id_map.rs",
        "src/id_rsa_parser.rs",
        "src/id_rsabc",
        "src/kubeconfig.rs",
        "src/kubeconfig_loader.py",
    ];
    let mut repo = Repo::new();
    for path in secret.iter().chain(&code) {
        repo.write(path, "marker");
    }
    repo.commit();
    let source = repo.source();
    let segment = repo.index(&source);
    let mut expected = code.to_vec();
    expected.sort_unstable();
    assert_eq!(
        paths(&search(&source, Some(&segment), "marker", EVERYTHING)),
        expected
    );
    assert_eq!(
        paths(&search(&source, None, "marker", EVERYTHING)),
        expected
    );

    let excluded = source.list().unwrap().excluded;
    let mut names: Vec<&str> = excluded.iter().map(|item| item.path.as_str()).collect();
    names.retain(|name| *name != "secrets");
    assert_eq!(names.len(), secret.len() - 2);

    for path in secret {
        repo.write(&format!("late/{path}"), "marker");
    }
    let late = search(&source, Some(&segment), "marker", EVERYTHING);
    assert_eq!(
        late.iter()
            .filter(|hit| hit.path.starts_with("late/"))
            .count(),
        2
    );
    assert!(late.iter().any(|hit| hit.path == "late/secrets/README.md"));
}

#[test]
fn excludes_files_with_private_keys_and_keeps_code_that_names_them() {
    let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC".repeat(2);
    let mut repo = Repo::new();
    for (name, kind) in [
        ("a", "PRIVATE"),
        ("b", "RSA PRIVATE"),
        ("c", "OPENSSH PRIVATE"),
    ] {
        repo.write(
            &format!("{name}.txt"),
            format!("marker\n{}\n{body}\n", header(kind)),
        );
    }
    repo.write(
        "d.yaml",
        format!("marker:\n  key: |\n    {}\n    {body}\n", header("PRIVATE")),
    );
    repo.write(
        "e.json",
        format!("{{\"marker\": \"{}\\n{body}\"}}", header("PRIVATE")),
    );
    repo.write(
        "f.asc",
        format!(
            "marker\n{}\n\n{body}\n",
            "-----BEGIN PGP PRIVATE KEY BLOCK-----"
        ),
    );
    repo.write(
        "public.txt",
        format!("marker\n{}\n{body}\n", header("PUBLIC")),
    );
    repo.write(
        "scanner.rs",
        format!("const MARKER: &str = \"{}\";\n", header("PRIVATE")),
    );
    repo.write(
        "doc.md",
        format!("marker `{}` starts a key\n", header("RSA PRIVATE")),
    );
    let source = repo.source();
    let segment = repo.index(&source);
    let expected = ["doc.md", "public.txt", "scanner.rs"];
    assert_eq!(
        paths(&search(&source, Some(&segment), "marker", EVERYTHING)),
        expected
    );

    repo.write(
        "scanner.rs",
        format!("marker\n{}\n{body}\n", header("PRIVATE")),
    );
    let hits = search(&source, Some(&segment), "marker", EVERYTHING);
    assert_eq!(paths(&hits), ["doc.md", "public.txt"]);
}

#[test]
fn skips_binary_and_large_files() {
    let mut repo = Repo::with(&[("a.txt", "marker")]);
    repo.write("binary", b"marker\0marker");
    repo.write("large.txt", "marker ".repeat(60_000));
    let source = repo.source();
    let segment = repo.index(&source);
    assert_eq!(segment.file_count(), 3);
    assert_eq!(
        paths(&search(&source, Some(&segment), "marker", EVERYTHING)),
        ["a.txt"]
    );
    repo.write("large.txt", "marker");
    let hits = search(&source, Some(&segment), "marker", EVERYTHING);
    assert_eq!(paths(&hits), ["a.txt", "large.txt"]);
}

#[test]
fn does_not_leave_the_root_through_links() {
    let mut repo = Repo::with(&[
        ("dir/a.rs", "marker"),
        ("dir/sub/b.rs", "marker"),
        ("c.rs", "marker"),
    ]);
    repo.write("ignored/t.rs", "marker");
    repo.commit();
    repo.write(".gitignore", "ignored\n");
    let outside = repo.outside().join("outside");
    std::fs::create_dir_all(outside.join("sub")).unwrap();
    for name in ["a.rs", "t.rs", "sub/b.rs", "sub/new.rs"] {
        std::fs::write(outside.join(name), "marker outside").unwrap();
    }
    let source = repo.source();
    let segment = repo.index(&source);
    let hits = search(&source, Some(&segment), "marker", EVERYTHING);
    assert_eq!(
        paths(&hits),
        ["c.rs", "dir/a.rs", "dir/sub/b.rs", "ignored/t.rs"]
    );
    let hash = hits.iter().find(|hit| hit.path == "dir/a.rs").unwrap().hash;
    let mut text = Vec::new();
    assert!(source.text("dir/a.rs", hash, &mut text).unwrap());
    assert_eq!(text, b"marker");

    std::fs::rename(repo.path("dir"), repo.outside().join("moved")).unwrap();
    symlink(repo.outside().join("moved"), repo.path("dir")).unwrap();
    std::fs::remove_dir_all(repo.path("ignored")).unwrap();
    symlink(&outside, repo.path("ignored")).unwrap();
    symlink(outside.join("a.rs"), repo.path("link.rs")).unwrap();
    assert!(!source.text("dir/a.rs", hash, &mut text).unwrap());
    assert!(!source.text("../moved/a.rs", hash, &mut text).unwrap());
    for base in [Some(&segment), None] {
        assert_eq!(
            paths(&search(&source, base, "marker", EVERYTHING)),
            ["c.rs"]
        );
    }
    let rebuilt = repo.index(&source);
    assert_eq!(
        paths(&search(&source, Some(&rebuilt), "marker", EVERYTHING)),
        ["c.rs"]
    );
}
