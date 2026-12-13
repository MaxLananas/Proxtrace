//! Where a request stops and waits for a person.
//!
//! A tool in [`Mode::Ask`](proxtrace_core::perm::Mode::Ask) is not refused and it is not run: it is *held*. This module
//! is the holding place. The wire thread raises an ask and blocks; the window (or a terminal, in the printed mode)
//! reads it with [`AskDesk::open`] and answers with [`AskDesk::answer`]. Nothing else can answer, and there is no path
//! where an unanswered ask becomes a yes.
//!
//! Three properties are deliberate.
//!
//! **The wait has an end.** A hundred and twenty seconds, then the answer is no, with a sentence the agent can read.
//! An agent that is waiting is not an emergency, but a person who has walked away should not come back to a queue of
//! requests that are still technically alive.
//!
//! **A denied ask carries words.** [`Answer::DenyNote`] exists because "no" alone teaches an agent nothing: it retries
//! with a different spelling and the person says no again. "No, that file is generated" ends the conversation.
//!
//! **Nobody attending means no.** [`AskDesk::nobody`] refuses rather than accepting, so a person who starts the server
//! from a script with no window gets refusals that name the reason instead of a silent yes that looks the same in the
//! record as a person agreeing.
//!
//! The lock here is never held across a sleep: the window answers through the same mutex the raiser is looking at, so
//! holding it while waiting would deadlock against the only thing that can end the wait.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a person has to answer before the answer becomes no.
pub const ASK_TIMEOUT_MS: u64 = 120_000;

/// How often the waiting thread looks for an answer. Short enough that the window feels immediate, long enough that a
/// waiting thread costs nothing worth measuring.
const TICK: Duration = Duration::from_millis(20);

/// One held request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: u64,
    /// The tool name as the policy knows it, e.g. `fs.write`.
    pub tool: String,
    /// What it wants to do, in the agent's own terms, e.g. `write docs/readme.md`. Short, because it is a question.
    pub summary: String,
    /// The agent's own sentence about what the command does, when a tool demands one. `pwsh` demands one: a person is
    /// being asked to approve arbitrary code, and "run pwsh: Remove-Item -Recurse .\build" asks them to work out the
    /// consequences on their own. The sentence is the agent's claim, shown as its claim and not as the app's.
    pub detail: Option<String>,
    pub asked_ms: u64,
}

impl Ask {
    /// The line the window draws, and the line the printed mode prints.
    pub fn line(&self) -> String {
        format!("{} wants to {}", self.tool, self.summary)
    }

    /// The second line, when the agent said something about the first one.
    pub fn detail_line(&self) -> Option<String> {
        self.detail.as_ref().map(|detail| format!("it says: {}", detail))
    }
}

/// What the person said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Accept,
    /// No, and nothing more. An agent is told the person refused it.
    Deny,
    /// No, with a sentence for the agent: the reason, or what to do instead.
    DenyNote(String),
}

impl Answer {
    pub fn is_accept(&self) -> bool {
        matches!(self, Answer::Accept)
    }

    /// What the agent is told. The code is the same for both refusals — the agent's problem is the same — and the
    /// detail is where the human's words go, so nothing has to parse a sentence to find out what happened.
    pub fn detail(&self, tool: &str) -> String {
        match self {
            Answer::Accept => String::new(),
            Answer::Deny => format!("{}: the person at the window refused this", tool),
            Answer::DenyNote(note) => format!("{}: the person at the window said no: {}", tool, note.trim()),
        }
    }

    /// How the window describes an answer it has just given, so the person sees what they did.
    pub fn said(&self, tool: &str) -> String {
        match self {
            Answer::Accept => format!("{}: you let it run", tool),
            Answer::Deny => format!("{}: you refused it", tool),
            Answer::DenyNote(note) => format!("{}: you refused it and said \"{}\"", tool, note.trim()),
        }
    }
}

#[derive(Clone, Debug)]
enum Behaviour {
    /// A person reads the ask and answers it.
    Attend,
    /// No person. Refuse with the reason, so a form of words in the record never looks like a person agreeing.
    Nobody(String),
    /// The answer is known before the question: tests and tools that drive the server without a window.
    Always(Answer),
}

struct State {
    next: u64,
    open: Vec<Ask>,
    answers: BTreeMap<u64, Answer>,
    behaviour: Behaviour,
    closed: bool,
}

/// The one place asks live. Cloned into the server and into the window, because they are two ends of one question.
#[derive(Clone)]
pub struct AskDesk {
    inner: Arc<Mutex<State>>,
}

impl AskDesk {
    fn with(behaviour: Behaviour) -> AskDesk {
        AskDesk {
            inner: Arc::new(Mutex::new(State {
                next: 1,
                open: Vec::new(),
                answers: BTreeMap::new(),
                behaviour,
                closed: false,
            })),
        }
    }

    /// A person is looking at the window and will answer.
    pub fn attended() -> AskDesk {
        AskDesk::with(Behaviour::Attend)
    }

    /// Nobody is looking. Every ask is refused, with `reason` given to the agent, so the cause is in the transcript.
    pub fn nobody(reason: &str) -> AskDesk {
        AskDesk::with(Behaviour::Nobody(reason.to_string()))
    }

    /// Every ask gets the same answer without waiting. For tests, and for a person who has decided in advance.
    pub fn always(answer: Answer) -> AskDesk {
        AskDesk::with(Behaviour::Always(answer))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Hold until somebody answers, and give back what they said.
    ///
    /// This is called from the wire thread, on the request that is being held. It returns an [`Answer`] in every case:
    /// accepted, refused, timed out or interrupted. There is no `Option`, because "nobody answered" and "no" are the
    /// same instruction to the agent and forcing every caller to remember that is how one of them forgets.
    pub fn raise(&self, tool: &str, summary: &str, now_ms: u64) -> Answer {
        self.raise_with(tool, summary, None, now_ms)
    }

    /// The same, with the agent's own sentence about what it is about to do. A second line rather than a longer first
    /// one: the command and the claim about the command are different kinds of thing, and a person deciding should be
    /// able to see which is which.
    pub fn raise_with(&self, tool: &str, summary: &str, detail: Option<&str>, now_ms: u64) -> Answer {
        let (id, behaviour) = {
            let mut state = self.lock();
            match &state.behaviour {
                Behaviour::Always(answer) => return answer.clone(),
                Behaviour::Nobody(reason) => return Answer::DenyNote(reason.clone()),
                Behaviour::Attend => {}
            }
            if state.closed {
                return Answer::DenyNote("the window closed before this was answered".to_string());
            }
            let id = state.next;
            state.next += 1;
            state.open.push(Ask {
                id,
                tool: tool.to_string(),
                summary: summary.to_string(),
                detail: detail.map(|d| d.to_string()),
                asked_ms: now_ms,
            });
            (id, ())
        };
        let _ = behaviour;
        let started = Instant::now();
        loop {
            {
                let mut state = self.lock();
                if let Some(answer) = state.answers.remove(&id) {
                    state.open.retain(|ask| ask.id != id);
                    return answer;
                }
                if state.closed {
                    state.open.retain(|ask| ask.id != id);
                    return Answer::DenyNote("the window closed before this was answered".to_string());
                }
            }
            if started.elapsed() >= Duration::from_millis(ASK_TIMEOUT_MS) {
                let mut state = self.lock();
                state.open.retain(|ask| ask.id != id);
                return Answer::DenyNote(format!(
                    "nobody answered within {} seconds, so this was refused rather than allowed",
                    ASK_TIMEOUT_MS / 1000
                ));
            }
            std::thread::sleep(TICK);
        }
    }

    /// What is waiting, oldest first. The window reads this every frame; it is cheap and it never blocks.
    pub fn open(&self) -> Vec<Ask> {
        self.lock().open.clone()
    }

    /// The oldest ask, which is the one the window asks about.
    pub fn head(&self) -> Option<Ask> {
        self.lock().open.first().cloned()
    }

    /// The person's answer. False means the ask is already gone — answered twice, timed out, or never existed — which
    /// the window reports rather than pretending it landed.
    pub fn answer(&self, id: u64, answer: Answer) -> bool {
        let mut state = self.lock();
        if !state.open.iter().any(|ask| ask.id == id) {
            return false;
        }
        state.answers.insert(id, answer);
        true
    }

    /// The window is closing. Every held request ends as a refusal that says why.
    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.open.clear();
    }

    /// Asked so the window can say what happened to a question it was showing when it closed.
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn an_attended_ask_waits_for_the_answer_and_gives_it_back() {
        let desk = AskDesk::attended();
        let answering = desk.clone();
        let (send, recv) = mpsc::channel();
        let waiting = std::thread::spawn(move || {
            let answer = desk.raise("fs.write", "write docs/readme.md", 1_000);
            send.send(answer).unwrap();
        });
        // The ask is visible before it is answered, which is the whole point of holding it.
        let mut head = None;
        for _ in 0..200 {
            if let Some(ask) = answering.head() {
                head = Some(ask);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let ask = head.expect("the ask should be visible while it is held");
        assert_eq!(ask.tool, "fs.write");
        assert_eq!(ask.line(), "fs.write wants to write docs/readme.md");
        assert!(answering.answer(ask.id, Answer::DenyNote("that file is generated".to_string())));
        assert_eq!(
            recv.recv_timeout(Duration::from_secs(5)).unwrap(),
            Answer::DenyNote("that file is generated".to_string())
        );
        waiting.join().unwrap();
        assert!(answering.open().is_empty(), "an answered ask is not still waiting");
    }

    #[test]
    fn an_answer_to_a_question_nobody_asked_is_refused_rather_than_stored() {
        let desk = AskDesk::attended();
        assert!(!desk.answer(7, Answer::Accept));
        assert!(desk.head().is_none());
    }

    #[test]
    fn nobody_attending_is_a_refusal_that_says_why_rather_than_a_yes() {
        let desk = AskDesk::nobody("there is no window open, so nothing ran");
        let answer = desk.raise("fs.write", "write a file", 1_000);
        assert_eq!(answer, Answer::DenyNote("there is no window open, so nothing ran".to_string()));
        assert!(desk.open().is_empty());
    }

    #[test]
    fn a_desk_that_always_answers_never_waits_and_never_shows_a_question() {
        let desk = AskDesk::always(Answer::Accept);
        assert!(desk.raise("fs.write", "write a file", 1_000).is_accept());
        assert!(desk.head().is_none());
    }

    #[test]
    fn closing_the_window_refuses_what_is_still_held_instead_of_leaving_it_hanging() {
        let desk = AskDesk::attended();
        let closing = desk.clone();
        let waiting = std::thread::spawn(move || desk.raise("fs.write", "write a file", 1_000));
        for _ in 0..200 {
            if closing.head().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        closing.close();
        let answer = waiting.join().unwrap();
        match answer {
            Answer::DenyNote(note) => assert!(note.contains("closed"), "{}", note),
            other => panic!("a closed window must refuse, got {:?}", other),
        }
        assert!(closing.is_closed());
    }

    #[test]
    fn the_words_a_refusal_carries_are_the_words_the_agent_reads() {
        assert_eq!(Answer::Deny.detail("fs.write"), "fs.write: the person at the window refused this");
        assert_eq!(
            Answer::DenyNote("  that file is generated \n".to_string()).detail("fs.write"),
            "fs.write: the person at the window said no: that file is generated"
        );
        assert_eq!(Answer::Accept.detail("fs.write"), "");
        assert_eq!(
            Answer::DenyNote("that file is generated".to_string()).said("fs.write"),
            "fs.write: you refused it and said \"that file is generated\""
        );
    }
}
