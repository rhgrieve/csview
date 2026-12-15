//! Find links in cell text: `http(s)://` URLs, `mailto:` and bare email
//! addresses, and bare domains such as `cdc.gov/nchs/nhanes`.
//!
//! Bare domains only count when they end in a real top-level domain, and TLDs
//! that are also common file extensions (`.py`, `.rs`, `.md`, …) are left out,
//! so file names don't turn into links.

use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Byte range of the link in the text it was found in.
    pub range: Range<usize>,
    /// The URI to open (scheme added for bare domains and email addresses).
    pub uri: String,
}

/// Every link in `text`, in order.
pub fn find_links(text: &str) -> Vec<Link> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        if is_separator(c) {
            if let Some(s) = start.take()
                && let Some(link) = token_link(text, s, i)
            {
                out.push(link);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    out
}

/// The URI to open if the whole (trimmed) value is a single link.
#[cfg(test)]
pub fn link_target(value: &str) -> Option<String> {
    let s = value.trim();
    match find_links(s).as_slice() {
        [l] if l.range == (0..s.len()) => Some(l.uri.clone()),
        _ => None,
    }
}

/// Characters that never appear inside a link we detect.
fn is_separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '<' | '>' | '"' | '[' | ']' | '{' | '}' | '|' | '`' | '⏎')
}

/// Check one separator-delimited token, after trimming the punctuation that
/// usually surrounds a link in prose: `(see example.com).`
fn token_link(text: &str, mut s: usize, mut e: usize) -> Option<Link> {
    let lead = |c: char| matches!(c, '(' | '\'' | '‘' | '“' | '*' | '_');
    while let Some(c) = text[s..e].chars().next().filter(|&c| lead(c)) {
        s += c.len_utf8();
    }
    loop {
        let tok = &text[s..e];
        let c = tok.chars().next_back()?;
        let trail = matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '’' | '”' | '*' | '_' | '…'
        ) || (c == ')' && tok.matches('(').count() < tok.matches(')').count());
        if !trail {
            break;
        }
        e -= c.len_utf8();
    }
    let uri = classify(&text[s..e])?;
    Some(Link { range: s..e, uri })
}

fn classify(tok: &str) -> Option<String> {
    if tok.len() < 4 || tok.len() > 2048 {
        return None;
    }
    let lower = tok.get(..8).unwrap_or(tok).to_ascii_lowercase();
    for scheme in ["https://", "http://"] {
        if lower.starts_with(scheme) {
            let host = tok[scheme.len()..].split(['/', '?', '#']).next()?;
            return is_host(host, false).then(|| tok.to_string());
        }
    }
    if lower.starts_with("mailto:") {
        return is_email(&tok[7..]).then(|| tok.to_string());
    }
    if tok.contains('@') {
        return is_email(tok).then(|| format!("mailto:{tok}"));
    }
    let host = tok.split(['/', '?', '#']).next()?;
    is_host(host, true).then(|| format!("https://{tok}"))
}

/// `host[:port]`. With an explicit scheme anything dotted (or `localhost`) is
/// accepted; a bare host must end in a known TLD.
fn is_host(host: &str, bare: bool) -> bool {
    let host = if bare {
        host
    } else {
        host.rsplit_once('@').map_or(host, |(_, h)| h)
    };
    let name = match host.rsplit_once(':') {
        Some((n, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => n,
        Some(_) if bare => return false,
        _ => host,
    };
    if !bare && name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let labels: Vec<&str> = name.split('.').collect();
    let label_ok = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_alphanumeric() || c == '-')
    };
    if labels.len() < 2 || !labels.iter().all(label_ok) {
        return false;
    }
    if !bare {
        return true;
    }
    let tld = labels[labels.len() - 1];
    let sld = labels[labels.len() - 2];
    // "end.It" is more likely a missing space than a domain.
    let one_case =
        tld.bytes().all(|b| b.is_ascii_lowercase()) || tld.bytes().all(|b| b.is_ascii_uppercase());
    one_case && !sld.bytes().all(|b| b.is_ascii_digit()) && is_tld(&tld.to_ascii_lowercase())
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
        && is_host(domain, true)
}

const GENERIC_TLDS: &[&str] = &[
    "com",
    "net",
    "org",
    "edu",
    "gov",
    "mil",
    "int",
    "info",
    "biz",
    "name",
    "pro",
    "aero",
    "coop",
    "museum",
    "app",
    "dev",
    "tech",
    "online",
    "site",
    "xyz",
    "top",
    "club",
    "shop",
    "store",
    "blog",
    "news",
    "cloud",
    "page",
    "art",
    "design",
    "live",
    "space",
    "website",
    "media",
    "agency",
    "digital",
    "global",
    "world",
    "social",
    "email",
    "wiki",
    "academy",
    "health",
    "science",
    "studio",
    "solutions",
    "network",
    "systems",
    "group",
    "foundation",
    "institute",
    "center",
    "company",
    "consulting",
    "software",
    "codes",
    "travel",
    "jobs",
    "mobi",
    "asia",
    "cat",
    "tel",
    "post",
    "eco",
    "ngo",
    "ong",
    "berlin",
    "london",
    "nyc",
    "paris",
    "tokyo",
];

/// ISO 3166 country-code TLDs, minus those that are common file extensions:
/// am cc gs md mk ml mo pl pm ps py rs sh so tf.
const COUNTRY_TLDS: &str = "ac ad ae af ag ai al ao aq ar as at au aw ax az ba bb bd be bf bg bh \
    bi bj bm bn bo br bs bt bw by bz ca cd cf cg ch ci ck cl cm cn co cr cu cv cw cx cy cz de dj \
    dk dm do dz ec ee eg er es et eu fi fj fk fm fo fr ga gd ge gf gg gh gi gl gm gn gp gq gr gt \
    gu gw gy hk hm hn hr ht hu id ie il im in io iq ir is it je jm jo jp ke kg kh ki km kn kp kr \
    kw ky kz la lb lc li lk lr ls lt lu lv ly ma mc me mg mh mm mn mp mq mr ms mt mu mv mw mx my \
    mz na nc ne nf ng ni nl no np nr nu nz om pa pe pf pg ph pk pn pr pt pw qa re ro ru rw sa sb \
    sc sd se sg si sk sl sm sn sr ss st sv sx sy sz tc td tg th tj tk tl tm tn to tr tt tv tw tz \
    ua ug uk us uy uz va vc ve vg vi vn vu wf ws ye yt za zm zw";

fn is_tld(tld: &str) -> bool {
    GENERIC_TLDS.contains(&tld)
        || (tld.len() == 2 && COUNTRY_TLDS.split_whitespace().any(|t| t == tld))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uris(text: &str) -> Vec<String> {
        find_links(text).into_iter().map(|l| l.uri).collect()
    }

    #[test]
    fn whole_cell_links() {
        let t = |s| link_target(s);
        assert_eq!(
            t("https://example.com/a?b=1").as_deref(),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(
            t("  HTTP://Example.com  ").as_deref(),
            Some("HTTP://Example.com")
        );
        assert_eq!(
            t("http://localhost:8080/x").as_deref(),
            Some("http://localhost:8080/x")
        );
        assert_eq!(t("www.gnome.org").as_deref(), Some("https://www.gnome.org"));
        assert_eq!(
            t("ada@example.com").as_deref(),
            Some("mailto:ada@example.com")
        );
        assert_eq!(
            t("mailto:o'brien@example.ie").as_deref(),
            Some("mailto:o'brien@example.ie")
        );
        assert_eq!(t("ph.health.mil").as_deref(), Some("https://ph.health.mil"));
        assert_eq!(
            t("cdc.gov/nchs/nhanes").as_deref(),
            Some("https://cdc.gov/nchs/nhanes")
        );
        assert_eq!(
            t("airc.aist.go.jp").as_deref(),
            Some("https://airc.aist.go.jp")
        );
        assert_eq!(t("see example.com"), None);
    }

    #[test]
    fn links_inside_text() {
        assert_eq!(
            uris("ntrs.nasa.gov / archive.org [cite:8ed280][cite:aa]"),
            ["https://ntrs.nasa.gov", "https://archive.org"]
        );
        assert_eq!(
            uris("openlab.psu.edu/datasets/ansur; mreed.umtri.umich.edu"),
            [
                "https://openlab.psu.edu/datasets/ansur",
                "https://mreed.umtri.umich.edu"
            ]
        );
        assert_eq!(
            uris("data.4tu.nl collection + free tools at dined.io...."),
            ["https://data.4tu.nl", "https://dined.io"]
        );
        assert_eq!(
            uris("(see https://en.wikipedia.org/wiki/Foo_(bar))."),
            ["https://en.wikipedia.org/wiki/Foo_(bar)"]
        );
        assert_eq!(
            uris("Mail ada@example.com, or visit gnome.org!"),
            ["mailto:ada@example.com", "https://gnome.org"]
        );
        assert_eq!(find_links("x sizekorea.kr y")[0].range, 2..14);
    }

    #[test]
    fn ignores_non_links() {
        for s in [
            "",
            "hello",
            "1.5",
            "3.14159",
            "2024-01-02",
            "https://",
            "a@b",
            "@example.com",
            "x@@example.com",
            "www.",
            "[cite:c06c9c]",
            "paper only",
            "notes.py",
            "main.rs",
            "README.md",
            "data.csv",
            "report.pdf",
            "e.g. this",
            "i.e.",
            "U.S.",
            "end.It was",
            "v1.2.3",
            "10.0.0.1",
            "image.png",
            "archive.tar.gz",
            "node.js",
            "file.json",
        ] {
            assert_eq!(uris(s), Vec::<String>::new(), "{s:?}");
        }
    }
}
