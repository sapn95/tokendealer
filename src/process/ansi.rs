//! Removing terminal control sequences from a program's output.

/// The character every escape sequence starts with.
const ESC: char = '\u{1b}';

/// The character that ends an OSC sequence, besides `ESC \`.
const BEL: char = '\u{7}';

/// Where [`strip_ansi`] is in the text.
#[derive(Clone, Copy)]
enum Ansi {
    /// In ordinary text.
    Text,
    /// Right after `ESC`.
    Escape,
    /// After `ESC` and one or more intermediate characters, before the final
    /// character.
    Intermediate,
    /// In a CSI sequence, `ESC [`, before its final character.
    Csi,
    /// In an OSC sequence, `ESC ]`, before its end.
    Osc,
    /// In a device control (`ESC P`), start-of-string (`ESC X`), privacy
    /// message (`ESC ^`) or application command (`ESC _`) string, before its
    /// end. Only `ESC \` ends one; its text is never output.
    Control,
}

/// Remove ANSI escape sequences (colours, cursor movement) and carriage
/// returns from terminal output.
///
/// Removed are CSI sequences (`ESC [` up to the final character), OSC
/// sequences (`ESC ]` up to `BEL` or `ESC \`), the device control, start of
/// string, privacy message and application command strings (`ESC P`, `ESC X`,
/// `ESC ^`, `ESC _`, up to `ESC \`) and the short escapes: `ESC`, any
/// intermediate characters and one final character, which covers the
/// two-character ones and `ESC ( B`. Everything else stays, text that is not
/// ASCII included. A sequence that breaks off is dropped as far as it went,
/// and the text after it stays; only a string sequence without an end takes
/// the rest of the text with it.
pub fn strip_ansi(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut state = Ansi::Text;
    for c in text.chars() {
        state = step(state, c, &mut clean);
    }
    clean
}

/// Take one character in: keep it in `clean` or drop it, and say where that
/// leaves [`strip_ansi`].
fn step(state: Ansi, c: char, clean: &mut String) -> Ansi {
    match (state, c) {
        (Ansi::Osc, BEL) => Ansi::Text,
        // Either the `ESC \` that ends the sequence or the start of the next
        // one; the escape rules below handle both.
        (Ansi::Osc, ESC) => Ansi::Escape,
        (Ansi::Osc, _) => Ansi::Osc,
        // The text of these strings is data for the terminal, not for a
        // reader; only the `ESC \` that ends them lets it through.
        (Ansi::Control, ESC) => Ansi::Escape,
        (Ansi::Control, _) => Ansi::Control,
        (Ansi::Escape, '[') => Ansi::Csi,
        (Ansi::Escape, ']') => Ansi::Osc,
        (Ansi::Escape, 'P' | 'X' | '^' | '_') => Ansi::Control,
        (Ansi::Escape | Ansi::Intermediate, ' '..='/') => Ansi::Intermediate,
        (Ansi::Escape | Ansi::Intermediate, '0'..='~') => Ansi::Text,
        (Ansi::Csi, ' '..='?') => Ansi::Csi,
        (Ansi::Csi, '@'..='~') => Ansi::Text,
        // From here on the character is ordinary, also when it breaks a
        // sequence off: a line end must not vanish into a broken colour code.
        (_, ESC) => Ansi::Escape,
        (_, '\r') => Ansi::Text,
        (_, c) => {
            clean.push(c);
            Ansi::Text
        }
    }
}
