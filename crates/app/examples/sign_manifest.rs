//! Sign a release manifest, with the private half of the release key.
//!
//! This is not a command in the program, and the reason is the whole design: a program that can sign its own updates
//! no longer has to check anybody else's. Signing happens after CI has produced bytes, on a machine holding the key,
//! and what it leaves behind is one small file that anybody can check.
//!
//!     cargo run --release --example sign_manifest -- \
//!         --exe target/.../proxtrace.exe --version 2.0.0 --key ~/.proxtrace-release.key --notes "..."
//!
//! The key file is the 32-byte seed in hex, one line, mode 600. Before printing anything the tool verifies its own
//! output with the same two checks the app makes -- the signature, and that the key is the one the release build
//! carries -- so a manifest that cannot be installed is never published.

use ed25519_dalek::Signer;

fn main() {
    let mut exe = None;
    let mut version = None;
    let mut key = None;
    let mut notes = String::new();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| fail(&format!("{} needs a value after it", flag)));
        match flag.as_str() {
            "--exe" => exe = Some(value()),
            "--version" => version = Some(value().trim_start_matches('v').to_string()),
            "--key" => key = Some(value()),
            "--notes" => notes = value(),
            other => fail(&format!("{} is not a flag this tool takes", other)),
        }
    }
    let (Some(exe), Some(version), Some(key)) = (exe, version, key) else {
        fail("--exe, --version and --key are all required");
    };

    let bytes = std::fs::read(&exe).unwrap_or_else(|e| fail(&format!("{} cannot be read: {}", exe, e)));
    let digest = proxtrace_tunnel::verify::hash(&bytes);

    let text = std::fs::read_to_string(&key)
        .unwrap_or_else(|e| fail(&format!("{} cannot be read: {}", key, e)))
        .trim()
        .to_string();
    let seed = unhex(&text).unwrap_or_else(|| fail("the key file is not 32 bytes of hex, one line, and nothing else"));
    let signing = ed25519_dalek::SigningKey::from_bytes(&seed);
    let public = signing.verifying_key().to_bytes();

    let signature = signing.sign(proxtrace_tunnel::verify::update_statement(&version, &digest).as_bytes());
    let manifest = serde_json::json!({
        "schema": 1,
        "version": version,
        "blake3": digest,
        "signature": proxtrace_core::auth::b64_encode(&signature.to_bytes()),
        "payload": file_name(&exe),
        "notes": notes,
    });
    let rendered = serde_json::to_string_pretty(&manifest).unwrap_or_default();

    // The app's own check, on this tool's output, before a byte of it is published. Two things could have gone wrong
    // silently otherwise: a statement written slightly differently here than there, and a key that is not the key.
    proxtrace_tunnel::verify::verify_update_claim(&version, &digest, &manifest["signature"].as_str().unwrap(), &public)
        .unwrap_or_else(|e| fail(&format!("the manifest this tool just made does not verify: {:?}", e)));

    eprintln!("signed by {}", fingerprint(&public));
    eprintln!("blake3    {}", digest);
    if fingerprint(&public) != EXPECTED {
        // The safe direction: a key that is not the one the build carries produces a manifest no release build will
        // install, and finding that out here is cheaper than finding it out from a user.
        eprintln!(
            "sign_manifest: this key is {}, and the one compiled into {} is {}. a release build would refuse this \
             manifest, so it is not printed.",
            fingerprint(&public),
            CARRIES_VERSION,
            EXPECTED
        );
        std::process::exit(1);
    }
    println!("{}", rendered);
}

/// The fingerprint of the release key compiled into the program, as `keys::fingerprint` renders it: four bytes in hex,
/// two groups. Written out here rather than imported because an example cannot see inside a program's own source, and
/// checked against the program by a test there that asserts its constant has exactly this fingerprint.
const EXPECTED: &str = "04A9 0356";
const CARRIES_VERSION: &str = "proxtrace 2.0.0 and later";

fn fingerprint(public: &[u8; 32]) -> String {
    let hex: String = public[..4].iter().map(|byte| format!("{:02X}", byte)).collect();
    format!("{} {}", &hex[..4], &hex[4..])
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "proxtrace.exe".to_string())
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (at, pair) in text.as_bytes().chunks(2).enumerate() {
        out[at] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn fail(reason: &str) -> ! {
    eprintln!("sign_manifest: {}", reason);
    std::process::exit(1);
}
