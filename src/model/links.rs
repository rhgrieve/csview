//! Detect cells that are links (the whole value is a URL or an email address).

/// The URI to open for a cell, if its whole (trimmed) value is a link.
/// Bare `www.` hosts get `https://`, bare email addresses get `mailto:`.
pub fn link_target(value: &str) -> Option<String> {
    let s = value.trim();
    if s.len() < 4 || s.len() > 2048 || s.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        let rest = &s[s.find("://")? + 3..];
        return is_host(rest.split(['/', '?', '#']).next()?).then(|| s.to_string());
    }
    if lower.starts_with("mailto:") {
        return is_email(&s[7..]).then(|| s.to_string());
    }
    if lower.starts_with("www.") {
        return is_host(s.split(['/', '?', '#']).next()?).then(|| format!("https://{s}"));
    }
    is_email(s).then(|| format!("mailto:{s}"))
}

/// `host[:port]` with at least one dot, or `localhost`.
fn is_host(host: &str) -> bool {
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let name = match host.rsplit_once(':') {
        Some((n, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => n,
        _ => host,
    };
    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    name.contains('.')
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '.')
}

fn is_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.contains('@')
        && local
            .chars()
            .all(|c| c.is_alphanumeric() || "._%+-'".contains(c))
        && is_host(domain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_links() {
        let t = |s| link_target(s);
        assert_eq!(
            t("https://example.com/a?b=1"),
            Some("https://example.com/a?b=1".into())
        );
        assert_eq!(
            t("  HTTP://Example.com  "),
            Some("HTTP://Example.com".into())
        );
        assert_eq!(
            t("http://localhost:8080/x"),
            Some("http://localhost:8080/x".into())
        );
        assert_eq!(t("www.gnome.org"), Some("https://www.gnome.org".into()));
        assert_eq!(t("ada@example.com"), Some("mailto:ada@example.com".into()));
        assert_eq!(
            t("mailto:o'brien@example.ie"),
            Some("mailto:o'brien@example.ie".into())
        );
    }

    #[test]
    fn ignores_non_links() {
        for s in [
            "",
            "hello",
            "1.5",
            "2024-01-02",
            "see https://example.com",
            "https://",
            "http://nodot",
            "a@b",
            "@example.com",
            "x@@example.com",
            "www.",
            "example.com",
        ] {
            assert_eq!(link_target(s), None, "{s:?}");
        }
    }
}
