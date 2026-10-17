//! Proxy selection from the standard environment variables.
//!
//! - `https://` URLs use `HTTPS_PROXY` / `https_proxy`, then `ALL_PROXY` / `all_proxy`;
//! - `http://` URLs use `http_proxy`, then `HTTP_PROXY` (the upper-case form last, as curl
//!   does, because CGI servers may set it from a request header), then `ALL_PROXY`;
//! - `NO_PROXY` / `no_proxy`: comma-separated host names or domain suffixes
//!   (`example.org` and `.example.org` both match `lib.example.org`), `*` for all;
//! - loopback hosts (`localhost`, `127.0.0.0/8`, `::1`) never use a proxy.

/// Host part of an `http(s)://` URL (lower-case, without brackets nor port).
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if let Some(v6) = hostport.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        hostport.split(':').next()?
    };
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost") || host == "::1" || host.starts_with("127.")
}

fn no_proxy_matches(host: &str, list: &str) -> bool {
    list.split(',').map(str::trim).any(|entry| {
        if entry == "*" {
            return true;
        }
        let entry = entry.trim_start_matches("*.").trim_start_matches('.');
        let entry = match entry.rsplit_once(':') {
            Some((h, port)) if port.bytes().all(|b| b.is_ascii_digit()) && !h.contains(':') => h,
            _ => entry,
        };
        let entry = entry
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        !entry.is_empty() && (host == entry || host.ends_with(&format!(".{entry}")))
    })
}

/// Proxy URL to use for `url`, given an environment lookup function.
pub fn proxy_for(url: &str, env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let get = |names: &[&str]| {
        names
            .iter()
            .filter_map(|n| env(n))
            .find(|v| !v.trim().is_empty())
    };
    let host = url_host(url)?;
    if is_loopback(&host) {
        return None;
    }
    if get(&["no_proxy", "NO_PROXY"]).is_some_and(|list| no_proxy_matches(&host, &list)) {
        return None;
    }
    let scheme = url.split_once("://")?.0.to_ascii_lowercase();
    let specific = match scheme.as_str() {
        "https" => get(&["https_proxy", "HTTPS_PROXY"]),
        "http" => get(&["http_proxy", "HTTP_PROXY"]),
        _ => return None,
    };
    specific
        .or_else(|| get(&["all_proxy", "ALL_PROXY"]))
        .map(|p| p.trim().to_owned())
}

/// [`proxy_for`] with the process environment.
pub fn proxy_from_env(url: &str) -> Option<String> {
    proxy_for(url, |n| std::env::var(n).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn hosts() {
        assert_eq!(
            url_host("https://u:p@Lib.Example.org:8443/x").as_deref(),
            Some("lib.example.org")
        );
        assert_eq!(url_host("http://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(url_host("file:///tmp"), None);
    }

    #[test]
    fn selection() {
        let e = env(&[
            ("HTTPS_PROXY", "http://proxy:3128"),
            ("http_proxy", "http://p2:8080"),
            ("NO_PROXY", "corp.example, .internal:443"),
        ]);
        assert_eq!(
            proxy_for("https://lib.example.org", &e).as_deref(),
            Some("http://proxy:3128")
        );
        assert_eq!(
            proxy_for("http://lib.example.org", &e).as_deref(),
            Some("http://p2:8080")
        );
        assert_eq!(proxy_for("https://lib.corp.example", &e), None);
        assert_eq!(proxy_for("https://corp.example", &e), None);
        assert_eq!(proxy_for("https://a.internal", &e), None);
        assert_eq!(
            proxy_for("https://notcorp.example", &e).as_deref(),
            Some("http://proxy:3128")
        );
        assert_eq!(proxy_for("http://127.0.0.1:9000", &e), None);
        assert_eq!(proxy_for("http://localhost:9000", &e), None);
        let all = env(&[("ALL_PROXY", "socks5://s:1080")]);
        assert_eq!(
            proxy_for("https://x.org", &all).as_deref(),
            Some("socks5://s:1080")
        );
        let star = env(&[("HTTPS_PROXY", "http://p:1"), ("no_proxy", "*")]);
        assert_eq!(proxy_for("https://x.org", &star), None);
    }
}
