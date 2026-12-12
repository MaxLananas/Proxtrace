//! Finding the public address in what the tunnel helper says.
//!
//! The helper prints the address on its error stream, wrapped in whatever decoration its current version likes.
//! Everything here is therefore a scan for a host we recognise, never a pattern that assumes a layout. A version
//! bump that rearranges the surrounding text must not stop the address being found, and a version bump that
//! changes the host must fail loudly rather than hand back something that is not a tunnel.

/// The suffix every quick tunnel address carries. Kept in one place because it is also what tells us that a
/// restart has produced a genuinely different address rather than a repeat of the same announcement.
pub const HOST_SUFFIX: &str = ".trycloudflare.com";

/// The first tunnelled address on this line, if there is one.
pub fn extract(line: &str) -> Option<String> {
    let mut rest = line;
    while let Some(at) = rest.find("https://") {
        let candidate = &rest[at + "https://".len()..];
        let end = candidate
            .find(|c: char| c.is_whitespace() || matches!(c, '|' | '"' | '\'' | ')' | '>' | ','))
            .unwrap_or(candidate.len());
        let host = candidate[..end].trim_end_matches(['.', '/', ':']);

        // A path after the host is not part of the address we publish, and the address we publish is the origin.
        let host_only = host.split('/').next().unwrap_or("");

        if host_only.ends_with(HOST_SUFFIX) && host_only.len() > HOST_SUFFIX.len() {
            let name = &host_only[..host_only.len() - HOST_SUFFIX.len()];
            // A host with a dot where the label should be is a sign of a mangled line rather than a real address.
            if !name.is_empty() && !name.contains('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Some(format!("https://{}", host_only));
            }
        }
        rest = &rest[at + "https://".len()..];
    }
    None
}

/// The bare host, which is what the forbidden-host check and the tab title want.
pub fn host(address: &str) -> &str {
    address.trim_start_matches("https://").trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boxed_line_the_helper_actually_prints() {
        let line = "2026-12-10T09:31:04Z INF |  https://alpha-bravo-charlie-delta.trycloudflare.com  |";
        assert_eq!(extract(line).unwrap(), "https://alpha-bravo-charlie-delta.trycloudflare.com");
    }

    #[test]
    fn the_sentence_the_helper_also_prints() {
        let line = "INF Your quick Tunnel has been created! Visit it at (it may take some time to be reachable): https://quiet-moon-river.trycloudflare.com";
        assert_eq!(extract(line).unwrap(), "https://quiet-moon-river.trycloudflare.com");
    }

    #[test]
    fn a_trailing_slash_or_full_stop_is_not_part_of_the_address() {
        assert_eq!(extract("visit https://a-b.trycloudflare.com/.").unwrap(), "https://a-b.trycloudflare.com");
        assert_eq!(extract("visit https://a-b.trycloudflare.com/").unwrap(), "https://a-b.trycloudflare.com");
    }

    #[test]
    fn a_path_after_the_host_is_dropped_because_we_publish_an_origin() {
        assert_eq!(extract("see https://a-b.trycloudflare.com/status").unwrap(), "https://a-b.trycloudflare.com");
    }

    #[test]
    fn another_host_is_not_a_tunnel() {
        assert_eq!(extract("docs at https://developers.cloudflare.com/tunnel"), None);
        assert_eq!(extract("error at https://example.com"), None);
    }

    #[test]
    fn a_bare_suffix_with_no_label_is_not_an_address() {
        assert_eq!(extract("https://.trycloudflare.com"), None);
    }

    #[test]
    fn a_line_with_nothing_in_it_yields_nothing() {
        assert_eq!(extract("ERR failed to request quick Tunnel"), None);
    }

    #[test]
    fn the_host_is_the_part_before_the_slash() {
        assert_eq!(host("https://a-b.trycloudflare.com"), "a-b.trycloudflare.com");
    }
}
