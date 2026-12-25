//! Writing the hook files of a client, carefully.
//!
//! These files belong to the user and to other tools. So `install` shows what
//! it would change before it changes anything, writes only where the file is
//! still what it showed, keeps a backup of every file it shares with others,
//! and leaves every entry that is not its own exactly as it was.

mod apply;
mod b64;
mod diff;
mod files;
mod hook;
mod mask;
mod plan;
mod preview;
mod shell;

pub use apply::{Outcome, apply, apply_private};
pub use b64::{b64_decode, b64_encode};
pub use diff::diff;
pub use files::{create_private_dirs, read_text, write_new_private};
pub use hook::{hook_command, is_hook, is_ours};
pub use plan::{
    COMMAND_MARKER, COMMAND_NAME, COMMAND_PURPOSE, command_plan, foreign_commands, plans,
};
pub use preview::preview;
pub(crate) use preview::preview_with;
pub use shell::{Shell, quote_program, shown_word};

#[cfg(test)]
mod tests;
