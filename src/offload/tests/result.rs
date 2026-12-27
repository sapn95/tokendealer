//! What comes back from a run: the client's answer, the files and the frame.

use std::fs;

use super::super::result::{
    Caps, Collected, MAX_ERROR_BYTES, Produced, UNTRUSTED, boundary_clashes, clean, collect, frame,
    parse, safe_name, scrub_errors,
};

/// Room for everything.
const WIDE: Caps = Caps {
    files: 50,
    bytes: 1 << 20,
};

#[test]
fn the_last_json_line_is_the_result() {
    let out = b"a warning\n{\"is_error\":false,\"result\":\"done\",\"total_cost_usd\":0.25}\n";
    let parsed = parse(out).unwrap();
    assert!(!parsed.is_error);
    assert_eq!(parsed.result.as_deref(), Some("done"));
    assert_eq!(parsed.total_cost_usd, Some(0.25));
}

#[test]
fn a_result_over_several_lines_is_read_too() {
    let parsed = parse(b"{\n\"is_error\": true\n}\n").unwrap();
    assert!(parsed.is_error);
    assert_eq!(parsed.result, None);
}

#[test]
fn what_is_no_result_is_none() {
    assert!(parse(b"plain text").is_none());
    assert!(parse(&[0xff, 0xfe]).is_none());
    assert!(parse(b"").is_none());
}

#[test]
fn files_are_collected_in_name_order_with_their_paths() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src/a")).unwrap();
    fs::write(dir.path().join("b.txt"), "b").unwrap();
    fs::write(dir.path().join("a.txt"), "a").unwrap();
    fs::write(dir.path().join("src/a/lib.rs"), "fn x() {}").unwrap();
    let collected = collect(dir.path(), WIDE);
    let names: Vec<&str> = collected
        .files
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["a.txt", "b.txt", "src/a/lib.rs"]);
    assert_eq!(collected.skipped, 0);
    assert_eq!(collected.bytes(), 11);
}

#[test]
fn bad_names_binary_files_deep_trees_and_overflow_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("-flag"), "x").unwrap();
    fs::write(root.join("a b"), "x").unwrap();
    fs::write(root.join("bin"), [0xff, 0x00]).unwrap();
    fs::write(root.join("big"), vec![b'x'; 256 * 1024 + 1]).unwrap();
    fs::create_dir_all(root.join("1/2/3/4")).unwrap();
    fs::write(root.join("1/2/3/4/deep"), "x").unwrap();
    fs::write(root.join("1/2/3/ok"), "x").unwrap();
    let collected = collect(root, WIDE);
    let names: Vec<&str> = collected
        .files
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["1/2/3/ok"]);
    assert_eq!(collected.skipped, 5);
}

#[test]
fn the_caps_on_files_and_bytes_hold() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        fs::write(dir.path().join(name), "12345").unwrap();
    }
    let by_count = collect(
        dir.path(),
        Caps {
            files: 2,
            bytes: 100,
        },
    );
    assert_eq!((by_count.files.len(), by_count.skipped), (2, 1));
    let by_bytes = collect(
        dir.path(),
        Caps {
            files: 9,
            bytes: 12,
        },
    );
    assert_eq!((by_bytes.files.len(), by_bytes.skipped), (2, 1));
}

#[test]
fn a_missing_directory_counts_as_skipped() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(collect(&dir.path().join("gone"), WIDE).skipped, 1);
}

#[cfg(unix)]
#[test]
fn links_are_never_followed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret"), dir.path().join("file")).unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("dir")).unwrap();
    let collected = collect(dir.path(), WIDE);
    assert!(collected.files.is_empty());
    assert_eq!(collected.skipped, 2);
}

#[test]
fn safe_names_are_plain_relative_paths() {
    for name in ["a", "src/lib.rs", "a-b_c.d"] {
        assert!(safe_name(name), "{name}");
    }
    for name in [
        "",
        "/a",
        "a//b",
        "./a",
        "a/../b",
        "-a",
        "a/-b",
        "a b",
        "ä",
        &"a".repeat(121),
    ] {
        assert!(!safe_name(name), "{name}");
    }
}

#[test]
fn escapes_and_controls_are_cleaned_out() {
    assert_eq!(clean("a\u{1b}[31mred\u{1b}[0m\r\u{7}\tb\n"), "ared\tb\n");
}

#[test]
fn tokens_are_hidden_in_errors_and_the_line_is_capped() {
    let scrubbed =
        scrub_errors(b"failed: sk-ant-abc Bearer and\nAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA end");
    assert_eq!(scrubbed, "failed: [hidden] [hidden] and [hidden] end");
    let long = scrub_errors("é".repeat(400).as_bytes());
    assert!(long.len() <= MAX_ERROR_BYTES);
}

#[test]
fn the_frame_marks_the_output_as_untrusted() {
    let collected = Collected {
        files: vec![Produced {
            name: "a.rs".to_string(),
            content: "fn a() {}".to_string(),
        }],
        skipped: 2,
    };
    let framed = frame("b0", "the answer\u{1b}[2J", &collected);
    assert_eq!(
        framed,
        format!(
            "{UNTRUSTED}\n=== BEGIN b0 answer ===\nthe answer\n\
             === b0 file a.rs (9 bytes) ===\nfn a() {{}}\n\
             === b0 2 file(s) left out ===\n=== END b0 ===\n"
        )
    );
}

#[test]
fn a_boundary_that_stands_in_the_content_clashes() {
    let collected = Collected {
        files: vec![Produced {
            name: "f".to_string(),
            content: "has b1".to_string(),
        }],
        skipped: 0,
    };
    assert!(boundary_clashes("b0", "b0", &Collected::default()));
    assert!(boundary_clashes("b1", "", &collected));
    assert!(!boundary_clashes("b2", "", &collected));
}
