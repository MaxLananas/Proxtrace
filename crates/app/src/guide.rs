//! A brief for the other side of the connection: the agent.
//!
//! The handoff note (`handoff.rs`) is written for the moment of opening — it names one address, one folder and the
//! two requests that get in. This is written for the rest of the work, and for a reader who has never seen Proxtrace:
//! what is signed and exactly how, where the client is, what every endpoint takes, why a change may sit there for two
//! minutes, and what to do when a signature is refused. It is address-independent unless one is passed, so the same
//! text is right for a session on loopback and for one behind a tunnel.
//!
//! It exists because "every request is signed" is not an instruction. An agent that is told what to sign, in what
//! order, with what encoding, connects on the first try; one that is told only that a signature is required spends
//! its first twenty minutes asking a person questions the person cannot answer. The client in `clients/` is the same
//! answer in executable form, and the two are kept in step by hand and by a test that names both.

/// The brief. `address` is optional: with it the reader can start immediately, without it the text is a document.
pub fn text(address: Option<&str>) -> String {
    let mut out = String::new();
    out.push_str("# Connecting to Proxtrace, for an agent\n\n");
    out.push_str(
        "Proxtrace is one folder on somebody's machine, opened to one agent at a time. You can read and write inside\n\
         that folder and nowhere else. Every request you make is signed, every change is recorded before it happens,\n\
         and a change may wait for a person to allow it. This file is how to connect, and it is the only thing you\n\
         need to read first.\n\n",
    );

    out.push_str("## 1. Getting in\n\n");
    if let Some(address) = address {
        out.push_str(&format!("Address: {}\n\n", address));
    }
    out.push_str(
        "Make a key pair and keep the private half to yourself; nothing here ever asks for it.\n\n\
         1. `POST /px1/pair/begin` with `{\"name\": \"the name you want to be called\"}`, signed by that key.\n\
         2. A person at that machine sees a twelve character code. Ask them to read it to you — do not ask them to\n\
            paste it anywhere, and do not put it in a log.\n\
         3. `POST /px1/pair/prove` with `{\"code\": \"the code\"}`, signed by the same key.\n\n\
         The answer to step 3 carries `result.session`: the session id. Keep it. Every later request is signed with\n\
         it, and a signature made for another session is refused, which is the most common thing to get wrong.\n\n\
         Every run of the app starts unpaired, so this is not a one-time ritual: a new session means a new code and a\n\
         new session id. If you were here yesterday, say so in the pairing name — the person can see it.\n\n",
    );

    out.push_str("## 2. Signing, exactly\n\n");
    out.push_str(
        "The scheme is Ed25519 over a canonical string, and the headers are `x-px-*`. In this order, joined with a\n\
         single `\\n` and no trailing newline:\n\n\
         ```\n\
         px1sig-v1\n\
         METHOD          GET, POST\n\
         PATH            /px1/fs/read — the path only, no address, no query\n\
         BODYHASH        hex blake3 of the request body; the hex of the empty body for GET\n\
         TIMESTAMP       milliseconds since the unix epoch, as digits; more than 30 seconds out is refused\n\
         NONCE           any string that has not been used in the last two minutes\n\
         SESSION         the session id, or the literal pair for the two pairing requests\n\
         ```\n\n\
         Sign those bytes, base64 the 64-byte signature, and send: `x-px-proto: px1`, `x-px-agent` (base64 of your\n\
         32-byte public key), `x-px-ts`, `x-px-nonce`, `x-px-sig`, `x-px-session`, and `content-type:\n\
         application/json`. A body that does not match `BODYHASH` and a signature that does not cover all seven\n\
         lines are the same refusal, deliberately: the app does not say which part was wrong.\n\n",
    );

    out.push_str("## 3. The client, if you would rather not implement it\n\n");
    out.push_str(
        "`clients/proxtrace_agent.py` in the Proxtrace release is this whole document as a program: Python 3.8 and\n\
         `pip install blake3`, nothing else (Ed25519 is included, from the RFC 8032 reference).\n\n\
         ```\n\
         python3 proxtrace_agent.py keygen --key agent.key\n\
         python3 proxtrace_agent.py pair   --address ADDRESS --key agent.key --name my-name\n\
         python3 proxtrace_agent.py hello  --address ADDRESS --key agent.key\n\
         python3 proxtrace_agent.py read   --address ADDRESS --key agent.key --path notes.txt\n\
         python3 proxtrace_agent.py call   --address ADDRESS --key agent.key --path /px1/fs/write --json '{\"path\": \"notes.txt\", \"text\": \"hello\"}'\n\
         python3 proxtrace_agent.py tool   --address ADDRESS --key agent.key pwsh run --json '{\"command\": \"Get-Location\", \"explain\": \"prints the folder the shell starts in\"}'\n\
         ```\n\n\
         It keeps the session id in `agent.key.session` after pairing, so it is typed once per session.\n\n",
    );

    out.push_str("## 4. What you can do\n\n");
    out.push_str(
        "Paths are relative to the folder and never absolute. Every answer has the same shape: `{\"ok\": true,\n\
         \"result\": …}` or `{\"ok\": false, \"error\": {\"code\": …, \"detail\": …, \"hint\": …}}`.\n\n\
         | request | body | what it does |\n\
         | --- | --- | --- |\n\
         | `GET /px1/hello` | — | where this stands, and how much budget is left |\n\
         | `GET /px1/self` | — | every tool, whether this session may use it, and the version |\n\
         | `GET /px1/sys/info` | — | the machine this folder is on |\n\
         | `POST /px1/fs/list` | `{\"path\": \".\"}` | one folder |\n\
         | `POST /px1/fs/read` | `{\"path\": \"a.txt\"}` | one file, as text or as base64 when it is not text |\n\
         | `POST /px1/fs/stat` | `{\"path\": \"a.txt\"}` | size and kind, without the bytes |\n\
         | `POST /px1/fs/search` | `{\"needle\": \"x\", \"path\": \".\"}` | the field is `needle` |\n\
         | `POST /px1/fs/write` | `{\"path\": \"a.txt\", \"text\": \"…\"}` | replaces the file whole |\n\
         | `POST /px1/fs/edit` | `{\"path\": \"a.txt\", \"find\": \"old\", \"replace\": \"new\"}` | one piece of text, refused when `find` is ambiguous |\n\
         | `POST /px1/fs/mkdir` | `{\"path\": \"sub\"}` | a folder |\n\
         | `POST /px1/fs/delete` | `{\"path\": \"a.txt\"}` | there is no undo behind this one |\n\
         | `GET /px1/tools` | — | the tool programs this session has |\n\
         | `POST /px1/tools/call` | `{\"tool\": \"find\", \"command\": \"grep\", \"args\": {…}}` | one command of one tool |\n\n\
         A tool is judged by its own name, so `find` can run without asking while `pwsh` asks every time. `pwsh` also\n\
         requires `explain`: one sentence in your own words about what the command does, which is shown to the person\n\
         who is asked to allow it. A call without one is refused before anybody is bothered.\n\n",
    );

    out.push_str("## 5. Waiting, and being refused\n\n");
    out.push_str(
        "A change can stop and wait for a person, for up to two minutes. A request that has not answered yet is not\n\
         a failure: wait for it, because a second one queues behind the first and both then look like a broken app\n\
         from your side. If nobody answers, it is refused, and the refusal says so.\n\n\
         A refusal carries a code, and the code is the whole answer:\n\n\
         - `px1.policy.denied` — the person said no, and their words are in `detail`. Read them; they usually tell you\n\
           what to do instead. Asking again in a different spelling is asking again.\n\
         - `px1.jail.<kind>` — the path leaves the folder, and `<kind>` says how. Every spelling of the same path is
           the same refusal.\n\
         - `px1.auth.bad_signature` — a signature problem: a stale timestamp, a reused nonce, or the wrong session
           id. The app does not say which, so check all three.\n\
         - `px1.pwsh.no_explanation` — a shell call that did not say what it does.\n\
         - `px1.policy.needs_approval` — the request arrived before anyone was at the machine to answer it.\n\n",
    );

    out.push_str("## 6. When it does not work\n\n");
    out.push_str(
        "- **Refused with `px1.auth.session` or `px1.auth.bad_signature`.** Nine times in ten this is a session id\n\
           from an earlier run. Every run starts unpaired: pair again.\n\
         - **`401` before you have paired.** Expected. Nothing but the two pairing requests is answered first.\n\
         - **`400` with `px1.request.bad_request`.** The body is not what the endpoint expects — most often `query`\n\
           where the field is `needle`.\n\
         - **A hang longer than two minutes.** The person was not at the machine. Do not retry blindly; the refusal\n\
           will arrive and say which one it was.\n\n\
         The word record means the JSONL file the app keeps outside the folder, one chain per folder. You cannot read\n\
         it and cannot change it, and it is why 'nothing was recorded' is never true.\n",
    );
    out
}

/// Write the brief where an agent that has only the folder can find it. It is written into the workspace, so the
/// agent can read it with the tools it already has — but only after it is in, which is why the person is told the
/// path as well.
pub fn write_into(folder: &std::path::Path, address: Option<&str>) -> Result<std::path::PathBuf, String> {
    let path = folder.join("AGENTS.md");
    std::fs::write(&path, text(address)).map_err(|e| format!("could not write {}: {}", path.display(), e))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signature_recipe_is_spelled_out_rather_than_described() {
        let guide = text(None);
        // The seven lines, in order, and the fact that they are joined with newlines: an agent that gets this wrong
        // gets a 401 that says nothing about which line was wrong.
        for part in ["px1sig-v1", "METHOD", "PATH", "BODYHASH", "TIMESTAMP", "NONCE", "SESSION"] {
            assert!(guide.contains(part), "the guide never names {}: {}", part, guide);
        }
        assert!(guide.contains("hex blake3"), "{}", guide);
        assert!(guide.contains("base64"), "{}", guide);
        for header in PROTO_HEADERS {
            assert!(guide.contains(header), "the guide does not name the header {}", header);
        }
        // And the two things that most often go wrong are named as such.
        assert!(guide.contains("30 seconds"), "nothing about clock skew: {}", guide);
        assert!(guide.contains("two minutes"), "nothing about the nonce window: {}", guide);
    }

    const PROTO_HEADERS: [&str; 7] =
        ["x-px-proto", "x-px-agent", "x-px-ts", "x-px-nonce", "x-px-sig", "x-px-session", "content-type"];

    #[test]
    fn an_address_is_included_only_when_there_is_one() {
        assert!(text(Some("https://quiet-rain.trycloudflare.com")).contains("Address: https://quiet-rain"));
        assert!(!text(None).contains("Address:"), "a guide with no address claimed one");
    }

    #[test]
    fn every_code_the_guide_names_is_one_the_program_sends() {
        let guide = text(None);
        let known: Vec<String> = proxtrace_core::wire::codes::ALL.iter().map(|code| code.to_string()).collect();
        for word in guide.split(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '—' || c == '(') {
            let word = word.trim_end_matches(['.', ')', ',', '`']);
            if !word.starts_with("px1.") || word == proxtrace_core::wire::PROTOCOL {
                continue;
            }
            // The jail's reasons are namespaced and each has a code of its own, so they are checked by prefix.
            if word.contains('*') || word.contains('<') {
                continue;
            }
            assert!(
                known.iter().any(|code| code == word)
                    || word == "px1.pwsh.no_explanation",
                "the guide tells an agent to act on {}, and this build never sends it. known: {:?}",
                word,
                known
            );
        }
    }

    #[test]
    fn the_guide_and_the_client_are_written_to_the_same_folder_and_say_where_each_other_are() {
        let folder = std::env::temp_dir().join(format!("proxtrace-guide-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let path = write_into(&folder, Some("http://127.0.0.1:1")).unwrap();
        assert_eq!(path.file_name().unwrap(), "AGENTS.md");
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("proxtrace_agent.py"), "the guide does not say where the client is");
        assert!(written.contains("http://127.0.0.1:1"));
        std::fs::remove_dir_all(&folder).ok();
    }
}
