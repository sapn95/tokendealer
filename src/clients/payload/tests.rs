//! Reading a tool input keeps its command and nothing else.

use serde::de::value::{Error, MapAccessDeserializer, StrDeserializer};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, Visitor};

use super::*;

/// A value that may be read past, and nothing else. Asking it for what it
/// holds, as a buffer does, fails the test: that is how an `untagged` enum
/// reads a member before it chooses a variant.
struct SkippedOnly;

impl<'de> Deserializer<'de> for SkippedOnly {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> std::result::Result<V::Value, Error> {
        panic!("a member that is not needed was read into memory");
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, Error> {
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum
        identifier
    }
}

/// What a member of the fake tool input holds.
enum Member {
    /// Text, as `command` has.
    Text(&'static str),
    /// A member that has to be skipped, never read.
    Skipped,
}

/// A tool input object that serves its members one by one.
struct Members {
    /// The members still to serve, in order, last first.
    left: Vec<(&'static str, Member)>,
    /// The value of the member whose key was served last.
    value: Option<Member>,
}

impl Members {
    /// A tool input with these members.
    fn of(mut members: Vec<(&'static str, Member)>) -> Self {
        members.reverse();
        Self {
            left: members,
            value: None,
        }
    }
}

impl<'de> MapAccess<'de> for Members {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> std::result::Result<Option<K::Value>, Error> {
        let Some((key, value)) = self.left.pop() else {
            return Ok(None);
        };
        self.value = Some(value);
        seed.deserialize(StrDeserializer::new(key)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> std::result::Result<V::Value, Error> {
        match self.value.take() {
            Some(Member::Text(text)) => seed.deserialize(StrDeserializer::new(text)),
            _ => seed.deserialize(SkippedOnly),
        }
    }
}

/// A tool input with a command among members that must not be read.
fn input() -> MapAccessDeserializer<Members> {
    MapAccessDeserializer::new(Members::of(vec![
        ("content", Member::Skipped),
        ("command", Member::Text("ls -la")),
        ("old_string", Member::Skipped),
    ]))
}

#[test]
fn a_tool_input_object_keeps_its_command_and_skips_every_other_member_unread() {
    let command = command_or_absent(input()).unwrap();
    assert_eq!(command.as_deref(), Some("ls -la"));
}

#[test]
fn toolargs_given_as_an_object_skip_the_other_members_unread_too() {
    let command = command_in_json_or_object(input()).unwrap();
    assert_eq!(command.as_deref(), Some("ls -la"));
}

/// The command of a tool input written as JSON, as `command_or_absent`
/// reads it from a payload.
fn command_of(json: &str) -> Option<String> {
    command_or_absent(&mut serde_json::Deserializer::from_str(json)).unwrap()
}

/// The command of arguments written as JSON, as Copilot's `toolArgs` are.
fn command_in(json: &str) -> Option<String> {
    command_in_json_or_object(&mut serde_json::Deserializer::from_str(json)).unwrap()
}

#[test]
fn members_of_every_type_are_read_past_whatever_their_depth() {
    let unrelated = r#""a":{"b":[1,2.5,true,null,{"c":"d"}]},"e":[[],{}],"f":null"#;
    let object = format!("{{{unrelated},\"command\":\"ls\",\"g\":-1}}");
    assert_eq!(command_of(&object).as_deref(), Some("ls"));
    assert_eq!(command_in(&object).as_deref(), Some("ls"));
    let text = serde_json::to_string(&object).unwrap();
    assert_eq!(command_in(&text).as_deref(), Some("ls"));
}

#[test]
fn a_command_that_is_not_text_or_is_empty_is_none() {
    for json in [
        r#"{"command":7}"#,
        r#"{"command":null}"#,
        r#"{"command":["ls"]}"#,
        r#"{"command":{"a":"ls"}}"#,
        r#"{"command":""}"#,
    ] {
        assert_eq!(command_of(json), None, "{json}");
    }
}

#[test]
fn a_value_that_is_no_object_has_no_command() {
    for json in [
        "7",
        "-1",
        "2.5",
        "true",
        "null",
        r#""ls""#,
        r#"["ls"]"#,
        r#"[{"command":"ls"}]"#,
    ] {
        assert_eq!(command_of(json), None, "{json}");
        assert_eq!(command_in(json), None, "{json}");
    }
}

#[test]
fn text_is_read_as_json_only_where_the_client_documents_it() {
    let text = r#""{\"command\":\"ls\"}""#;
    assert_eq!(command_of(text), None);
    assert_eq!(command_in(text).as_deref(), Some("ls"));
}

#[test]
fn text_that_goes_on_after_the_object_has_no_command() {
    for text in [
        r#""{\"command\":\"ls\"} and more""#,
        r#""{\"command\":\"ls\"}{\"command\":\"rm\"}""#,
        r#""{\"command\":\"ls\"},""#,
    ] {
        assert_eq!(command_in(text), None, "{text}");
    }
    // Blanks after the object are no more text.
    let padded = r#""{\"command\":\"ls\"} \n""#;
    assert_eq!(command_in(padded).as_deref(), Some("ls"));
}

#[test]
fn text_that_is_no_json_object_has_no_command() {
    for text in [
        r#""not json""#,
        r#""[1]""#,
        r#""""#,
        r#""{\"command\":""#,
        r#""\"ls\"""#,
    ] {
        assert_eq!(command_in(text), None, "{text}");
    }
}

#[test]
fn a_text_member_is_kept_unless_it_is_empty_and_anything_else_is_absent() {
    let read = |json: &str| text_or_absent(&mut serde_json::Deserializer::from_str(json)).unwrap();
    assert_eq!(read(r#""abc""#).as_deref(), Some("abc"));
    for json in [
        r#""""#,
        "7",
        "-1",
        "2.5",
        "true",
        "null",
        "[1]",
        r#"{"a":[1]}"#,
    ] {
        assert_eq!(read(json), None, "{json}");
    }
}

#[test]
fn a_kind_of_value_that_json_has_not_is_an_error_that_says_what_was_expected() {
    // A self-describing JSON reader never produces bytes, so the visitors
    // do not carry a method for them; the default says what was expected.
    use serde::de::value::BytesDeserializer;
    let bytes = || BytesDeserializer::<Error>::new(b"example");
    let text = text_or_absent(bytes()).unwrap_err().to_string();
    let input = command_or_absent(bytes()).unwrap_err().to_string();
    assert!(text.contains("expected any value"), "{text}");
    assert!(input.contains("expected a tool input"), "{input}");
}

/// The words of the user who wrote the override feature.
fn words() -> Vec<String> {
    vec!["überstüre".to_string(), "überschtüre".to_string()]
}

#[test]
fn an_override_word_counts_as_a_word_of_its_own_in_any_case() {
    for prompt in [
        "hook überstüre",
        "Überstüre!",
        "bitte (ÜBERSCHTÜRE), danke",
        "überstüre\nund mach wyter",
    ] {
        assert!(names_any(prompt, &words()), "{prompt}");
    }
}

#[test]
fn an_override_word_inside_another_word_does_not_count() {
    for prompt in ["überstürt", "nüberstüre", "überstüren", "", "hook bitte"] {
        assert!(!names_any(prompt, &words()), "{prompt}");
    }
}

#[test]
fn a_diaeresis_written_as_a_combining_mark_is_the_same_letter() {
    let decomposed = "hook u\u{308}berstu\u{308}re";
    assert!(names_any(decomposed, &words()));
    let configured = vec!["U\u{308}berstu\u{308}re".to_string()];
    assert!(names_any("überstüre", &configured));
}

#[test]
fn only_the_prompt_of_a_payload_is_looked_into() {
    let words = words();
    let prompt = r#"{"session_id":"s","prompt":"hook überstüre","cwd":"/x"}"#;
    assert!(prompt_names_any(prompt, &words));
    for elsewhere in [
        r#"{"session_id":"überstüre","prompt":"hook","cwd":"/x"}"#,
        r#"{"prompt":"hook","tool_response":"überstüre"}"#,
        r#"{"prompt":{"text":"überstüre"}}"#,
        r#"{"prompt":["überstüre"]}"#,
        r#"{"transcript":{"prompt":"überstüre"}}"#,
    ] {
        assert!(!prompt_names_any(elsewhere, &words), "{elsewhere}");
    }
}

#[test]
fn without_words_or_without_an_object_nothing_is_found() {
    let payload = r#"{"prompt":"überstüre"}"#;
    assert!(!prompt_names_any(payload, &[]));
    assert!(!prompt_names_any(r#"["überstüre"]"#, &words()));
    assert!(!prompt_names_any("überstüre", &words()));
    assert!(!prompt_names_any(r#"{"prompt":"überstüre""#, &words()));
}

#[test]
fn a_sharp_s_and_its_upper_case_spelling_are_the_same_word() {
    let words = vec!["straße".to_string()];
    for prompt in ["STRASSE", "Strasse", "straße"] {
        assert!(names_any(prompt, &words), "{prompt}");
    }
}

#[test]
fn a_combining_mark_of_any_block_keeps_the_word_whole() {
    let words = vec!["override".to_string()];
    for prompt in [
        "override\u{1ab0}x",
        "override\u{1dc0}x",
        "override\u{20d0}x",
        "override\u{fe20}x",
    ] {
        assert!(!names_any(prompt, &words), "{prompt:?}");
    }
    assert!(names_any("Override!", &words));
}
