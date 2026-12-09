use axum::http::HeaderMap;

pub(crate) const SKIP_REQUEST_HEADERS: &[&str] = &[
    "host",
    "connection",
    "transfer-encoding",
    "upgrade",
    "proxy-connection",
    "keep-alive",
    "te",
    "trailer",
    "sec-websocket-key",
    "sec-websocket-version",
    "sec-websocket-extensions",
    "accept-encoding",
    "origin",
];

pub(crate) fn normalized_proxy_path(path: &str) -> &str {
    path.trim_start_matches('/')
}

pub(crate) fn should_forward_request_header(name: &str) -> bool {
    let name_lower = name.to_ascii_lowercase();
    !SKIP_REQUEST_HEADERS.contains(&name_lower.as_str())
}

pub(crate) fn build_local_upstream_url(
    scheme: &str,
    target_port: u16,
    path: &str,
    query: &str,
) -> String {
    let normalized_path = normalized_proxy_path(path);
    if normalized_path.is_empty() {
        if query.is_empty() {
            format!("{scheme}://localhost:{target_port}/")
        } else {
            format!("{scheme}://localhost:{target_port}/?{query}")
        }
    } else if query.is_empty() {
        format!("{scheme}://localhost:{target_port}/{normalized_path}")
    } else {
        format!("{scheme}://localhost:{target_port}/{normalized_path}?{query}")
    }
}

pub(crate) fn extract_ws_protocols(headers: &HeaderMap) -> Option<String> {
    headers
        .get("sec-websocket-protocol")
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(url: &str) -> reqwest::Url {
        reqwest::Url::parse(url).unwrap_or_else(|_| panic!("upstream url should parse: {url}"))
    }

    #[test]
    fn upstream_url_keeps_the_callers_scheme_port_and_query() {
        let cases = [
            ("http", "", "", "http://localhost:4000/"),
            ("http", "/", "", "http://localhost:4000/"),
            ("http", "generate", "", "http://localhost:4000/generate"),
            (
                "http",
                "/generate",
                "from=auth",
                "http://localhost:4000/generate?from=auth",
            ),
            ("http", "", "from=auth", "http://localhost:4000/?from=auth"),
            (
                "ws",
                "socket",
                "token=1",
                "ws://localhost:4000/socket?token=1",
            ),
        ];
        for (scheme, path, query, expected) in cases {
            assert_eq!(
                build_local_upstream_url(scheme, 4000, path, query),
                expected,
                "{scheme} {path} {query}"
            );
        }
    }

    #[test]
    fn hostile_path_and_query_cannot_leave_localhost() {
        let cases = [
            "//evil.test/path",
            "///evil.test",
            "@evil.test/path",
            "user:secret@evil.test/path",
            "evil.test",
            "http://evil.test/path",
            "localhost:9/path",
            "generate?next=http://evil.test",
            "%2f%2fevil.test",
        ];
        for path in cases {
            let url = build_local_upstream_url(
                "http",
                4000,
                path,
                "x=http://evil.test&y=@evil.test#fragment",
            );
            let parsed = parsed(&url);
            assert_eq!(parsed.scheme(), "http", "{url}");
            assert_eq!(parsed.host_str(), Some("localhost"), "{url}");
            assert_eq!(parsed.port(), Some(4000), "{url}");
            assert!(parsed.username().is_empty(), "{url}");
            assert!(parsed.password().is_none(), "{url}");
        }
    }

    #[test]
    fn hop_by_hop_origin_and_websocket_headers_are_not_forwarded() {
        for name in [
            "host",
            "Host",
            "connection",
            "origin",
            "ORIGIN",
            "sec-websocket-key",
            "sec-websocket-version",
            "proxy-connection",
            "accept-encoding",
            "transfer-encoding",
        ] {
            assert!(!should_forward_request_header(name), "{name}");
        }
        assert!(should_forward_request_header("accept"));
        assert!(should_forward_request_header("content-type"));
        assert!(should_forward_request_header("cookie"));
    }

    #[test]
    fn websocket_protocol_header_is_forwarded_as_written() {
        let mut headers = HeaderMap::new();
        assert_eq!(extract_ws_protocols(&headers), None);
        headers.insert("sec-websocket-protocol", "vite, chat".parse().unwrap());
        assert_eq!(
            extract_ws_protocols(&headers).as_deref(),
            Some("vite, chat")
        );
    }
}
