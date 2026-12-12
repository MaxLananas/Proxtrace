//! Getting bytes from where a person says they are.
//!
//! Three shapes, and one that is refused on purpose.
//!
//! A plain path or a `file://` address is read from disk. An `http://` address is fetched by a small client that
//! speaks exactly enough of the protocol to download one file: one request, up to three redirects, a ceiling on
//! the size.
//!
//! `https://` is refused, and the refusal says what to do instead: download the file with the browser and hand the
//! app the path. This build has no TLS, and a client that quietly accepted an https address without checking the
//! certificate chain would be worse than one that never offered. Verification of the bytes is unaffected either
//! way, because the release key check happens after the bytes arrive, whatever road they took to get here.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// A ceiling, so a wrong address cannot fill the disk before anyone notices.
pub const MAX_BYTES: usize = 256 * 1024 * 1024;

const READ_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: u8 = 3;

/// Read the bytes at `from`, which is a path, a file address, or an http address.
pub fn read(from: &str) -> Result<Vec<u8>, String> {
    if from.starts_with("https://") {
        return Err(format!(
            "{} is an https address and this build cannot download one. open it in your browser, save the file, and give proxtrace the path instead. the file is checked the same way either way.",
            from
        ));
    }
    if from.starts_with("http://") {
        return get(from);
    }
    let path = from.strip_prefix("file://").unwrap_or(from);
    let bytes = std::fs::read(path).map_err(|e| format!("{} cannot be read: {}", path, e))?;
    if bytes.len() > MAX_BYTES {
        return Err(format!("{} is larger than the {} bytes this app will read", path, MAX_BYTES));
    }
    Ok(bytes)
}

/// Where a name written inside a document lives, given where the document came from.
///
/// A manifest names the file it is about. That name is either complete on its own or relative to the manifest, and
/// this is the one place that decides which.
pub fn beside(base: &str, relative: &str) -> String {
    if relative.starts_with("http://") || relative.starts_with("https://") || relative.starts_with("file://") {
        return relative.to_string();
    }
    if base.starts_with("http://") {
        return origin_and_path(base, relative).unwrap_or_else(|| relative.to_string());
    }
    let path = base.strip_prefix("file://").unwrap_or(base);
    // Backslashes are turned into slashes so a manifest written on one platform resolves on the other, which is
    // the whole point of a manifest being a document rather than a path.
    match std::path::Path::new(path).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            let text = parent.to_string_lossy().replace('\\', "/");
            format!("{}/{}", text.trim_end_matches('/'), relative)
        }
        _ => relative.to_string(),
    }
}

fn origin_and_path(base: &str, relative: &str) -> Option<String> {
    let scheme_end = base.find("://")? + 3;
    let host_end = base[scheme_end..].find('/').map(|at| scheme_end + at).unwrap_or(base.len());
    let origin = &base[..host_end];
    if relative.starts_with('/') {
        return Some(format!("{}{}", origin, relative));
    }
    // The slash that ends the machine's name is also the first slash of the path, so a document at the top of a
    // site has to count it. One character of difference, and a file at the root of an address resolves to nothing.
    let last = base.rfind('/').filter(|at| *at >= host_end)?;
    Some(format!("{}/{}", &base[..last], relative))
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    let mut current = url.to_string();
    let mut hops = 0u8;
    loop {
        let (status, location, body) = once(&current)?;
        match status {
            200 => return Ok(body),
            301 | 302 | 303 | 307 | 308 => {
                let Some(location) = location else {
                    return Err(format!("{} redirected without saying where", current));
                };
                if hops == MAX_REDIRECTS {
                    return Err(format!("{} redirected more than {} times", url, MAX_REDIRECTS));
                }
                hops += 1;
                current = origin_and_path(&current, &location)
                    .ok_or_else(|| format!("{} redirected to {}, which is not an address this can follow", current, location))?;
                if current.starts_with("https://") {
                    return Err(format!(
                        "{} redirected to an https address, which this build cannot download. open that address in your browser and give proxtrace the path to the saved file.",
                        url
                    ));
                }
            }
            other => return Err(format!("{} answered {} rather than sending the file", current, other)),
        }
    }
}

/// One request, one response. Split out so the redirect loop above stays readable.
fn once(url: &str) -> Result<(u16, Option<String>, Vec<u8>), String> {
    let rest = url.strip_prefix("http://").ok_or_else(|| format!("{} is not an http address", url))?;
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(format!("{} names no machine", url));
    }
    let addressed = if authority.contains(':') { authority.to_string() } else { format!("{}:80", authority) };
    let mut stream =
        TcpStream::connect(addressed.as_str()).map_err(|e| format!("{} cannot be reached: {}", addressed, e))?;
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: proxtrace\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        path, authority
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("{} stopped accepting the request: {}", addressed, e))?;

    let mut raw = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let read = stream.read(&mut chunk).map_err(|e| format!("{} stopped sending: {}", addressed, e))?;
        if read == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..read]);
        if raw.len() > MAX_BYTES + 64 * 1024 {
            return Err(format!("{} sent more than the {} bytes this app will read", addressed, MAX_BYTES));
        }
    }
    split(&raw)
}

fn split(raw: &[u8]) -> Result<(u16, Option<String>, Vec<u8>), String> {
    let at = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "the answer had no header, so there is nothing to read".to_string())?;
    let head = std::str::from_utf8(&raw[..at]).map_err(|_| "the answer's header was not text".to_string())?;
    let mut body = raw[at + 4..].to_vec();

    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|number| number.parse::<u16>().ok())
        .ok_or_else(|| "the answer did not begin with a status".to_string())?;

    let mut location = None;
    let mut chunked = false;
    let mut length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        if name.eq_ignore_ascii_case("location") {
            location = Some(value.to_string());
        }
        if name.eq_ignore_ascii_case("transfer-encoding") && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
        if name.eq_ignore_ascii_case("content-length") {
            length = value.parse::<usize>().ok();
        }
    }

    if chunked {
        body = dechunk(&body)?;
    } else if let Some(length) = length {
        if body.len() < length {
            return Err(format!("the file stopped after {} of {} bytes", body.len(), length));
        }
        body.truncate(length);
    }
    if body.len() > MAX_BYTES {
        return Err(format!("the file is larger than the {} bytes this app will read", MAX_BYTES));
    }
    Ok((status, location, body))
}

fn dechunk(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut at = 0usize;
    loop {
        if at >= raw.len() {
            return Err("a chunked answer ended before its last chunk".to_string());
        }
        let end = raw[at..]
            .windows(2)
            .position(|window| window == b"\r\n")
            .map(|found| at + found)
            .ok_or_else(|| "a chunk header did not end".to_string())?;
        let head = std::str::from_utf8(&raw[at..end]).map_err(|_| "a chunk header was not text".to_string())?;
        let size_text = head.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| format!("{} is not a chunk size", size_text))?;
        at = end + 2;
        if size == 0 {
            return Ok(out);
        }
        if at + size > raw.len() {
            return Err("a chunk ran past the end of the answer".to_string());
        }
        out.extend_from_slice(&raw[at..at + size]);
        at += size + 2;
        if out.len() > MAX_BYTES {
            return Err(format!("the file is larger than the {} bytes this app will read", MAX_BYTES));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_https_address_is_refused_with_something_a_person_can_act_on() {
        let reason = read("https://example.com/cloudflared.exe").unwrap_err();
        assert!(reason.contains("browser"), "{}", reason);
        assert!(reason.contains("https://example.com/cloudflared.exe"), "{}", reason);
    }

    #[test]
    fn a_missing_file_names_the_path_it_tried() {
        let reason = read("/nonexistent/cloudflared").unwrap_err();
        assert!(reason.contains("/nonexistent/cloudflared"), "{}", reason);
    }

    #[test]
    fn a_document_resolves_a_name_next_to_itself() {
        assert_eq!(beside("/media/usb/update.json", "app/new.bin"), "/media/usb/app/new.bin");
        assert_eq!(beside("file:///media/usb/pin.json", "cloudflared"), "/media/usb/cloudflared");
        assert_eq!(beside("http://mirror.test/v1/update.json", "new.bin"), "http://mirror.test/v1/new.bin");
        assert_eq!(beside("http://mirror.test/v1/update.json", "/new.bin"), "http://mirror.test/new.bin");
        // The document sits at the root, so the only slash there is is the one after the machine's name.
        assert_eq!(beside("http://mirror.test:8080/update.json", "new.bin"), "http://mirror.test:8080/new.bin");
        // Complete on its own, so nothing is joined to it.
        assert_eq!(beside("/media/usb/update.json", "http://elsewhere.test/x"), "http://elsewhere.test/x");
    }

    #[test]
    fn a_plain_body_is_taken_as_it_arrived() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        let (status, location, body) = split(raw).unwrap();
        assert_eq!((status, location, body), (200, None, b"hello".to_vec()));
    }

    #[test]
    fn a_short_body_is_refused_rather_than_kept() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nhello";
        assert!(split(raw).is_err());
    }

    #[test]
    fn a_chunked_body_is_put_back_together() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let (_, _, body) = split(raw).unwrap();
        assert_eq!(body, b"hello world".to_vec());
    }

    #[test]
    fn a_redirect_names_where_it_goes() {
        let raw = b"HTTP/1.1 302 Found\r\nLocation: /v1/new.bin\r\nContent-Length: 0\r\n\r\n";
        let (status, location, _) = split(raw).unwrap();
        assert_eq!(status, 302);
        assert_eq!(location.as_deref(), Some("/v1/new.bin"));
    }

    #[test]
    fn a_chunk_that_runs_past_the_end_is_refused() {
        let raw = b"9\r\nhello\r\n";
        assert!(dechunk(raw).is_err());
    }
}
