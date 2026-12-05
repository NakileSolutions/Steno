//! Links from outside (an agent's answer…), kept only when they are plain web addresses.

/// `s` trimmed, when it is a link that may be shown and opened: at most `max` bytes, no white
/// space, control character or backslash inside, a scheme of `schemes` (given in lowercase,
/// compared ignoring case) followed by `://`, a host (with an optional numeric port), and no user
/// name or password before it. `None` otherwise: the caller drops the link.
pub(crate) fn checked_url(s: &str, max: usize, schemes: &[&str]) -> Option<String> {
    let s = s.trim();
    if s.len() > max || s.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return None;
    }
    let (scheme, rest) = s.split_once("://")?;
    if !schemes.iter().any(|allowed| allowed.eq_ignore_ascii_case(scheme)) {
        return None;
    }
    // The authority ends where the path, query or fragment starts.
    let authority = rest.find(['/', '?', '#']).map_or(rest, |end| &rest[..end]);
    if authority.contains('@') {
        return None;
    }
    let (host, port) = host_and_port(authority)?;
    (!host.is_empty() && port.chars().all(|c| c.is_ascii_digit())).then(|| s.to_string())
}

/// Host and port of an authority (`host`, `host:port`, `[v6]`, `[v6]:port`); `None` when a
/// bracketed host is not closed or is followed by something other than a port.
fn host_and_port(authority: &str) -> Option<(&str, &str)> {
    if let Some(literal) = authority.strip_prefix('[') {
        let (host, after) = literal.split_once(']')?;
        let port = if after.is_empty() { "" } else { after.strip_prefix(':')? };
        return Some((host, port));
    }
    Some(authority.split_once(':').unwrap_or((authority, "")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEB: &[&str] = &["http", "https"];

    fn kept(s: &str) -> Option<String> {
        checked_url(s, 500, WEB)
    }

    #[test]
    fn web_addresses_are_kept_trimmed() {
        assert_eq!(kept(" https://tickets.example.test/NOVA-12 \n").as_deref(), Some("https://tickets.example.test/NOVA-12"));
        // Unicode white space around it is trimmed too (inside, it is refused).
        assert_eq!(kept("\u{a0}https://example.test/\u{2028}").as_deref(), Some("https://example.test/"));
        for ok in [
            "http://example.test",
            "https://example.test:8443/a/b?c=d#e",
            "https://example.test/user@domain",
            "https://example.test?q=a@b",
            "https://[2001:db8::1]:8080/",
            "https://[::1]",
            "https://example.test:/",
            "HTTPS://Example.test/Path",
            "hTtP://example.test",
        ] {
            assert_eq!(kept(ok).as_deref(), Some(ok), "{ok}");
        }
    }

    #[test]
    fn other_schemes_and_odd_addresses_are_dropped() {
        for bad in [
            "",
            "   ",
            "javascript:alert(1)",
            "javascript://example.test/%0Aalert(1)",
            "JAVASCRIPT:alert(1)",
            "data:text/html;base64,PHNjcmlwdD4=",
            "ftp://example.test/file",
            "file:///etc/hosts",
            "mailto:someone@example.test",
            "example.test/page",
            "//example.test/page",
            "https:example.test",
            "https:/example.test",
            "https://",
            "https:///path",
            "https://?q=1",
            "https://:443/",
            "https://user:pass@example.test/",
            "https://user@example.test",
            "https://example.test\\@evil.test",
            "https://example.test:80a/",
            "https://[2001:db8::1/",
            "https://[::1]x/",
            "https://exa mple.test",
            "https://example.test/a b",
            "https://example.test/\u{0}",
            "https://example.test/\u{1b}[2J",
            "https://example.test/\u{7f}",
            "https://example.test/\r\nSet-Cookie:x",
            "https://example.test/a\u{2028}b",
            "https://example.test/a\u{a0}b",
            "https\u{0}://example.test",
        ] {
            assert_eq!(kept(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_length_is_bounded_in_bytes() {
        let base = "https://example.test/";
        let at = format!("{base}{}", "a".repeat(500 - base.len()));
        assert_eq!(kept(&at).as_deref(), Some(at.as_str()));
        assert_eq!(kept(&format!("{at}a")), None);
        // Counted after trimming.
        assert_eq!(kept(&format!("  {at}  ")).as_deref(), Some(at.as_str()));
        let accents = format!("{base}{}", "é".repeat(240));
        assert!(accents.chars().count() <= 500 && accents.len() > 500);
        assert_eq!(kept(&accents), None);
    }

    #[test]
    fn the_allow_list_is_the_callers() {
        assert_eq!(checked_url("http://example.test", 500, &["https"]), None);
        assert_eq!(checked_url("https://example.test", 500, &["https"]).as_deref(), Some("https://example.test"));
        assert_eq!(checked_url("https://example.test", 500, &[]), None);
        assert_eq!(checked_url("https://example.test", 10, WEB), None);
    }
}
