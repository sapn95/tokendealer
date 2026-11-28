//! `profile show`.

use super::support::Rig;
use crate::cli::profile::{pin_session, show};
use crate::clients::ClientKind;

#[test]
fn profile_show_for_a_named_directory_leaves_the_pin_of_the_session_out() {
    let mut rig = Rig::configured();
    let session = "CLAUDE_CODE_SESSION_ID".to_string();
    rig.env.insert(session, "example-session-1".to_string());
    let (cwd, other) = (rig.dir("elsewhere"), rig.dir("other"));
    let shown = rig.world(&cwd, |world| {
        pin_session(
            world,
            ClientKind::ClaudeCode,
            "example-session-1",
            "private",
        )
        .unwrap();
        let here = show(world, &cwd, None).unwrap().stdout;
        let there = show(world, &cwd, Some(&other)).unwrap().stdout;
        (here, there)
    });
    assert_eq!(shown.0, "private (pinned to this session)\n");
    assert!(shown.1.starts_with("none (no rule matches"), "{}", shown.1);
}
