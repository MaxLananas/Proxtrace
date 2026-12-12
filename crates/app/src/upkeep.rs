//! Whether there is a newer release, and putting it in place.
//!
//! This lived inside a session until 1.8.7, which was the wrong place for it. A person who wants the newer version
//! had to open a workspace first, and the notice appeared on the Settings tab of a folder they had already committed
//! to working in. The version of the program is a fact about this machine, not about a folder, so the check runs where
//! the folders are chosen and nowhere else.
//!
//! Three outcomes and only one of them is visible: a newer release is one line that names a key; being up to date is
//! nothing; a failure is nothing. A prompt that appears when the network is down is a prompt people learn to dismiss,
//! and the machine being offline is not news.

use crate::release::Latest;
use std::path::Path;
use std::sync::mpsc::Receiver;

pub struct Upkeep {
    /// The newer release, once one has been found and not yet installed.
    pub available: Option<Latest>,
    /// One sentence about the last check, for whoever wants to print it. Not drawn on the panel: see the module note.
    pub note: String,
    /// The version a person has been asked about and has not answered.
    pub asking: Option<String>,
    started: bool,
    news: Option<Receiver<Result<Latest, String>>>,
}

impl Default for Upkeep {
    fn default() -> Self {
        Upkeep::new()
    }
}

impl Upkeep {
    pub fn new() -> Upkeep {
        Upkeep {
            available: None,
            note: "not checked yet".to_string(),
            asking: None,
            started: false,
            news: None,
        }
    }

    /// Ask the repository, once and in the background, whether there is a newer release.
    ///
    /// Not in a debug build: a test that starts the program a hundred times must not ask GitHub a hundred times an
    /// hour, and the release a person runs is the one built without `debug_assertions`. Everything the answer does is
    /// in [`Upkeep::took_news`], which is where the tests point instead.
    pub fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        if cfg!(debug_assertions) {
            self.note = "not checked in a debug build".to_string();
            return;
        }
        self.note = "checking".to_string();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(crate::release::latest());
        });
        self.news = Some(receiver);
    }

    /// The answer, once. Returns what should be said out loud, which is nothing at all for the two quiet outcomes.
    pub fn poll(&mut self) -> Option<String> {
        let receiver = self.news.as_ref()?;
        match receiver.try_recv() {
            Ok(found) => {
                self.news = None;
                self.took_news(found)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.news = None;
                self.note = "not checked: the check stopped before it answered".to_string();
                None
            }
        }
    }

    /// What happens to the answer. A newer release is remembered and said once; the other two outcomes set the note
    /// and return nothing, because being up to date and being offline are not things to interrupt somebody for.
    pub fn took_news(&mut self, found: Result<Latest, String>) -> Option<String> {
        match found {
            Ok(latest) if crate::update::newer(latest.version(), crate::VERSION) => {
                self.note = format!("{} is out, and this is {}", latest.version(), crate::VERSION);
                let version = latest.version().to_string();
                self.available = Some(latest);
                Some(format!(
                    "update: {} is newer than {}. nothing has been downloaded. u installs it.",
                    version,
                    crate::VERSION
                ))
            }
            Ok(latest) => {
                self.note = format!("{} is the newest release", latest.version());
                self.available = None;
                None
            }
            Err(reason) => {
                self.note = format!("not checked: {}", reason);
                self.available = None;
                None
            }
        }
    }

    /// What the panel draws, if anything: one line, and only when there is something a person can do.
    pub fn line(&self) -> Option<String> {
        if let Some(version) = &self.asking {
            return Some(format!(
                "install {}? y replaces this program, and any other key leaves it alone",
                version
            ));
        }
        self.available
            .as_ref()
            .map(|latest| format!("{} is out. u installs it, and nothing is downloaded until you do.", latest.version()))
    }

    /// `u`: ask, do not act. The question is the whole safety of a feature that replaces the program.
    pub fn ask(&mut self) -> String {
        let Some(latest) = self.available.clone() else {
            return "there is nothing to install: no newer release has been found".to_string();
        };
        self.asking = Some(latest.version().to_string());
        format!("install {}? y replaces this program, and any other key leaves it", latest.version())
    }

    /// True when a key that is not `y` should be read as "no".
    pub fn asked(&self) -> bool {
        self.asking.is_some()
    }

    pub fn forget_the_question(&mut self) {
        self.asking = None;
    }

    /// `y`: fetch, check the hash, and swap the program for the new one.
    ///
    /// The download and the swap happen on the window's own thread, which stops the panel for a few seconds — the same
    /// thing the helper fetch does, and cheaper than a second thread that could replace the program out from under a
    /// frame being drawn.
    pub fn install(&mut self, app_dir: &Path) -> (String, Option<String>) {
        self.asking = None;
        let Some(latest) = self.available.clone() else {
            return ("there was nothing to install".to_string(), None);
        };
        if !cfg!(windows) {
            // Every release this project makes is a Windows program; taking one here would replace the build with
            // something that cannot run.
            return (
                format!("{} is a windows program and this build is for {}", latest.version(), std::env::consts::OS),
                None,
            );
        }
        let outcome = (|| -> Result<String, String> {
            let fetched = crate::release::fetch_latest(None)?;
            if !crate::update::newer(&fetched.version, crate::VERSION) {
                return Err(format!("{} is not newer than {}", fetched.version, crate::VERSION));
            }
            let exe = std::env::current_exe().map_err(|e| format!("this program cannot find itself: {}", e))?;
            let previous = crate::update::swap(&exe, &fetched.bytes)?;
            crate::ledger(
                app_dir,
                "update.done",
                &format!(
                    "{} replaced {} from the window, old one at {}",
                    fetched.version,
                    crate::VERSION,
                    previous.display()
                ),
            )?;
            Ok(format!(
                "{} is installed. close this window and open it again; the old program is at {}",
                fetched.version,
                previous.display()
            ))
        })();
        match outcome {
            Ok(line) => {
                self.note = format!("{} is installed, waiting to be opened", latest.version());
                self.available = None;
                ("installed. close and open the window to run it".to_string(), Some(line))
            }
            Err(reason) => (format!("nothing was replaced: {}", reason), Some(format!("update: nothing was replaced: {}", reason))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_release(version: &str) -> Latest {
        crate::release::parse(&format!(
            "{{\"tag_name\":\"v{}\",\"name\":\"Proxtrace v{}\",\"assets\":[{{\"name\":\"proxtrace.exe\",\"browser_download_url\":\"https://example.invalid/proxtrace.exe\"}}]}}",
            version, version
        ))
        .expect("a release")
    }

    /// A newer release is one line that names a key, and nothing is downloaded before that key is pressed.
    #[test]
    fn a_newer_release_is_one_line_and_a_key_and_never_a_download() {
        let mut upkeep = Upkeep::new();
        let said = upkeep.took_news(Ok(a_release("99.0.0")));
        assert!(said.expect("something to say").contains("u installs it"), "{:?}", upkeep.note);
        assert_eq!(upkeep.available.as_ref().map(|latest| latest.version().to_string()), Some("99.0.0".to_string()));
        let line = upkeep.line().expect("a line on the panel");
        assert!(line.contains("99.0.0 is out") && line.contains("nothing is downloaded"), "{}", line);
    }

    /// Being up to date, and being offline, are both silence. The note says which, for anybody who prints it.
    #[test]
    fn being_up_to_date_or_offline_is_a_note_and_not_a_nag() {
        let mut fresh = Upkeep::new();
        assert_eq!(fresh.took_news(Ok(a_release("0.0.1"))), None, "being up to date was said out loud");
        assert!(fresh.note.contains("is the newest release"), "{}", fresh.note);
        assert_eq!(fresh.line(), None, "a panel line for nothing to do: {:?}", fresh.line());

        let mut offline = Upkeep::new();
        assert_eq!(offline.took_news(Err("the name could not be looked up".to_string())), None);
        assert!(offline.note.contains("not checked"), "{}", offline.note);
        assert_eq!(offline.line(), None);
    }

    /// `u` asks and does not act; a key that is not `y` is a no.
    #[test]
    fn the_key_that_installs_asks_first_and_a_different_key_leaves_it_alone() {
        let mut upkeep = Upkeep::new();
        assert!(upkeep.ask().contains("nothing to install"));
        upkeep.took_news(Ok(a_release("99.0.0")));

        let question = upkeep.ask();
        assert!(question.contains("install 99.0.0?"), "{}", question);
        assert!(upkeep.asked());
        assert!(upkeep.line().expect("the question is on screen").contains("y replaces this program"));
        // Nothing was downloaded, and the release is still there to be installed after the question is dropped.
        assert!(upkeep.available.is_some());

        upkeep.forget_the_question();
        assert!(!upkeep.asked());
        assert!(upkeep.available.is_some());
    }
}
