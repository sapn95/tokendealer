//! Reducing a remote URL to `host/path`.

/// The longest remote URL that is kept, in characters. A remote is shown to
/// the user and to the assistant, and no real one comes near this.
pub(super) const MAX_REMOTE_CHARS: usize = 200;

/// Reduce a remote URL to `host/path`: lower-case host, no scheme, no user or
/// password, no port, no `.git` suffix and no trailing slash.
///
/// `git@git.example.com:team/repo.git`, `ssh://git@git.example.com:7999/team/repo.git`
/// and `https://user:secret@git.example.com/team/repo` all become
/// `git.example.com/team/repo`. A local path or anything without a host is
/// `None`. The credentials of a URL never appear in the result.
pub fn normalize_remote(url: &str) -> Option<String> {
    let url = url.trim();
    // The result is shown to the user, and a control character in it could
    // rewrite the terminal. No real remote has one.
    if url.chars().any(char::is_control) {
        return None;
    }
    let (authority, path) = match url.split_once("://") {
        Some((scheme, rest)) => url_parts(scheme, rest)?,
        None => scp_parts(url)?,
    };
    // An `@` belongs in front of the host. One behind it means the text was
    // split in the wrong place, as a password with a slash or a colon in it
    // does, and the path would then show a piece of that password.
    if path.contains('@') {
        return None;
    }
    let host = host_of(authority)?;
    let path = repository_path(path);
    let remote = if path.is_empty() {
        host
    } else {
        format!("{host}/{path}")
    };
    // The result is shown to the user and to the assistant, and free text
    // could talk to the assistant. No real host and path has a blank or
    // anything outside this set; the brackets are those of an IPv6 address.
    // It is checked after the user and the password are gone, which may
    // hold any character.
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "._~:/@%+-[]".contains(c);
    (remote.chars().count() <= MAX_REMOTE_CHARS && remote.chars().all(is_plain)).then_some(remote)
}

/// Split the text after `scheme://` into `[user[:password]@]host[:port]` and
/// the path. `None` for `file://`, which names a local repository, and for a
/// scheme that is not one, which makes the text a local path with `://` in it.
fn url_parts<'a>(scheme: &str, rest: &'a str) -> Option<(&'a str, &'a str)> {
    let is_scheme = !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !is_scheme || scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    Some(rest.split_once('/').unwrap_or((rest, "")))
}

/// Split the short form `[user@]host:path` into `[user@]host` and the path.
/// `None` when the text is a local path instead: no colon, a separator before
/// the colon, or a single letter before it, which is a Windows drive. The
/// drive rule holds on every system so that the same config reads the same
/// everywhere.
fn scp_parts(url: &str) -> Option<(&str, &str)> {
    let (before_colon, after_colon) = url.split_once(':')?;
    let (authority, path) = if before_colon.contains('[') {
        // An IPv6 address in brackets has colons of its own; the host ends
        // at the bracket.
        let (authority, rest) = url.split_at_checked(url.find("]:")? + 1)?;
        (authority, rest.strip_prefix(':')?)
    } else {
        (before_colon, after_colon)
    };
    let is_drive = authority.len() == 1 && authority.chars().all(|c| c.is_ascii_alphabetic());
    let is_local = is_drive || authority.contains(['/', '\\']);
    (!is_local).then_some((authority, path))
}

/// The host in `[user[:password]@]host[:port]`, in lower case and without the
/// rest. `None` when there is no host, or when the port is not a number: then
/// the text is not what it seemed, and guessing could let a piece of a
/// password through.
fn host_of(authority: &str) -> Option<String> {
    // Everything up to the last `@` is user and password.
    let host_and_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host_and_port)| host_and_port);
    let (host, port) = if host_and_port.starts_with('[') {
        // An IPv6 address keeps its brackets, so its colons cannot be taken
        // for the one before a port.
        let (host, rest) = host_and_port.split_at_checked(host_and_port.find(']')? + 1)?;
        let port = if rest.is_empty() {
            rest
        } else {
            rest.strip_prefix(':')?
        };
        (host, port)
    } else {
        host_and_port
            .rsplit_once(':')
            .unwrap_or((host_and_port, ""))
    };
    let is_host =
        !host.is_empty() && host != "[]" && (host.starts_with('[') || !host.contains(':'));
    let is_port = port.bytes().all(|byte| byte.is_ascii_digit());
    (is_host && is_port).then(|| host.to_ascii_lowercase())
}

/// The path of a repository on its host without what differs between two
/// spellings of the same remote: slashes at either end and a `.git` suffix.
fn repository_path(path: &str) -> &str {
    let path = path.trim_matches('/');
    path.strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/')
}
