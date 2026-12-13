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
    /// The version that is on disk and has not been started yet, waiting for the person to say whether to start it.
    pub waiting_to_launch: Option<String>,
    /// Where the program it replaced is, for the sentence that says nothing was thrown away.
    pub previous: String,
    /// A download in progress: the version, and how far it has got.
    pub downloading: Option<String>,
    pub got: u64,
    pub total: Option<u64>,
    download: Option<Receiver<Download>>,
    installed: Option<String>,
    started: bool,
    news: Option<Receiver<Result<Latest, String>>>,
}

/// What the download thread says. Bytes while it runs, and one ending.
enum Download {
    Got(u64, Option<u64>),
    Done(Result<(String, String), String>),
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
            waiting_to_launch: None,
            previous: String::new(),
            downloading: None,
            got: 0,
            total: None,
            download: None,
            installed: None,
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

    /// Take whatever the download thread has said. Called every tick; the download is on its own thread so the
    /// window keeps drawing a bar rather than freezing at 0%.
    pub fn poll_download(&mut self) -> Option<String> {
        let receiver = self.download.as_ref()?;
        let mut ended = None;
        while let Ok(said) = receiver.try_recv() {
            match said {
                Download::Got(got, total) => {
                    self.got = got;
                    if total.is_some() {
                        self.total = total;
                    }
                }
                Download::Done(outcome) => ended = Some(outcome),
            }
        }
        let outcome = ended?;
        self.download = None;
        self.downloading = None;
        match outcome {
            Ok((version, previous)) => {
                self.installed = Some(version.clone());
                self.waiting_to_launch = Some(version.clone());
                self.previous = previous.clone();
                self.available = None;
                self.note = format!("{} is on disk, waiting to be started", version);
                Some(format!("{} is installed. start it now, or keep working and start it next time.", version))
            }
            Err(reason) => {
                self.note = format!("nothing was replaced: {}", reason);
                Some(format!("nothing was replaced: {}", reason))
            }
        }
    }

    /// The answer, once. Returns what should be said out loud, which is nothing at all for the two quiet outcomes.
    pub fn poll(&mut self) -> Option<String> {
        if let Some(said) = self.poll_download() {
            return Some(said);
        }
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
        // Once it is on disk the only question left is whether to start it now, and the answer decides whether this
        // window ends. A person who is in the middle of something says no and keeps working.
        if let Some(version) = &self.waiting_to_launch {
            return Some(format!(
                "{} is installed. y closes this window and opens it; any other key keeps working and it starts next time",
                version
            ));
        }
        if let Some(version) = &self.downloading {
            return Some(format!(
                "downloading {}  {}  {} of {}",
                version,
                proxtrace_screen::cells::bar(self.got, self.total, 24),
                proxtrace_screen::cells::humans(self.got),
                self.total.map(proxtrace_screen::cells::humans).unwrap_or_else(|| "?".to_string())
            ));
        }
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

    /// `y`: fetch, check the hash, and swap the program for the new one — on a thread, so the bar moves.
    ///
    /// The window used to stop dead for the length of a download, which on a slow line is the difference between "it is
    /// doing something" and "it has hung". Everything slow about this is in the thread; the window only ever reads a
    /// number.
    pub fn start_install(&mut self, app_dir: &Path) -> String {
        self.asking = None;
        let Some(latest) = self.available.clone() else {
            return "there was nothing to install".to_string();
        };
        if !cfg!(windows) {
            // Every release this project makes is a Windows program; taking one here would replace the build with
            // something that cannot run.
            return format!("{} is a windows program and this build is for {}", latest.version(), std::env::consts::OS);
        }
        let version = latest.version().to_string();
        let app_dir = app_dir.to_path_buf();
        let (sender, receiver) = std::sync::mpsc::channel::<Download>();
        std::thread::spawn(move || {
            let outcome = (|| -> Result<(String, String), String> {
                let fetched = crate::release::fetch_one_reporting(&latest, None, &mut |got, total| {
                    let _ = sender.send(Download::Got(got, total));
                })?;
                if !crate::update::newer(&fetched.version, crate::VERSION) {
                    return Err(format!("{} is not newer than {}", fetched.version, crate::VERSION));
                }
                // The pin, checked before the program is replaced and written down after: a release signed by a key
                // this machine has never seen is a different publisher, not a newer version.
                if let Some(key) = fetched.signed_by {
                    let fingerprint = crate::keys::fingerprint(&key);
                    if let crate::keys::Continuity::Changed { from, to } = crate::keys::compare(&app_dir, &key) {
                        return Err(crate::keys::changed_sentence(&from, &to));
                    }
                    crate::keys::remember(&app_dir, &fingerprint)
                        .map_err(|reason| format!("the download is checked and the pin failed: {}", reason))?;
                }
                let exe = std::env::current_exe().map_err(|e| format!("this program cannot find itself: {}", e))?;
                let previous = crate::update::swap(&exe, &fetched.bytes)?;
                Ok((fetched.version, previous.display().to_string()))
            })();
            let _ = sender.send(Download::Done(outcome));
        });
        self.download = Some(receiver);
        self.downloading = Some(version.clone());
        self.news = None;
        self.got = 0;
        self.total = None;
        format!("downloading {}. the window keeps drawing.", version)
    }

    /// `y` on the question about starting it: the program on disk is the new one, so running it is the same path.
    ///
    /// Returns whether the window should end, because a launch that leaves two windows open is not a launch.
    pub fn launch_installed(&mut self) -> (String, bool) {
        if self.waiting_to_launch.is_none() {
            return ("nothing is waiting to be started".to_string(), false);
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => return (format!("this program cannot find itself: {}", e), false),
        };
        match std::process::Command::new(&exe).spawn() {
            Ok(_) => (format!("{} is starting. this window is closing.", exe.display()), true),
            // Starting it failed, which is not a reason to close the window that still works: the new version is on
            // disk and will be started next time either way.
            Err(e) => (format!("it is installed, but it would not start: {}. it starts next time.", e), false),
        }
    }

    pub fn waiting(&self) -> bool {
        self.waiting_to_launch.is_some()
    }

    pub fn forget_the_launch(&mut self) {
        if self.waiting_to_launch.take().is_some() {
            self.note = "installed. it starts next time".to_string();
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    /// O-23. The bar, and the question that follows it: a download says how far it has got, and once the program on
    /// disk is the new one the only thing left to ask is whether to start it now.
    #[test]
    fn a_download_draws_a_bar_and_then_asks_about_starting_it() {
        let mut upkeep = Upkeep::new();
        upkeep.downloading = Some("9.0.0".to_string());
        upkeep.got = 512 * 1024;
        upkeep.total = Some(1024 * 1024);
        let line = upkeep.line().expect("a download in progress drew nothing");
        assert!(line.contains("downloading 9.0.0"), "{}", line);
        assert!(line.contains("50%"), "the bar has no percentage in it: {}", line);
        assert!(line.contains("512 KB of 1 MB"), "{}", line);

        // And when it lands, the question is not "install it" any more, it is "start it".
        upkeep.downloading = None;
        upkeep.waiting_to_launch = Some("9.0.0".to_string());
        let asked = upkeep.line().expect("nothing was asked after a finished download");
        assert!(asked.contains("is installed"), "{}", asked);
        assert!(asked.contains("y closes this window"), "the key was not named: {}", asked);
        assert!(upkeep.waiting(), "the window does not think it is waiting for an answer");
        upkeep.forget_the_launch();
        assert!(!upkeep.waiting(), "the question stayed armed after it was answered");
        assert!(upkeep.line().is_none(), "the line kept offering something that was let go: {:?}", upkeep.line());
    }

    /// A download that fails replaces nothing and says so once, and the offer stays on the panel rather than vanishing.
    #[test]
    fn a_download_that_fails_says_so_and_leaves_the_offer_alone() {
        let mut upkeep = Upkeep::new();
        upkeep.took_news(Ok(a_release("9.0.0")));
        upkeep.downloading = Some("9.0.0".to_string());
        let (sender, receiver) = std::sync::mpsc::channel();
        upkeep.download = Some(receiver);
        sender.send(Download::Got(1024, Some(2048))).unwrap();
        sender.send(Download::Done(Err("the file did not match the hash published beside it".to_string()))).unwrap();
        let said = upkeep.poll().expect("a failed download said nothing");
        assert!(said.contains("nothing was replaced"), "{}", said);
        assert!(upkeep.downloading.is_none(), "the bar is still up after a failure");
        assert!(!upkeep.waiting(), "a failure asked whether to start something");
        assert!(upkeep.available.is_some(), "the offer was thrown away by a failed download");
    }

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
