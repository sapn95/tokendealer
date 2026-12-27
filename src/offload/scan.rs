//! The scan of a task before it is offloaded.
//!
//! It runs in memory on the text of the task and keeps nothing: a finding is
//! a rule id and a count, never what matched or where. It is a guard rail.
//! It cannot tell that a text holds no work data; it can only refuse a text
//! that plainly does. What it cannot see is listed in
//! `docs/guarantees-and-limits.md`.

use std::net::{Ipv4Addr, Ipv6Addr};

use super::charset;
use super::views::{Views, is_base64_char};

/// What the scan is told beyond the task: the words of the configuration and
/// the size limits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Words<'a> {
    /// Host names and domains.
    pub(crate) hosts: &'a [String],
    /// Ticket prefixes.
    pub(crate) ticket_prefixes: &'a [String],
    /// Words kept by hand.
    pub(crate) markers: &'a [String],
    /// Words collected from remotes.
    pub(crate) collected: &'a [String],
    /// The longest task in bytes.
    pub(crate) max_task_bytes: u64,
    /// The most lines of code.
    pub(crate) max_code_lines: u32,
}

/// A rule that fired, and how often.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Finding {
    /// The rule's id.
    pub(crate) rule: &'static str,
    /// How many times it fired over all views.
    pub(crate) hits: usize,
}

/// The least length a word of the configuration must have to be looked for
/// in the squashed view, where it could otherwise be found inside any longer
/// word.
const MIN_SQUASHED: usize = 4;

/// Suffixes of host names that are never public.
const PRIVATE_SUFFIXES: [&str; 10] = [
    "internal",
    "local",
    "lan",
    "corp",
    "intra",
    "intranet",
    "localdomain",
    "home",
    "arpa",
    "localhost",
];

/// Top-level domains a host name of three labels or more is looked for
/// under. Two labels, such as a domain on its own, are let through: most
/// are names of public projects; the work ones belong into `hosts`.
const PUBLIC_SUFFIXES: [&str; 20] = [
    "com", "net", "org", "io", "dev", "app", "cloud", "ch", "de", "at", "fr", "it", "eu", "uk",
    "us", "info", "biz", "co", "ai", "swiss",
];

/// Path beginnings that name a place on this machine.
const LOCAL_PATHS: [&str; 16] = [
    "~/",
    "~\\",
    "/users/",
    "/home/",
    "/etc/",
    "/private/",
    "/var/",
    "/tmp/",
    "/root/",
    "/opt/",
    "file:",
    "../",
    "..\\",
    "$home",
    "${home}",
    "%userprofile%",
];

/// Words before an `=` or `:` that make what follows a secret.
const SECRET_NAMES: [&str; 8] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "private_key",
];

/// Beginnings of well-known token formats.
const TOKEN_PREFIXES: [&str; 12] = [
    "-----begin",
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "sk-ant-",
    "akia",
];

/// File names of infrastructure code: not refused on their own.
const INFRA_FILES: [&str; 4] = [".tf", ".tfvars", ".hcl", "jenkinsfile"];

/// Scan `task` and return every rule that fired, in a fixed order. Empty
/// means the scan has nothing against the task. A task with a character
/// that is not allowed is refused on that alone: the other rules could be
/// fooled by it.
pub(crate) fn scan(task: &str, words: &Words) -> Vec<Finding> {
    let refused = charset::refused(task);
    if refused > 0 {
        return vec![Finding {
            rule: "charset",
            hits: refused,
        }];
    }
    let views = Views::of(task);
    // A decoding may bring back what the gate keeps out.
    let hidden = charset::refused(&views.decoded) + charset::refused(&views.unpacked);
    if hidden > 0 {
        return vec![Finding {
            rule: "charset",
            hits: hidden,
        }];
    }
    let mut findings = rules(task, &views, words);
    let others = !findings.is_empty();
    let infra = count_plain(&views, |view| {
        INFRA_FILES
            .iter()
            .map(|name| view.matches(name).count())
            .sum()
    });
    if others && infra > 0 {
        findings.push(Finding {
            rule: "infra_file",
            hits: infra,
        });
    }
    findings
}

/// Every rule but the character gate and `infra_file`, in order.
fn rules(task: &str, views: &Views, words: &Words) -> Vec<Finding> {
    let marker_list: Vec<&String> = words.markers.iter().chain(words.collected).collect();
    let counts = [
        ("work_host", hosts(views, words.hosts)),
        ("url", count_plain(views, url)),
        ("local_path", count_plain(views, local_path)),
        (
            "ticket_key",
            count_plain(views, |view| tickets(view, words)),
        ),
        ("aws_id", count_plain(views, aws_id)),
        (
            "arn",
            count_plain(views, |view| view.matches("arn:aws").count()),
        ),
        ("ip", count_plain(views, ip)),
        ("host", count_plain(views, host)),
        ("secret", count_plain(views, secret)),
        ("personal", count_plain(views, personal)),
        ("code_size", code_size(task, words)),
        ("marker", markers(views, &marker_list)),
    ];
    counts
        .into_iter()
        .filter(|(_, hits)| *hits > 0)
        .map(|(rule, hits)| Finding { rule, hits })
        .collect()
}

/// A rule's hits in the plain view where it fires most: a text that holds
/// the same host plainly and encoded counts each once.
fn count_plain(views: &Views, rule: impl Fn(&str) -> usize) -> usize {
    views
        .plain()
        .into_iter()
        .map(rule)
        .max()
        .unwrap_or_default()
}

/// Whether `c` may stand next to a word without being part of it.
fn is_boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| !c.is_alphanumeric() && c != '_')
}

/// How often `needle`, in lower case, stands in `view` as a word of its own:
/// what comes before and after it is no letter, digit or underscore.
fn whole_words(view: &str, needle: &str) -> usize {
    view.match_indices(needle)
        .filter(|(at, _)| {
            let before = view.get(..*at).and_then(|text| text.chars().next_back());
            let after = view
                .get(at + needle.len()..)
                .and_then(|text| text.chars().next());
            is_boundary(before) && is_boundary(after)
        })
        .count()
}

/// Rule `work_host`: a configured host or domain, as a word in a plain view,
/// and its first label, of [`MIN_SQUASHED`] characters or more, inside the
/// squashed view.
fn hosts(views: &Views, hosts: &[String]) -> usize {
    hosts
        .iter()
        .map(|host| {
            let host = host.to_lowercase();
            let plain = count_plain(views, |view| whole_words(view, &host));
            let stem: String = host
                .split('.')
                .next()
                .unwrap_or_default()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect();
            let squashed = if stem.chars().count() >= MIN_SQUASHED {
                views.squashed.matches(&stem).count()
            } else {
                0
            };
            plain.max(squashed)
        })
        .sum()
}

/// Rule `url`: a scheme with `://`, or a host that starts `www.`.
fn url(view: &str) -> usize {
    view.matches("://").count() + whole_words(view, "www")
}

/// Rule `local_path`: a path on this machine, a traversal, a Windows drive
/// or a share.
fn local_path(view: &str) -> usize {
    let named: usize = LOCAL_PATHS
        .iter()
        .map(|path| view.matches(path).count())
        .sum();
    let chars: Vec<char> = view.chars().collect();
    let drives = chars
        .windows(4)
        .filter(|w| {
            matches!(w, [before, letter, ':', '\\' | '/'] if letter.is_ascii_alphabetic()
                && is_boundary(Some(*before)))
        })
        .count();
    let start_drive =
        matches!(chars.as_slice(), [letter, ':', '\\' | '/', ..] if letter.is_ascii_alphabetic());
    named + drives + usize::from(start_drive) + view.matches("\\\\").count()
}

/// Rule `ticket_key`: a configured prefix, a dash and a digit.
fn tickets(view: &str, words: &Words) -> usize {
    words
        .ticket_prefixes
        .iter()
        .map(|prefix| {
            let key = format!("{}-", prefix.to_lowercase());
            view.match_indices(&key)
                .filter(|(at, _)| {
                    let before = view.get(..*at).and_then(|text| text.chars().next_back());
                    let after = view
                        .get(at + key.len()..)
                        .and_then(|text| text.chars().next());
                    is_boundary(before) && after.is_some_and(|c| c.is_ascii_digit())
                })
                .count()
        })
        .sum()
}

/// The maximal runs of `view` whose characters all pass `keep`.
fn runs(view: &str, keep: impl Fn(char) -> bool) -> impl Iterator<Item = &str> {
    view.split(move |c: char| !keep(c))
        .filter(|run| !run.is_empty())
}

/// Rule `aws_id`: a number of exactly twelve digits on its own.
fn aws_id(view: &str) -> usize {
    runs(view, |c| c.is_alphanumeric() || c == '_')
        .filter(|run| run.len() == 12 && run.chars().all(|c| c.is_ascii_digit()))
        .count()
}

/// Rule `ip`: an IPv4 or IPv6 address, an IPv4 one also with a port or a
/// prefix length. An IPv6 address needs three colons,
/// or two and a group of four hex digits, and a digit: `a::b` in code is not
/// taken for one.
fn ip(view: &str) -> usize {
    runs(view, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '_')
    })
    .filter(|run| {
        let run = run.trim_end_matches(['.', ':']);
        // A port or a scope after a colon leaves the IPv4 address in front.
        let v4 = run.split(':').any(|part| part.parse::<Ipv4Addr>().is_ok());
        let colons = run.matches(':').count();
        let long_group = run.split(':').any(|group| group.len() == 4);
        let v6 = run.parse::<Ipv6Addr>().is_ok()
            && run.chars().any(|c| c.is_ascii_digit())
            && (colons >= 3 || long_group);
        v4 || v6
    })
    .count()
}

/// Rule `host`: a dotted name under a suffix that is never public, or one of
/// three labels or more under a common public one.
fn host(view: &str) -> usize {
    runs(view, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '-')
    })
    .filter(|run| {
        let run = run.trim_matches(['.', '-']);
        let labels: Vec<&str> = run.split('.').collect();
        let well_formed = labels
            .iter()
            .all(|label| !label.is_empty() && label.chars().any(|c| c.is_ascii_alphabetic()));
        let Some(last) = labels.last() else {
            return false;
        };
        well_formed
            && labels.len() >= 2
            && (PRIVATE_SUFFIXES.contains(last)
                || (labels.len() >= 3 && PUBLIC_SUFFIXES.contains(last)))
    })
    .count()
}

/// Rule `secret`: well-known token formats, a JSON web token, a name that
/// says secret followed by a value, and long base64 or hex runs.
fn secret(view: &str) -> usize {
    let prefixed: usize = TOKEN_PREFIXES
        .iter()
        .map(|prefix| view.matches(prefix).count())
        .sum();
    let jwt = runs(view, |c| is_base64_char(c) || c == '.')
        .filter(|run| run.starts_with("eyj") && run.matches('.').count() >= 2)
        .count();
    let assigned: usize = SECRET_NAMES
        .iter()
        .map(|name| {
            view.match_indices(name)
                .filter(|(at, _)| assigns_value(view.get(at + name.len()..).unwrap_or_default()))
                .count()
        })
        .sum();
    let long = runs(view, is_base64_char)
        .filter(|run| run.len() >= 32 && opaque(run))
        .count();
    prefixed + jwt + assigned + long
}

/// Whether `rest`, what follows a secret's name, gives it a value: optional
/// quotes and blanks, `=` or `:`, then eight or more characters of a token.
fn assigns_value(rest: &str) -> bool {
    let rest = rest.trim_start_matches(['"', '\'', ' ', '\t']);
    let Some(value) = rest.strip_prefix(['=', ':']) else {
        return false;
    };
    let value = value.trim_start_matches(['"', '\'', ' ', '\t', '=']);
    value.chars().take_while(|c| is_base64_char(*c)).count() >= 8
}

/// Whether a long run looks like a key rather than a word: hex digits with a
/// digit among them, or letters of both cases and digits.
fn opaque(run: &str) -> bool {
    let digits = run.chars().any(|c| c.is_ascii_digit());
    let hex = run.chars().all(|c| c.is_ascii_hexdigit());
    // The views are in lower case, so the mix of cases is gone; a run of
    // letters, digits and base64 signs with no word break stands for it.
    let mixed = digits && run.chars().any(|c| c.is_ascii_alphabetic()) && !run.contains('_');
    (hex && digits) || mixed
}

/// Rule `personal`: e-mail addresses, Swiss phone numbers, social security
/// and IBAN numbers, and `@name` handles that do not start a line.
fn personal(view: &str) -> usize {
    let mail = runs(view, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-' | '@')
    })
    .filter(|run| {
        run.split_once('@').is_some_and(|(user, domain)| {
            !user.is_empty() && domain.contains('.') && !domain.starts_with('.')
        })
    })
    .count();
    let digits_after = |prefix: &str| {
        view.match_indices(prefix)
            .filter(|(at, _)| {
                let rest = view.get(at + prefix.len()..).unwrap_or_default();
                let digits = rest
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || matches!(c, ' ' | '.' | '-'))
                    .filter(char::is_ascii_digit)
                    .count();
                digits >= 8
            })
            .count()
    };
    let phone = digits_after("+41") + digits_after("0041");
    let ahv = digits_after("756.");
    let iban = view
        .match_indices("ch")
        .filter(|(at, _)| {
            let before = view.get(..*at).and_then(|text| text.chars().next_back());
            let rest = view.get(at + 2..).unwrap_or_default();
            let number: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == ' ')
                .filter(|c| *c != ' ')
                .collect();
            is_boundary(before)
                && number.len() >= 19
                && number.chars().take(2).all(|c| c.is_ascii_digit())
        })
        .count();
    let handles = view
        .lines()
        .map(|line| {
            let body = line.trim_start();
            let at_start = usize::from(body.starts_with('@'));
            whole_handles(body).saturating_sub(at_start)
        })
        .sum::<usize>();
    mail + phone + ahv + iban + handles
}

/// The `@name` handles of a line that are not part of an e-mail address.
fn whole_handles(line: &str) -> usize {
    line.match_indices('@')
        .filter(|(at, _)| {
            let before = line.get(..*at).and_then(|text| text.chars().next_back());
            let after = line.get(at + 1..).and_then(|text| text.chars().next());
            is_boundary(before) && after.is_some_and(|c| c.is_ascii_alphabetic())
        })
        .count()
}

/// Rule `code_size`: a task above `max_task_bytes`, or with more lines of
/// code than `max_code_lines`. The hit count is the number of limits broken.
fn code_size(task: &str, words: &Words) -> usize {
    let too_long = u64::try_from(task.len()).map_or(true, |len| len > words.max_task_bytes);
    let lines = code_lines(task);
    let too_much_code = u32::try_from(lines).map_or(true, |lines| lines > words.max_code_lines);
    usize::from(too_long) + usize::from(too_much_code)
}

/// How many lines of `task` are code: every line inside a fence of three
/// backticks or tildes, and every other line that looks like code.
pub(super) fn code_lines(task: &str) -> usize {
    let mut fenced = false;
    let mut count = 0usize;
    for line in task.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced || looks_like_code(line) {
            count += 1;
        }
    }
    count
}

/// Whether a line outside a fence looks like code: indented by a tab or
/// four blanks, or ending in a brace or a semicolon, or starting with a
/// keyword of a common language, or holding an operator of one.
fn looks_like_code(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let indented = line.starts_with('\t') || line.starts_with("    ");
    let ends = trimmed.ends_with(['{', '}', ';', ')']) || trimmed == "]" || trimmed.ends_with("=>");
    let keywords = [
        "fn ",
        "pub ",
        "let ",
        "const ",
        "def ",
        "class ",
        "import ",
        "from ",
        "#include",
        "func ",
        "var ",
        "return ",
        "if (",
        "for (",
        "resource \"",
        "module \"",
        "variable \"",
        "data \"",
        "provider \"",
        "#!/",
    ];
    let starts = keywords.iter().any(|keyword| trimmed.starts_with(keyword));
    let operators = ["::", "->", "=>", "&&", "||", "!=", "==", " = {", "();"];
    let holds = operators.iter().any(|operator| trimmed.contains(operator));
    indented || ends || starts || holds
}

/// Rule `marker`: a configured word, as a word in a plain view, and inside
/// the squashed view when it has [`MIN_SQUASHED`] letters and digits or
/// more.
fn markers(views: &Views, markers: &[&String]) -> usize {
    markers
        .iter()
        .map(|marker| {
            let marker = marker.to_lowercase();
            let plain = count_plain(views, |view| whole_words(view, &marker));
            let squashed: String = marker.chars().filter(|c| c.is_alphanumeric()).collect();
            let inside = if squashed.chars().count() >= MIN_SQUASHED {
                views.squashed.matches(&squashed).count()
            } else {
                0
            };
            plain.max(inside)
        })
        .sum()
}

/// The findings as the refusal says them: `rule (n hits)`, joined.
pub(crate) fn described(findings: &[Finding]) -> String {
    let parts: Vec<String> = findings
        .iter()
        .map(|finding| {
            let unit = if finding.hits == 1 { "hit" } else { "hits" };
            format!("{} ({} {unit})", finding.rule, finding.hits)
        })
        .collect();
    parts.join(", ")
}
