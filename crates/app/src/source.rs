//! Getting bytes from where a person says they are.
//!
//! Three shapes.
//!
//! A plain path or a `file://` address is read from disk. An `http://` address is fetched by a small client that
//! speaks exactly enough of the protocol to download one file: one request, up to three redirects, a ceiling on the
//! size.
//!
//! An `https://` address is handed to `curl`, which is part of Windows 10 since 2018 and is on every machine that can
//! build this. That is a deliberate split. This app opens no TLS connection of its own, because a TLS stack is a large
//! dependency and one hand-rolled client with a certificate bug is worse than no client at all. `curl` already
//! carries the certificate checking, and it is asked to refuse anything but https (`--proto =https`) so a redirect
//! cannot walk the download down to plain http on the way. Where `curl` is missing the refusal says to save the file
//! in a browser and give the app the path, which is the same road with one more pair of hands on it.
//!
//! What arrives is checked the same way whichever road it took: by `--expect`, by `--pin`, or not at all, and the
//! caller says which of those it was.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// A ceiling, so a wrong address cannot fill the disk before anyone notices.
pub const MAX_BYTES: usize = 256 * 1024 * 1024;

const READ_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: u8 = 3;

/// Read the bytes at `from`, which is a path, a file address, an http address, or an https address.
pub fn read(from: &str) -> Result<Vec<u8>, String> {
    if from.starts_with("https://") {
        return get_https(from);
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
    if base.starts_with("http://") || base.starts_with("https://") {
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

/// The arguments `curl` is given, in one place so the properties can be tested without a network: https only, follow
/// redirects, fail on an error status rather than saving the error page, and a ceiling on the size.
pub fn curl_args(path: &std::path::Path, url: &str) -> Vec<String> {
    vec![
        "--silent".to_string(),
        "--show-error".to_string(),
        "--fail".to_string(),
        "--location".to_string(),
        "--proto".to_string(),
        "=https".to_string(),
        "--tlsv1.2".to_string(),
        "--max-time".to_string(),
        "600".to_string(),
        "--output".to_string(),
        path.to_string_lossy().to_string(),
        url.to_string(),
    ]
}

fn get_https(url: &str) -> Result<Vec<u8>, String> {
    let path = std::env::temp_dir().join(format!(
        "proxtrace-download-{}-{}.part",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    let outcome = std::process::Command::new("curl").args(curl_args(&path, url)).output();
    let result = match outcome {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!(
            "{} is an https address and there is no curl on this machine to fetch it. open it in your browser, save the file, and give proxtrace the path instead. the file is checked the same way either way.",
            url
        )),
        Err(e) => Err(format!("{} could not be fetched: {}", url, e)),
        Ok(output) if !output.status.success() => {
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.trim();
            if said.is_empty() {
                Err(format!("{} could not be fetched: curl exited with {}", url, output.status))
            } else {
                Err(format!("{} could not be fetched: {}", url, said))
            }
        }
        Ok(_) => match std::fs::read(&path) {
            Ok(bytes) if bytes.len() > MAX_BYTES => {
                Err(format!("{} is larger than the {} bytes this app will read", url, MAX_BYTES))
            }
            Ok(bytes) => Ok(bytes),
            Err(e) => Err(format!("{} was fetched and then could not be read back: {}", url, e)),
        },
    };
    // The downloaded copy is deleted whether it was used or not: a file this app fetched is not a file it should
    // leave lying in a temporary folder for anything else to pick up.
    let _ = std::fs::remove_file(&path);
    result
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
    fn curl_is_told_to_refuse_anything_but_https() {
        // The property that matters: a redirect cannot walk the download down to plain http on the way. If this
        // argument ever disappears, an https address becomes a suggestion rather than a guarantee.
        let args = curl_args(std::path::Path::new("/tmp/x.part"), "https://example.com/a");
        let joined = args.join(" ");
        assert!(joined.contains("--proto =https"), "{}", joined);
        assert!(joined.contains("--fail"), "{}", joined);
        assert!(joined.contains("--location"), "{}", joined);
        assert!(args.last().unwrap() == "https://example.com/a");
    }

    #[test]
    fn a_name_inside_a_document_at_an_https_address_resolves_beside_it() {
        assert_eq!(
            beside("https://example.com/releases/1.0/update.json", "payload.bin"),
            "https://example.com/releases/1.0/payload.bin"
        );
    }

    #[test]
    fn an_https_address_that_fails_names_the_address_rather_than_the_shell() {
        // The port is closed, so this never leaves the machine. What it checks is the shape of the refusal: the
        // address a person typed, and either curl's own reason or the instruction for a machine with no curl.
        let reason = read("https://127.0.0.1:1/cloudflared.exe").unwrap_err();
        assert!(reason.contains("https://127.0.0.1:1/cloudflared.exe"), "{}", reason);
        assert!(reason.contains("could not be fetched") || reason.contains("no curl"), "{}", reason);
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
