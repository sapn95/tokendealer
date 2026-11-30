use super::*;

#[test]
fn a_reading_is_stored_under_the_key_of_its_pot() {
    let (_dir, store) = store();
    let reading = Reading {
        pot: "kiro-work".to_string(),
        observed_at: THEN,
        source: "kiro-usage".to_string(),
        estimate: false,
        windows: Vec::new(),
        note: Some("199.4 credits used this month, limit unknown".to_string()),
    };
    store.put_reading(&reading).unwrap();
    assert!(store.root().join("pots").join("kiro-work.json").is_file());
    assert_eq!(store.reading("kiro-work").unwrap(), Some(reading));
}

#[test]
fn a_reading_that_does_not_parse_counts_as_none() {
    let (_dir, store) = store();
    fs::create_dir(store.root().join("pots")).unwrap();
    let torn = "{\"pot\": \"kiro-work\", \"observed_at\": 17";
    fs::write(store.root().join("pots").join("kiro-work.json"), torn).unwrap();
    assert_eq!(store.reading("kiro-work").unwrap(), None);
}

#[test]
fn a_pot_id_that_tries_to_climb_stays_below_the_root() {
    let (dir, store) = store();
    let reading = Reading {
        pot: "../../escape".to_string(),
        observed_at: THEN,
        source: "example-source".to_string(),
        estimate: true,
        windows: Vec::new(),
        note: None,
    };
    store.put_reading(&reading).unwrap();
    assert_eq!(names(&store.root().join("pots")), [".._.._escape.json"]);
    assert_eq!(names(dir.path()), ["state"]);
}

#[test]
fn missing_pins_are_no_pins() {
    let (_dir, store) = store();
    assert_eq!(store.pins().unwrap(), Pins::default());
}

#[test]
fn pins_that_do_not_parse_are_an_error_and_not_no_pins() {
    let (_dir, store) = store();
    let path = plant_pins(&store, TORN_PINS);
    assert_eq!(io_fault(store.pins()), (io::ErrorKind::InvalidData, path));
}

#[test]
fn updating_the_pins_adds_to_the_pins_that_are_there() {
    let (_dir, store) = store();
    let pin = |dir: &str, profile: &str| (dir.to_string(), profile.to_string());
    let (work, private) = (
        pin("/home/example-user/work", "work"),
        pin("/home/example-user/own", "private"),
    );
    for (dir, profile) in [work.clone(), private.clone()] {
        store
            .update_pins(|pins| pins.dirs.insert(dir, profile))
            .unwrap();
    }
    assert_eq!(store.pins().unwrap().dirs, BTreeMap::from([work, private]));
}

#[test]
fn updating_the_pins_returns_what_the_change_returned() {
    let (_dir, store) = store();
    let dir = "/home/example-user/work".to_string();
    let returned = store
        .update_pins(|pins| pins.dirs.insert(dir, "work".to_string()))
        .unwrap();
    // `insert` returns the previous value, and there was none.
    assert_eq!(returned, None);
}

#[test]
fn updating_pins_that_do_not_parse_fails_and_leaves_the_file_as_it_is() {
    let (_dir, store) = store();
    let path = plant_pins(&store, TORN_PINS);
    let (kind, _) = io_fault(store.update_pins(|pins| pins.dirs.clear()));
    assert_eq!(kind, io::ErrorKind::InvalidData);
    assert_eq!(fs::read_to_string(path).unwrap(), TORN_PINS);
}

#[test]
fn a_session_without_a_record_is_none() {
    let (_dir, store) = store();
    assert_eq!(store.session(ClientKind::Kiro, SESSION_ID).unwrap(), None);
}

#[test]
fn updating_a_session_without_a_record_starts_from_an_empty_one() {
    let (_dir, store) = store();
    let before = store
        .update_session(ClientKind::Kiro, SESSION_ID, |session| session.clone())
        .unwrap();
    assert_eq!(before, Session::default());
}

#[test]
fn a_session_reads_back_what_its_update_stored() {
    let (_dir, store) = store();
    store
        .update_session(ClientKind::Kiro, SESSION_ID, |session| {
            session.pinned_profile = Some("work".to_string());
            session.last_seen = THEN;
        })
        .unwrap();
    let expected = Session {
        pinned_profile: Some("work".to_string()),
        last_seen: THEN,
        ..Session::default()
    };
    assert_eq!(
        store.session(ClientKind::Kiro, SESSION_ID).unwrap(),
        Some(expected)
    );
}

#[test]
fn the_record_of_a_session_belongs_to_one_client() {
    let (_dir, store) = store();
    store
        .update_session(ClientKind::Kiro, SESSION_ID, |session| {
            session.last_seen = THEN;
        })
        .unwrap();
    assert_eq!(
        store.session(ClientKind::Copilot, SESSION_ID).unwrap(),
        None
    );
}

#[test]
fn a_session_record_that_does_not_parse_is_an_error_and_not_no_record() {
    let (_dir, store) = store();
    let path = plant_session(&store, "{\"pinned_profile\": \"wo");
    assert_eq!(
        io_fault(store.session(ClientKind::Kiro, SESSION_ID)),
        (io::ErrorKind::InvalidData, path)
    );
}

#[test]
fn updating_a_session_record_that_does_not_parse_fails_and_leaves_it_as_it_is() {
    let (_dir, store) = store();
    let torn = "{\"pinned_profile\": \"wo";
    let path = plant_session(&store, torn);
    let result = store.update_session(ClientKind::Kiro, SESSION_ID, |session| {
        session.last_seen = THEN;
    });
    let (kind, _) = io_fault(result);
    assert_eq!(kind, io::ErrorKind::InvalidData);
    assert_eq!(fs::read_to_string(path).unwrap(), torn);
}

#[test]
fn a_session_record_with_fields_this_build_does_not_know_still_reads() {
    let (_dir, store) = store();
    // Two fields no version of this program writes.
    let old = serde_json::json!({
        "pinned_profile": "work",
        "pot": "kiro-work",
        "cwd": "/home/example-user/work/example",
        "first_seen": THEN,
        "last_seen": THEN + 60,
        "prompts": 3,
        "notified": ["brief"],
    });
    plant_session(&store, &serde_json::to_string_pretty(&old).unwrap());
    let expected = Session {
        pinned_profile: Some("work".to_string()),
        pot: Some("kiro-work".to_string()),
        cwd: Some("/home/example-user/work/example".to_string()),
        last_seen: THEN + 60,
        notified: vec!["brief".to_string()],
        override_since: None,
        override_asked_for: Vec::new(),
    };
    assert_eq!(
        store.session(ClientKind::Kiro, SESSION_ID).unwrap(),
        Some(expected)
    );
}

#[test]
fn a_session_record_holds_five_fields_and_nothing_about_prompts() {
    let written = serde_json::to_value(Session::default()).unwrap();
    let fields: Vec<&str> = written
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        ["pinned_profile", "pot", "cwd", "last_seen", "notified"]
    );
}

#[test]
fn an_overridden_session_adds_only_the_time_of_the_override() {
    let session = Session {
        override_since: Some(THEN),
        ..Session::default()
    };
    let written = serde_json::to_value(session).unwrap();
    let fields: Vec<&str> = written
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        [
            "pinned_profile",
            "pot",
            "cwd",
            "last_seen",
            "notified",
            "override_since"
        ]
    );
}
