//! Talking to the place the releases are.
//!
//! One address, one document, one file. The address is this project's own repository, the document is GitHub's
//! description of the newest release, and the file is the program itself with a hash published beside it.
//!
//! What that chain proves, exactly: the bytes came from github.com over a connection nobody broke into, and they are
//! the bytes GitHub's own record says are in this release, because the hash is compared before anything is replaced.
//! What it does not prove: that whoever published the release is who you think. There is no release key, so there is
//! no signature, and the program says so at the moment it updates rather than in a footnote.
//!
//! The document is read with the same `source::read` everything else uses, so https goes through `curl` and this
//! crate keeps its promise of opening no TLS connection of its own.


pub const REPOSITORY: &str = "goldggs/Proxtrace";

/// The one asset an update needs. Named here so the workflow and the updater cannot drift apart silently.
pub const EXE_ASSET: &str = "proxtrace.exe";
pub const EXE_HASH_ASSET: &str = "proxtrace.exe.sha256";

pub fn latest_url() -> String {
    format!("https://api.github.com/repos/{}/releases/latest", REPOSITORY)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Latest {
    /// As the tag is written: `v1.0.4`.
    pub tag: String,
    pub exe_url: Option<String>,
    pub hash_url: Option<String>,
    /// Where a person goes to read about it, without this program having to compose a URL from parts.
    pub page: String,
}

impl Latest {
    /// The tag without its `v`, which is what the version comparison wants and what a person reads.
    pub fn version(&self) -> &str {
        self.tag.trim_start_matches('v')
    }
}

/// Read GitHub's description of the newest release.
pub fn latest() -> Result<Latest, String> {
    let text = String::from_utf8(crate::source::read(&latest_url())?)
        .map_err(|_| "the answer about the newest release was not text".to_string())?;
    parse(&text)
}

/// Read one of those documents. Separate from the fetch so the parsing can be tested against a written-down answer
/// rather than against whatever GitHub says today.
pub fn parse(text: &str) -> Result<Latest, String> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| "the answer about the newest release was not the document this was expecting. if it mentions rate limits, try again in an hour.".to_string())?;
    if let Some(message) = value.get("message").and_then(|v| v.as_str()) {
        return Err(format!(
            "this machine was told: {}. github allows a limited number of these questions an hour from one address, so trying again later usually works.",
            message.trim_end_matches('.')
        ));
    }
    let tag = value
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or("the newest release has no tag, so there is nothing to compare this version against")?
        .to_string();
    let mut exe_url = None;
    let mut hash_url = None;
    for asset in value.get("assets").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        let Some(name) = asset.get("name").and_then(|v| v.as_str()) else { continue };
        let Some(url) = asset.get("browser_download_url").and_then(|v| v.as_str()) else { continue };
        match name {
            EXE_ASSET => exe_url = Some(url.to_string()),
            EXE_HASH_ASSET => hash_url = Some(url.to_string()),
            _ => {}
        }
    }
    let page = value
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/{}/releases", REPOSITORY));
    Ok(Latest { tag, exe_url, hash_url, page })
}

/// A sha256 as someone publishes one: hex, either on its own or followed by a name, as `sha256sum` writes it.
pub fn published_hash(text: &str) -> Result<String, String> {
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or("the published hash beside that file was empty")?;
    let hash = first.split_whitespace().next().unwrap_or("");
    if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("the published hash is not a sha256: {}", first));
    }
    Ok(hash.to_lowercase())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{:02x}", byte));
    }
    out
}

/// Fetch, check and replace. The one description of what an update is, used by the command line and nothing else.
#[derive(Debug)]
pub struct Fetched {
    pub version: String,
    pub bytes: Vec<u8>,
    pub hash: String,
    /// Whether the hash came from the release itself rather than from a person typing `--expect`.
    pub hash_was_published: bool,
}

pub fn fetch_latest(expect: Option<&str>) -> Result<Fetched, String> {
    fetch_one(&latest()?, expect)
}

/// The download and the hash check, given a release that has already been described. Separate from the socket that
/// describes it so a test can serve a release of its own and see the file arrive, match, or be refused.
pub fn fetch_one(latest: &Latest, expect: Option<&str>) -> Result<Fetched, String> {
    fetch_one_reporting(latest, expect, &mut |_, _| {})
}

/// The same fetch, saying how far it has got, for the window that draws a bar while it waits.
pub fn fetch_one_reporting(
    latest: &Latest,
    expect: Option<&str>,
    told: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Fetched, String> {
    let Some(exe_url) = latest.exe_url.clone() else {
        return Err(format!(
            "release {} has no {} attached, so there is nothing to download. this is the case for releases made before 1.1.0.",
            latest.tag, EXE_ASSET
        ));
    };
    let bytes = crate::source::read_reporting(&exe_url, told)?;
    let hash = sha256_hex(&bytes);
    println!("read: {} bytes from {}", bytes.len(), exe_url);
    println!("sha256: {}", hash);

    match latest.hash_url.clone() {
        Some(hash_url) => {
            let published = published_hash(&String::from_utf8_lossy(&crate::source::read(&hash_url)?))?;
            if published != hash {
                return Err(format!(
                    "the file does not match the hash published beside it in release {}. this is either a broken \
                     download or something rewriting the answer, and either way nothing was replaced. published {}, \
                     downloaded {}",
                    latest.tag, published, hash
                ));
            }
            println!("checked: the file hashes to what release {} publishes beside it", latest.tag);
            Ok(Fetched {
                version: latest.version().to_string(),
                bytes,
                hash,
                hash_was_published: true,
            })
        }
        None => match expect {
            Some(expected) if *expected == hash => Ok(Fetched {
                version: latest.version().to_string(),
                bytes,
                hash,
                hash_was_published: false,
            }),
            Some(expected) => Err(format!(
                "this is not the file you asked for. the download hashes to {}, and you named {}. nothing was replaced.",
                hash, expected
            )),
            None => {
                println!(
                    "note: release {} publishes no hash beside its program, so what was checked is the address and \
                     the transfer, not the file. pass --expect to name the hash yourself.",
                    latest.tag
                );
                Ok(Fetched { version: latest.version().to_string(), bytes, hash, hash_was_published: false })
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape of the document, written down. GitHub's answer is large and its order is its own business; what
    /// matters here is that three fields are read and everything else is left alone.
    const ANSWER: &str = r#"{
        "tag_name": "v1.1.0",
        "html_url": "https://github.com/goldggs/Proxtrace/releases/tag/v1.1.0",
        "draft": false,
        "prerelease": false,
        "assets": [
            {"name": "proxtrace-v1.1.0-x86_64-pc-windows-msvc.zip",
             "browser_download_url": "https://example.invalid/the.zip"},
            {"name": "proxtrace.exe",
             "browser_download_url": "https://example.invalid/proxtrace.exe"},
            {"name": "proxtrace.exe.sha256",
             "browser_download_url": "https://example.invalid/proxtrace.exe.sha256"}
        ]
    }"#;

    #[test]
    fn the_newest_release_is_three_things_out_of_a_large_document() {
        let latest = parse(ANSWER).expect("the answer should be read");
        assert_eq!(latest.tag, "v1.1.0");
        assert_eq!(latest.version(), "1.1.0");
        assert_eq!(latest.exe_url.as_deref(), Some("https://example.invalid/proxtrace.exe"));
        assert_eq!(latest.hash_url.as_deref(), Some("https://example.invalid/proxtrace.exe.sha256"));
        assert!(latest.page.ends_with("/tag/v1.1.0"));
        // The zip is not what an update uses, and taking the first asset as the program would be the classic mistake.
        assert!(!latest.exe_url.unwrap().ends_with(".zip"));
    }

    #[test]
    fn a_release_without_the_program_is_read_rather_than_guessed_at() {
        let old = r#"{"tag_name":"v1.0.3","html_url":"https://github.com/goldggs/Proxtrace/releases/tag/v1.0.3","assets":[{"name":"proxtrace-v1.0.3-x86_64-pc-windows-msvc.zip","browser_download_url":"https://example.invalid/a.zip"}]}"#;
        let latest = parse(old).expect("the document is still readable");
        assert_eq!(latest.version(), "1.0.3");
        // Nothing to download is a fact about the release, and `fetch_latest` is where it becomes a sentence.
        assert_eq!(latest.exe_url, None);
        assert_eq!(latest.hash_url, None);
    }

    #[test]
    fn a_rate_limit_is_a_sentence_and_not_an_empty_release() {
        let limited = r#"{"message":"API rate limit exceeded for 203.0.113.7."}"#;
        let reason = parse(limited).unwrap_err();
        assert!(reason.contains("rate limit exceeded"), "{}", reason);
        assert!(reason.contains("trying again later"), "the reason should tell a person what to do: {}", reason);
        // GitHub's own message ends with a full stop and so does the sentence around it, so one is enough.
        assert!(!reason.contains(".."), "{}", reason);
    }

    #[test]
    fn a_hash_is_read_the_way_sha256sum_writes_it() {
        let hex = "d12cd957fd5502f4967fb6a935dd644138ffaeb510b6ebb052c700004b598dc9";
        assert_eq!(published_hash(&format!("{}  proxtrace.exe\n", hex)).unwrap(), hex);
        assert_eq!(published_hash(&format!("\n  {}\n", hex)).unwrap(), hex);
        // Case does not make two hashes different.
        assert_eq!(published_hash(&hex.to_uppercase()).unwrap(), hex);
        // And a truncated or non-hex one is refused rather than compared.
        assert!(published_hash("d12cd957").is_err());
        assert!(published_hash("").is_err());
        assert!(published_hash(&"z".repeat(64)).is_err());
    }

    #[test]
    fn sha256_of_known_bytes_is_the_known_answer() {
        // The empty string, and "abc": the two every table of this hash agrees on.
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// A release served from loopback, so the download and the hash comparison are tested for real rather than by
    /// reading them. The program is not a program: what is being checked is the road, not the file.
    fn serve(files: Vec<(&'static str, Vec<u8>)>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let table: std::collections::HashMap<String, Vec<u8>> =
            files.into_iter().map(|(path, body)| (path.to_string(), body)).collect();
        let count = table.len();
        std::thread::spawn(move || {
            for _ in 0..count {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                let _ = reader.read_line(&mut request);
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                match table.get(&path) {
                    Some(body) => {
                        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(body);
                    }
                    None => {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                    }
                }
                let _ = stream.flush();
            }
        });
        base
    }

    fn a_release_at(base: &str, hash: Option<&str>) -> Latest {
        Latest {
            tag: "v9.9.9".to_string(),
            exe_url: Some(format!("{}/proxtrace.exe", base)),
            hash_url: hash.map(|_| format!("{}/proxtrace.exe.sha256", base)),
            page: "https://example.invalid/releases/tag/v9.9.9".to_string(),
        }
    }

    #[test]
    fn a_file_that_matches_the_published_hash_is_taken() {
        let program = b"MZ this is not really a program".to_vec();
        let hex = sha256_hex(&program);
        let base = serve(vec![
            ("/proxtrace.exe", program.clone()),
            ("/proxtrace.exe.sha256", format!("{}  proxtrace.exe\n", hex).into_bytes()),
        ]);
        let fetched = fetch_one(&a_release_at(&base, Some(&hex)), None).expect("the file should be taken");
        assert_eq!(fetched.bytes, program);
        assert_eq!(fetched.hash, hex);
        assert_eq!(fetched.version, "9.9.9");
        assert!(fetched.hash_was_published, "the hash came from the release and that should be recorded");
    }

    #[test]
    fn a_file_that_does_not_match_the_published_hash_is_refused_before_it_can_replace_anything() {
        let program = b"MZ one program".to_vec();
        let other = b"MZ another program".to_vec();
        let base = serve(vec![
            ("/proxtrace.exe", program),
            // The release says one thing and the file is another: the case this check exists for.
            ("/proxtrace.exe.sha256", format!("{}  proxtrace.exe\n", sha256_hex(&other)).into_bytes()),
        ]);
        let reason = fetch_one(&a_release_at(&base, Some("a")), None).unwrap_err();
        assert!(reason.contains("does not match the hash published beside it"), "{}", reason);
        assert!(reason.contains("nothing was replaced"), "{}", reason);
    }

    #[test]
    fn a_hash_a_person_named_is_a_condition_and_a_release_without_one_is_named_as_unchecked() {
        let program = b"MZ a program".to_vec();
        let hex = sha256_hex(&program);
        // Named and wrong: refused, and the reason says which is which.
        let base = serve(vec![("/proxtrace.exe", program.clone())]);
        let reason = fetch_one(&a_release_at(&base, None), Some(&"0".repeat(64))).unwrap_err();
        assert!(reason.contains("not the file you asked for"), "{}", reason);
        assert!(reason.contains(&hex), "the reason should say what arrived: {}", reason);

        // Named and right: taken, and marked as checked by a person rather than by the release.
        let base = serve(vec![("/proxtrace.exe", program.clone())]);
        let fetched = fetch_one(&a_release_at(&base, None), Some(&hex)).expect("the file was named correctly");
        assert!(!fetched.hash_was_published);
    }

    #[test]
    fn a_release_with_no_program_attached_says_which_release_and_why_there_is_nothing_to_take() {
        let mut latest = a_release_at("http://127.0.0.1:1", None);
        latest.exe_url = None;
        let reason = fetch_one(&latest, None).unwrap_err();
        assert!(reason.contains("no proxtrace.exe attached"), "{}", reason);
        assert!(reason.contains("v9.9.9"), "{}", reason);
    }

    #[test]
    fn the_address_a_person_is_sent_to_is_this_repository() {
        assert!(latest_url().contains(REPOSITORY));
        assert!(latest_url().ends_with("/releases/latest"));
        assert!(!latest_url().contains("github.com/api"));
    }
}
