pub fn is_hop_by_hop_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("connection")
        || name.eq_ignore_ascii_case("keep-alive")
        || name.eq_ignore_ascii_case("proxy-authenticate")
        || name.eq_ignore_ascii_case("proxy-authorization")
        || name.eq_ignore_ascii_case("te")
        || name.eq_ignore_ascii_case("trailer")
        || name.eq_ignore_ascii_case("transfer-encoding")
        || name.eq_ignore_ascii_case("upgrade")
}

#[cfg(test)]
mod tests {
    use super::is_hop_by_hop_header;

    #[test]
    fn listed_names_match_in_any_ascii_case() {
        for name in [
            "connection",
            "Connection",
            "CONNECTION",
            "keep-alive",
            "Keep-Alive",
            "KEEP-ALIVE",
            "proxy-authenticate",
            "Proxy-Authenticate",
            "PROXY-AUTHENTICATE",
            "proxy-authorization",
            "Proxy-Authorization",
            "PROXY-AUTHORIZATION",
            "te",
            "Te",
            "TE",
            "trailer",
            "Trailer",
            "TRAILER",
            "transfer-encoding",
            "Transfer-Encoding",
            "TRANSFER-ENCODING",
            "upgrade",
            "Upgrade",
            "UPGRADE",
        ] {
            assert!(is_hop_by_hop_header(name), "{name}");
        }
    }

    #[test]
    fn end_to_end_and_lookalike_names_are_kept() {
        // These travel with the message. Classifying any of them as hop-by-hop
        // would drop credentials, cookies, or the body framing the caller still
        // needs. Lookalikes must not match by prefix.
        for name in [
            "",
            "authorization",
            "Authorization",
            "www-authenticate",
            "WWW-Authenticate",
            "cookie",
            "Cookie",
            "set-cookie",
            "Set-Cookie",
            "content-length",
            "content-type",
            "host",
            "upgrade-insecure-requests",
            "Upgrade-Insecure-Requests",
            "trailer-x",
            "x-trailer",
            "x-connection",
            "connection2",
            "keep_alive",
            "transfer_encoding",
            "tea",
        ] {
            assert!(!is_hop_by_hop_header(name), "{name:?}");
        }
    }
}
