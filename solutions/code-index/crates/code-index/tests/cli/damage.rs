use super::setup::{Lab, found};

fn lab() -> Lab {
    let lab = Lab::with("shop", &[("a.rs", "marker"), ("b.rs", "marker word")]);
    lab.ok("shop", &["search", "marker"]);
    lab
}

#[test]
fn a_damaged_segment_is_replaced_without_an_error() {
    let lab = lab();
    let good = std::fs::read(lab.segment("shop")).unwrap();
    let mut cases = vec![Vec::new(), good[..good.len() / 2].to_vec()];
    for at in (0..good.len()).step_by(good.len() / 24) {
        let mut bytes = good.clone();
        bytes[at] ^= 0x55;
        cases.push(bytes);
    }
    for bytes in cases {
        std::fs::write(lab.segment("shop"), bytes).unwrap();
        let ran = lab.run("shop", &["search", "marker"]);
        assert_eq!((ran.code, ran.err.as_str()), (0, ""));
        assert_eq!(found(&ran.out), ["a.rs", "b.rs"]);
    }
}

#[test]
fn an_older_generation_answers_while_the_newest_is_damaged() {
    let lab = lab();
    let old = lab.segment("shop");
    let name = old.file_name().unwrap().to_str().unwrap();
    let newer = old.with_file_name(name.replace("-g1.", "-g7."));
    std::fs::write(&newer, "damaged").unwrap();
    assert_eq!(found(&lab.ok("shop", &["search", "marker"])).len(), 2);
    lab.wait_for("shop", |names| {
        names.len() == 1 && names[0].ends_with("-g8.seg")
    });
}

#[test]
fn files_of_other_versions_are_left_alone_until_the_project_is_removed() {
    let lab = lab();
    let own = lab.segment("shop");
    let name = own.file_name().unwrap().to_str().unwrap().to_owned();
    let bytes = std::fs::read(&own).unwrap();
    let mut foreign_header = bytes.clone();
    let version = bytes
        .windows(4)
        .take(16)
        .position(|part| part == 2_u32.to_le_bytes())
        .unwrap();
    foreign_header[version] = 99;
    let foreign = [
        (name.replace("-f2-", "-f9-"), b"newer format".to_vec()),
        (name.replace("-f2-", "-f1-"), bytes.clone()),
        (name.replace("-t1-", "-t0-"), bytes),
        (
            name.replace("-g1.seg", "-g3.tmp").replace("-f2-", "-f9-"),
            b"building".to_vec(),
        ),
    ];
    for (name, bytes) in &foreign {
        std::fs::write(own.with_file_name(name), bytes).unwrap();
    }
    lab.write("shop/c.rs", "marker");
    lab.ok("", &["project", "refresh", "shop"]);
    assert_eq!(found(&lab.ok("shop", &["search", "marker"])).len(), 3);
    lab.ok("", &["prune"]);
    let files = lab.files("shop");
    assert_eq!(files.len(), 5);
    for (name, bytes) in &foreign {
        assert_eq!(files.get(name), Some(bytes));
    }
    assert!(
        lab.ok("", &["doctor"])
            .contains("4 files belong to another version")
    );
    lab.ok("", &["project", "remove", "shop"]);
    assert!(lab.names("shop").is_empty());
}
