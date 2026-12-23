use std::net::IpAddr;
use ureq::http::Uri;

fn loopback(host: &str) -> bool {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    host.eq_ignore_ascii_case("localhost")
        || bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[must_use]
pub fn base(url: &str) -> Option<&str> {
    let base = url.trim().trim_end_matches('/');
    let uri: Uri = base.parse().ok()?;
    let host = uri.host().filter(|h| !h.is_empty())?;
    let allowed = match uri.scheme_str()? {
        "https" => true,
        "http" => loopback(host),
        _ => false,
    };
    (allowed && uri.query().is_none()).then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_works_for_any_host_and_http_only_for_this_machine() {
        for (url, expected) in [
            (" https://home.example/ ", "https://home.example"),
            ("https://home.example/api/", "https://home.example/api"),
            ("https://192.0.2.1:8443", "https://192.0.2.1:8443"),
            ("http://localhost", "http://localhost"),
            ("http://localhost/path", "http://localhost/path"),
            ("http://LOCALHOST:8080", "http://LOCALHOST:8080"),
            ("http://127.0.0.1:9", "http://127.0.0.1:9"),
            ("http://127.1.2.3/hud", "http://127.1.2.3/hud"),
            ("http://[::1]:8080/", "http://[::1]:8080"),
        ] {
            assert_eq!(base(url), Some(expected), "{url}");
        }
        for url in [
            "",
            "home.example",
            "https://",
            "https:///path",
            "https://a b",
            "https://home.example?x=1",
            "ftp://localhost",
            "http://home.example",
            "http://192.0.2.1:8080",
            "http://[2001:db8::1]:8080",
            "http://[::]",
            "http://localhost.example",
            "http://127.0.0.1.example",
            "http://127.0.0.1@home.example",
        ] {
            assert_eq!(base(url), None, "{url}");
        }
    }
}
