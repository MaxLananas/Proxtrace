//! Just enough HTTP to be a tunnel origin.
//!
//! One request per connection, no keep alive, no chunked bodies, no compression. The tunnel caps in flight
//! requests and does not stream, so a connection that carries exactly one request is the shape that matches it.
//! Every limit here is a number an attacker would like to be larger.

pub const MAX_HEAD: usize = 8 * 1024;
pub const MAX_BODY: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The bytes are not a request this server should answer.
    Malformed,
    /// A header block or a body over the limit. Refused before the gate runs, because reading it costs memory.
    TooLarge,
}

#[derive(Debug, Clone)]
pub struct Parsed {
    pub method: String,
    /// Exactly as it arrived, query and all. The signature covers this string, so nothing may rewrite it.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Parsed {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Split an incoming buffer into the head and whatever follows it, or say it is not finished yet.
pub fn split_head(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (&raw[..i], &raw[i + 4..]))
}

/// The declared body length, so the reader knows when to stop waiting for more.
pub fn content_length(head: &[u8]) -> Result<usize, ParseError> {
    let text = std::str::from_utf8(head).map_err(|_| ParseError::Malformed)?;
    let mut length = 0usize;
    for line in text.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else { continue };
        if name.trim().eq_ignore_ascii_case("content-length") {
            length = value.trim().parse::<usize>().map_err(|_| ParseError::Malformed)?;
        }
    }
    if length > MAX_BODY {
        return Err(ParseError::TooLarge);
    }
    Ok(length)
}

pub fn parse(raw: &[u8]) -> Result<Parsed, ParseError> {
    if raw.len() > MAX_HEAD + MAX_BODY {
        return Err(ParseError::TooLarge);
    }
    let (head, body) = split_head(raw).ok_or(ParseError::Malformed)?;
    if head.len() > MAX_HEAD {
        return Err(ParseError::TooLarge);
    }
    let text = std::str::from_utf8(head).map_err(|_| ParseError::Malformed)?;
    let mut lines = text.split("\r\n");

    let request_line = lines.next().ok_or(ParseError::Malformed)?;
    let mut parts = request_line.split(' ');
    let method = parts.next().ok_or(ParseError::Malformed)?.to_string();
    let target = parts.next().ok_or(ParseError::Malformed)?.to_string();
    let version = parts.next().ok_or(ParseError::Malformed)?;
    if parts.next().is_some() || !version.starts_with("HTTP/1.") {
        return Err(ParseError::Malformed);
    }
    if method.is_empty() || target.is_empty() {
        return Err(ParseError::Malformed);
    }

    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (name, value) = line.split_once(':').ok_or(ParseError::Malformed)?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }

    let declared = content_length(head)?;
    if body.len() < declared {
        return Err(ParseError::Malformed);
    }
    Ok(Parsed { method, target, headers, body: body[..declared].to_vec() })
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub reason: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(status: u16, reason: &'static str, body: Vec<u8>) -> Self {
        Response { status, reason, body }
    }

    /// Bytes on the wire. Always closes, so an intermediary never has to guess where one request ends.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.body.len() + 128);
        out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", self.status, self.reason).as_bytes());
        out.extend_from_slice(b"content-type: application/json\r\n");
        out.extend_from_slice(format!("content-length: {}\r\n", self.body.len()).as_bytes());
        out.extend_from_slice(b"cache-control: no-store\r\nconnection: close\r\n\r\n");
        out.extend_from_slice(&self.body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_request_parses() {
        let raw = b"POST /px1/fs/read HTTP/1.1\r\nX-Px-Nonce: abc\r\ncontent-length: 2\r\n\r\nhi";
        let parsed = parse(raw).unwrap();
        assert_eq!(parsed.method, "POST");
        assert_eq!(parsed.target, "/px1/fs/read");
        assert_eq!(parsed.header("x-px-nonce"), Some("abc"));
        assert_eq!(parsed.body, b"hi");
    }

    #[test]
    fn a_header_block_without_an_end_is_not_a_request_yet() {
        assert_eq!(parse(b"GET / HTTP/1.1\r\nX-Px-Nonce: a\r\n").unwrap_err(), ParseError::Malformed);
    }

    #[test]
    fn a_body_that_disagrees_with_its_length_is_malformed() {
        let raw = b"POST /x HTTP/1.1\r\ncontent-length: 10\r\n\r\nshort";
        assert_eq!(parse(raw).unwrap_err(), ParseError::Malformed);
    }

    #[test]
    fn an_oversized_body_is_refused_before_it_is_parsed() {
        let head = format!("POST /x HTTP/1.1\r\ncontent-length: {}\r\n\r\n", MAX_BODY + 1);
        assert_eq!(parse(head.as_bytes()).unwrap_err(), ParseError::TooLarge);
    }

    #[test]
    fn the_target_keeps_its_query_because_the_signature_covers_it() {
        let raw = b"GET /px1/hello?x=1 HTTP/1.1\r\n\r\n";
        assert_eq!(parse(raw).unwrap().target, "/px1/hello?x=1");
    }
}
