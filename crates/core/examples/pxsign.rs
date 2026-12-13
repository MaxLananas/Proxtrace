//! Sign one px1 request and print the headers as curl arguments.
//!
//! `pxsign METHOD TARGET BODY_FILE SESSION [NAME]`
//!
//! The seed is read from `$PX_SEED`, or `~/.px_agent_seed`, or made on first use. This is the client that paired with a
//! running 1.10.0 over a real tunnel during O-21's investigation, kept because the next time the door needs testing by
//! hand it is better to have this than to write it again: the server is what is under test, and everything about this
//! file is allowed to be ugly.
use proxtrace_core::auth::{b64_encode, AgentKey, SignedRequest};
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (method, target, body_file, session) = (&args[1], &args[2], &args[3], &args[4]);
    let name = args.get(5).cloned().unwrap_or_else(|| "arena".to_string());

    let body = if path_exists(body_file) { std::fs::read(body_file).unwrap() } else { Vec::new() };
    let where_the_key_lives = std::env::var("PX_SEED").unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        format!("{}/.px_agent_seed", home)
    });
    let seed = match std::fs::read(&where_the_key_lives) {
        Ok(bytes) if bytes.len() == 32 => {
            let mut a = [0u8; 32];
            a.copy_from_slice(&bytes);
            a
        }
        _ => {
            let mut a = [0u8; 32];
            proxtrace_core::rng::Rng::fill(&proxtrace_core::rng::OsRng, &mut a);
            std::fs::write(&where_the_key_lives, a).unwrap();
            eprintln!("new key; public {}", b64_encode(&a));
            a
        }
    };
    let key = AgentKey::from_seed(&seed);
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    let nonce = format!("{:x}{:x}", ts, std::process::id());
    let mut req = SignedRequest::new(method, target, &body, ts, &nonce, session);
    key.sign(&mut req);
    let headers = [
        ("x-px-proto", proxtrace_core::wire::PROTOCOL.to_string()),
        ("x-px-agent", b64_encode(&key.public_bytes())),
        ("x-px-ts", ts.to_string()),
        ("x-px-nonce", nonce),
        ("x-px-sig", req.sig),
        ("x-px-session", session.to_string()),
        ("x-px-id", format!("{ts}")),
        ("content-type", "application/json".to_string()),
        ("x-agent-name", name),
    ];
    for (k, v) in headers {
        print!("-H {} ", quote(&format!("{k}: {v}")));
    }
}

fn path_exists(p: &str) -> bool {
    std::path::Path::new(p).exists()
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
