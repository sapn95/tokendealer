use super::*;

#[test]
fn an_empty_key_is_refused() {
    assert_eq!(key_fault(""), Some("is empty"));
}

#[test]
fn an_absolute_key_is_refused() {
    assert_eq!(key_fault("/etc/example.json"), Some("is absolute"));
}

#[test]
fn a_key_with_a_backslash_is_refused() {
    assert_eq!(
        key_fault("pots\\kiro-work.json"),
        Some("contains a backslash")
    );
}

#[test]
fn a_key_with_a_colon_is_refused() {
    assert_eq!(key_fault("C:example.json"), Some("contains a colon"));
}

#[test]
fn a_key_with_a_nul_is_refused() {
    assert_eq!(key_fault("pots/kiro\0work.json"), Some("contains a NUL"));
}

#[test]
fn a_key_with_an_empty_component_is_refused() {
    for key in ["pots//kiro-work.json", "pots/"] {
        assert_eq!(key_fault(key), Some("has an empty component"), "{key}");
    }
}

#[test]
fn a_key_with_a_component_of_dots_is_refused() {
    for key in ["./pins.json", "pots/../pins.json", "..", "pots/.../x.json"] {
        let fault = Some("has a component made only of dots");
        assert_eq!(key_fault(key), fault, "{key}");
    }
}

#[test]
fn the_key_of_the_lock_file_is_refused() {
    assert_eq!(key_fault(LOCK_FILE), Some("names the lock file"));
}

#[test]
fn a_spelling_that_reaches_the_lock_file_on_another_system_is_refused() {
    // A volume that folds case, and Windows with its trimmed dots and
    // blanks, open the lock file by each of these.
    for key in [".LOCK", ".Lock", ".lock.", ".lock..", ".lock ", ".LOCK. "] {
        assert_eq!(key_fault(key), Some("names the lock file"), "{key:?}");
    }
    for key in [".lock.json", "x/.lock", "lock", ".locks", "pots/.LOCK"] {
        assert_eq!(key_fault(key), None, "{key:?}");
    }
}

#[test]
fn the_keys_this_crate_builds_are_accepted() {
    let keys = [
        PINS.to_string(),
        reading_key("kiro-work"),
        sessions_dir(ClientKind::ClaudeCode),
        session_key(ClientKind::Copilot, SESSION_ID),
        "kiro/kiro-work.calibration.json".to_string(),
    ];
    for key in keys {
        assert_eq!(key_fault(&key), None, "{key}");
    }
}

#[test]
fn every_operation_refuses_a_malformed_key_as_a_usage_error() {
    let (_dir, store) = store();
    let key = "../escape.json";
    let fault = format!("state key {key:?} has a component made only of dots");
    assert_eq!(usage(store.read::<u64>(key).map(|_| ())), fault);
    assert_eq!(usage(store.read_strict::<u64>(key).map(|_| ())), fault);
    assert_eq!(usage(store.write(key, &1_u64)), fault);
    assert_eq!(
        usage(store.update_strict(key, |n: &mut u64| *n += 1)),
        fault
    );
    assert_eq!(usage(store.sweep(key, THEN).map(|_| ())), fault);
}

#[test]
fn a_refused_key_touches_nothing_on_disk() {
    let (dir, store) = store();
    // Without the refusal each of these would create `new` or the lock
    // file before climbing out of the root.
    let key = "new/../../escape.json";
    assert!(store.write(key, &1_u64).is_err());
    assert!(store.update_strict(key, |n: &mut u64| *n += 1).is_err());
    assert_eq!(names(store.root()), Vec::<String>::new());
    assert_eq!(names(dir.path()), ["state"]);
}

#[test]
fn a_session_key_names_the_client_and_the_tamed_id() {
    assert_eq!(
        session_key(ClientKind::ClaudeCode, "a/b"),
        "sessions/claude-code/a_b.json"
    );
}

#[test]
fn letters_digits_dot_underscore_and_hyphen_are_kept() {
    let kept = "ABCXYZ-abcxyz_0189.json";
    assert_eq!(safe_name(kept), kept);
}

#[test]
fn a_real_session_id_stays_unchanged() {
    assert_eq!(safe_name(SESSION_ID), SESSION_ID);
}

#[test]
fn separators_spaces_and_punctuation_become_underscores() {
    assert_eq!(
        safe_name("a/b\\c:d e*f?g\"h<i>j|k"),
        "a_b_c_d_e_f_g_h_i_j_k"
    );
}

#[test]
fn control_characters_become_underscores() {
    assert_eq!(safe_name("a\0b\nc\td\u{7f}e"), "a_b_c_d_e");
}

#[test]
fn each_character_outside_ascii_becomes_one_underscore() {
    // Two letters with an accent, one emoji-free wide character, one
    // letter that only looks like a Latin `a`.
    assert_eq!(safe_name("é-ü-語-а"), "_-_-_-_");
}

#[test]
fn a_long_name_is_cut_to_eighty_characters() {
    let long = "a".repeat(MAX_NAME_CHARS + 20);
    assert_eq!(safe_name(&long), "a".repeat(MAX_NAME_CHARS));
}

#[test]
fn a_name_of_exactly_eighty_characters_is_kept_whole() {
    let exact = "b".repeat(MAX_NAME_CHARS);
    assert_eq!(safe_name(&exact), exact);
}

#[test]
fn the_cut_counts_characters_and_never_splits_one() {
    // Seventy-nine one-byte characters, then two-byte ones: a cut at
    // eighty bytes would fall inside the first `é`.
    let text = format!("{}{}", "a".repeat(MAX_NAME_CHARS - 1), "é".repeat(5));
    let expected = format!("{}_", "a".repeat(MAX_NAME_CHARS - 1));
    assert_eq!(safe_name(&text), expected);
}

#[test]
fn empty_text_becomes_an_underscore() {
    assert_eq!(safe_name(""), "_");
}

#[test]
fn a_name_made_only_of_dots_becomes_an_underscore() {
    for dots in [".", "..", "...", &".".repeat(MAX_NAME_CHARS + 20)] {
        assert_eq!(safe_name(dots), "_", "{dots}");
    }
}

#[test]
fn dots_next_to_other_characters_are_kept() {
    assert_eq!(safe_name("..a"), "..a");
    assert_eq!(safe_name(".hidden"), ".hidden");
}

#[test]
fn a_path_traversal_attempt_becomes_one_harmless_component() {
    let name = safe_name("../../etc/passwd");
    assert_eq!(name, ".._.._etc_passwd");
    assert_eq!(key_fault(&format!("pots/{name}.json")), None);
}

#[test]
fn a_windows_drive_path_loses_its_colon_and_backslashes() {
    assert_eq!(
        safe_name("C:\\Users\\example-user"),
        "C__Users_example-user"
    );
}

#[test]
fn every_windows_device_name_gets_an_underscore_in_front() {
    let names = device_names();
    assert_eq!(names.len(), 4 + 2 * 9);
    for name in names {
        assert_eq!(safe_name(&name), format!("_{name}"));
    }
}

#[test]
fn a_device_name_is_recognised_in_any_case() {
    for name in device_names() {
        let lower = name.to_ascii_lowercase();
        assert_eq!(safe_name(&lower), format!("_{lower}"));
    }
    assert_eq!(safe_name("cOm7"), "_cOm7");
}

#[test]
fn only_the_part_before_the_first_dot_makes_a_device_name() {
    assert_eq!(safe_name("NUL.json"), "_NUL.json");
    assert_eq!(safe_name("aux.tar.gz"), "_aux.tar.gz");
    assert_eq!(safe_name("LPT1."), "_LPT1.");
    assert_eq!(safe_name("example.CON"), "example.CON");
    assert_eq!(safe_name("example.nul.json"), "example.nul.json");
}

#[test]
fn a_name_that_only_resembles_a_device_name_is_kept() {
    let kept = [
        "CONSOLE", "NULL", "AUX1", "COM", "LPT", "COM0", "LPT0", "COM10", "LPT1a", "_CON", "CON_",
        "CON-1",
    ];
    for name in kept {
        assert_eq!(safe_name(name), name);
    }
}

#[test]
fn a_device_name_followed_by_a_colon_is_no_device_name_any_more() {
    // The colon has become an underscore before the name is looked at.
    assert_eq!(safe_name("COM1:"), "COM1_");
}

#[test]
fn a_device_name_with_its_underscore_still_fits_in_eighty_characters() {
    let extension = "a".repeat(MAX_NAME_CHARS - "CON.".len());
    let name = safe_name(&format!("CON.{extension}"));
    // The underscore is paid for with the last character.
    let expected = format!("_CON.{}", "a".repeat(extension.len() - 1));
    assert_eq!(name, expected);
    assert_eq!(name.chars().count(), MAX_NAME_CHARS);
}

#[test]
fn a_pot_named_like_a_device_gets_a_file_that_is_no_device() {
    // Without the underscore the file would be `nul.json`, which Windows
    // takes for the device.
    assert_eq!(reading_key("nul"), "pots/_nul.json");
}
