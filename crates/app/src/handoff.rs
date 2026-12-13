//! The note a person pastes to the agent, so the agent is told the same things the app enforces.
//!
//! This exists because the alternative is a person describing the protocol from memory. Everything here is checked
//! by the app whether or not the agent read it, so the note is not a rulebook. It is the shortest honest answer to
//! "what do I do now", written for a reader who was not in the room when any of it was decided.
//!
//! Two things are deliberately absent. There is no pairing code, because the code is read out by a human and a note
//! with a code in it can be forwarded. There is no key, because the agent brings its own and the app never has the
//! private half.
//!
//! Two notes rather than one, because the reader is in one of two situations. [`text`] is for an agent that has never
//! been here: it needs the whole shape of the thing. [`again`] is for a machine this folder has already admitted, and
//! there the important sentence is a different one — the address may have changed, and the session id changed with it,
//! so a signature made for the last one is refused. Telling a returning agent the full protocol again wastes the one
//! thing it does not have; telling a new agent "you were here before" would be a lie.

/// What a person should hand over once an address exists.
///
/// `local_only` is not a detail: an address on loopback is reachable from this machine and from nowhere else, and a
/// note that said otherwise would have someone waiting for an agent that can never arrive.
pub fn text(address: &str, tools: &[(String, String)], local_only: bool) -> String {
    body(address, tools, local_only, None)
}

/// The note for a machine this folder has admitted before: the same endpoint, and the one fact that has changed.
pub fn again(address: &str, tools: &[(String, String)], local_only: bool, name: &str) -> String {
    body(address, tools, local_only, Some(name))
}

fn body(address: &str, tools: &[(String, String)], local_only: bool, returning: Option<&str>) -> String {
    let mut out = String::new();
    match returning {
        Some(name) => {
            out.push_str(&format!(
                "Proxtrace is open again on the folder {} was working in before.\n\n",
                name
            ));
            out.push_str(&format!("Address: {}\n", address));
            out.push_str(
                "This is a new session, so the session id is new: a signature made for the last one is refused, \n\
                 and the way in is the same as the first time — one person, one code.\n\n",
            );
        }
        None => {
            out.push_str("Proxtrace is open on one folder on this machine.\n\n");
            out.push_str(&format!("Address: {}\n", address));
        }
    }
    if local_only {
        out.push_str(
            "This address is this machine only. Nothing outside it can reach that address, so only run something here.\n",
        );
    }
    out.push_str(
        "Protocol: px1. Every request is signed with your key and a timestamp, so an unsigned request is refused \
         before anything is read.\n\n",
    );

    out.push_str("To get in, two requests and one person.\n");
    out.push_str("1. POST /px1/pair/begin with {\"name\": \"your name\"}, signed with the key you will use for everything.\n");
    out.push_str("2. The person at this machine is shown a twelve character code. Ask them to read it to you.\n");
    out.push_str("3. POST /px1/pair/prove with {\"code\": \"the code\"}, signed by the same key.\n");
    out.push_str(
        "Nothing before step 3 is admitted. The code is never sent to you over the network, and guessing is answered \
         with a refusal that costs you time.\n\n",
    );

    out.push_str("Once admitted, you may work inside the folder and nowhere else.\n");
    out.push_str("POST /px1/fs/list with {\"path\": \"sub/folder\"}   the folder, or \".\" for the top of it\n");
    out.push_str("POST /px1/fs/read with {\"path\": \"file.txt\"}\n");
    out.push_str("POST /px1/fs/stat with {\"path\": \"file.txt\"}   size and kind, without reading the bytes\n");
    out.push_str("POST /px1/fs/write with {\"path\": \"file.txt\", \"text\": \"contents\"}   replaces the file whole\n");
    out.push_str("POST /px1/fs/edit with {\"path\": \"file.txt\", \"find\": \"old\", \"replace\": \"new\"}   one piece of text\n");
    out.push_str("POST /px1/fs/search with {\"needle\": \"text\", \"path\": \"sub/folder\"}   the field is needle, not query\n");
    out.push_str("POST /px1/fs/mkdir with {\"path\": \"sub/folder\"}\n");
    out.push_str("POST /px1/fs/delete with {\"path\": \"file.txt\"}   there is no undo behind this one\n");
    out.push_str("POST /px1/fs/delete with {\"path\": \"sub/folder\", \"expect\": 7}   the folder and everything in it. expect is the number of entries you believe are below it, and a different number is a refusal that names both; without expect a folder is refused with the count it found\n");
    out.push_str("GET /px1/sys/info for the machine this folder is on\n");
    out.push_str("GET /px1/hello to ask where this stands\n");
    out.push_str("GET /px1/self to read what this session allows you: every tool, whether it is allowed, and the version\n");

    if tools.is_empty() {
        out.push_str("\nNo tools are offered in this session, so the folder is all there is.\n");
    } else {
        out.push_str("\nTools are listed by GET /px1/tools and called with POST /px1/tools/call, giving the tool, the \
                     command and the arguments.\n");
        for (name, summary) in tools {
            out.push_str(&format!("{}: {}\n", name, summary));
        }
    }

    out.push_str(
        "\nA path that leaves the folder is refused. The refusal is the answer, so a different spelling of the same \
         path is the same refusal.\n",
    );
    out.push_str(
        "Every change is recorded before it happens, and the record is kept outside the folder, so you cannot read it \
         or change it. Nothing you do is taken back afterwards: a delete is a delete, so ask if you are unsure.\n",
    );
    out.push_str(
        "A change may stop and wait for a person: up to two minutes, and a request that has not answered yet is not a \
         failure. Wait for that answer rather than sending the request again, because a second one queues behind the \
         first.\n",
    );
    out.push_str(
        "A refusal comes back with a code you can act on — px1.policy.denied, px1.jail.parent_escape, \
         px1.request.bad_request. A refused path names its reason, and the list is short. That code is the whole \
         answer: asking again in a different spelling is asking again.\n",
    );
    // The two things a note can point at instead of explaining. Signing is where an agent stalls: this note says every
    // request is signed and never says what over, and no amount of asking the person will answer that.
    out.push_str(
        "\nSigning is spelled out, header by header, in the brief this app prints with `proxtrace guide`, and as a \
         working client in `clients/proxtrace_agent.py` (Python, one pip package). Ask the person to paste the brief, \
         or to run `proxtrace guide --write` in the folder, which leaves it there as AGENTS.md.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Vec<(String, String)> {
        vec![("px-find".to_string(), "find files by name".to_string())]
    }

    #[test]
    fn a_returning_agent_is_told_what_changed_rather_than_the_whole_thing_again() {
        let note = again("https://quiet-rain.trycloudflare.com", &tools(), false, "laptop");
        assert!(note.contains("laptop"));
        assert!(note.contains("session id is new"), "{}", note);
        assert!(note.contains("POST /px1/pair/begin"), "the way in was not named: {}", note);
        // And it does not claim a new folder, because it is not one.
        assert!(!note.contains("Proxtrace is open on one folder on this machine."), "{}", note);
    }

    #[test]
    fn the_note_names_the_address_and_the_protocol() {
        let note = text("https://quiet-rain.trycloudflare.com", &tools(), false);
        assert!(note.contains("https://quiet-rain.trycloudflare.com"));
        assert!(note.contains("px1"));
        assert!(note.contains("/px1/pair/begin") && note.contains("/px1/pair/prove"));
    }

    /// O-21. Every `px1.…` the note names is a code the program can actually send.
    ///
    /// Found by pairing with the real app rather than by reading it: the note said a path that leaves the folder is
    /// refused with `px1.jail.escape`, and asking for `../../` answered `px1.jail.parent_escape`. There is no
    /// `px1.jail.escape` anywhere in the program — the sentence had been written against a constant (`px1.jail`) that
    /// nothing sent either. For a note whose closing promise is *"that code is the whole answer"*, that is the one
    /// line it cannot get wrong.
    #[test]
    fn every_code_the_note_names_is_one_the_program_sends() {
        let note = text("https://quiet-rain.trycloudflare.com", &tools(), false);
        // Every code this build can answer with, gathered from where they are defined rather than copied into a list:
        // the jail's twelve reasons, and the wire's own names.
        let mut known: Vec<String> = proxtrace_core::jail::RefusalKind::ALL.iter().map(|kind| kind.code().to_string()).collect();
        known.extend(
            [
                proxtrace_core::wire::codes::AUTH_BAD_SIGNATURE,
                proxtrace_core::wire::codes::AUTH_EXPIRED,
                proxtrace_core::wire::codes::AUTH_REVOKED,
                proxtrace_core::wire::codes::POLICY_DENIED,
                proxtrace_core::wire::codes::POLICY_NEEDS_APPROVAL,
                proxtrace_core::wire::codes::SESSION_PAUSED,
                proxtrace_core::wire::codes::SESSION_ALREADY_ACTIVE,
                proxtrace_core::wire::codes::PROTO_VERSION_UNSUPPORTED,
                proxtrace_core::wire::codes::BUDGET_EXHAUSTED,
                proxtrace_core::wire::codes::BAD_REQUEST,
                proxtrace_core::wire::codes::TOO_LARGE,
                proxtrace_core::wire::codes::NOT_FOUND,
                proxtrace_core::wire::codes::WRONG_METHOD,
                proxtrace_core::wire::codes::UNKNOWN_TOOL,
                proxtrace_core::wire::codes::UNKNOWN_COMMAND,
            ]
            .map(|code| code.to_string()),
        );
        let mut named = 0;
        for word in note.split(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '—') {
            let word = word.trim_end_matches(['.', ')', ',']);
            if !word.starts_with("px1.") || word == proxtrace_core::wire::PROTOCOL {
                continue;
            }
            named += 1;
            assert!(
                known.iter().any(|code| code == word),
                "the note tells an agent to act on {}, and this build never sends it. known: {:?}",
                word,
                known
            );
        }
        assert!(named >= 3, "the note stopped naming codes at all, so the sentence promises nothing: {}", note);
    }

    /// A note with a code in it can be forwarded, which turns a code the human reads out into a code that travelled
    /// over the network. So the shape of a code is what is refused here, not a particular code.
    #[test]
    fn the_note_never_carries_a_code_or_a_key() {
        let note = text("https://quiet-rain.trycloudflare.com", &tools(), false);
        for word in note.split_whitespace() {
            let bare: String = word.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let looks_like_a_code = bare.len() == proxtrace_core::pairing::CODE_LEN
                && bare.chars().all(|c| proxtrace_core::ids::ALPHABET.contains(&(c as u8)));
            assert!(!looks_like_a_code, "the note carries something shaped like a pairing code: {}", word);
        }
        assert!(!note.contains("PRIVATE KEY"), "{}", note);
    }

    /// O-5. An agent with a thirty-second timeout gives up on an act that is waiting for a person, retries, and the
    /// retry queues behind the first — which looks like a broken app from one side and a hammering agent from the
    /// other. The note has to say that waiting is normal, in both of its forms.
    #[test]
    fn an_agent_is_told_that_a_change_may_wait_two_minutes() {
        for note in [
            text("http://127.0.0.1:1", &tools(), true),
            again("http://127.0.0.1:1", &tools(), true, "laptop"),
        ] {
            assert!(note.contains("up to two minutes"), "{}", note);
            assert!(note.contains("not a failure"), "{}", note);
            assert!(note.contains("queues behind the first"), "{}", note);
        }
    }

    #[test]
    fn a_loopback_address_says_it_is_reachable_from_here_only() {
        let note = text("http://127.0.0.1:34567", &tools(), true);
        assert!(note.contains("this machine only"), "{}", note);
    }

    #[test]
    fn tools_are_named_with_what_they_do() {
        let note = text("http://127.0.0.1:1", &tools(), true);
        assert!(note.contains("px-find: find files by name"), "{}", note);
    }

    #[test]
    fn a_session_with_no_tools_says_so_instead_of_printing_a_heading_and_nothing_else() {
        let note = text("http://127.0.0.1:1", &[], true);
        assert!(note.contains("No tools are offered in this session"), "{}", note);
    }
}
