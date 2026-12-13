//! Fetching the tunnel helper from inside the window.
//!
//! The helper is the one thing without which this program does nothing at all: no helper, no tunnel, no agent, and a
//! folder open to nobody. It used to be reachable only as `proxtrace helper add` or as a yes/no prompt in the printed
//! mode, which is fine for a terminal and useless for somebody who double-clicked an icon — they would find out the
//! program was pointless only after pairing failed.
//!
//! So the window can fetch it too, and it does it the same way the command does: Cloudflare's own release for this
//! platform, over https through `curl`, hashed on arrival, the hash recorded, the file placed where this app keeps it.
//! The download runs on a thread so the window keeps drawing and a person can see that something is happening; the
//! screen polls the channel and never blocks on a socket.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

/// What happened, in the order it happened. The window shows the last one and turns the second into a status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// How far a download has got. `total` is `None` when the server did not promise a size, which is the honest
    /// answer and not a zero.
    Got { got: u64, total: Option<u64> },
    Reading { source: String },
    Read { bytes: usize, blake3: String },
    Installed { version: String, blake3: String, bytes: usize },
    Failed(String),
}

/// Whether there is a helper, and where it came from. The same four places the app searches, collapsed into what the
/// window needs to say: it is here, it is not, or it is on the path because somebody else put it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Helper {
    None,
    /// Installed by this app, with the version it recorded.
    Installed { version: String, path: String },
    /// Found on the path, so this app did not install it.
    OnPath { path: String },
}

impl Helper {
    pub fn is_there(&self) -> bool {
        !matches!(self, Helper::None)
    }

    /// One short word for a row, so a settings list can say what is there without a sentence running off the end.
    pub fn word(&self) -> &'static str {
        match self {
            Helper::None => "none",
            Helper::Installed { .. } => "installed",
            Helper::OnPath { .. } => "on path",
        }
    }

    /// The whole thing, for the line under the list.
    pub fn sentence(&self) -> String {
        match self {
            Helper::None => "no helper: this machine cannot be reached from outside".to_string(),
            Helper::Installed { version, path } => format!("{} ({})", path, version),
            Helper::OnPath { path } => format!("{} (found on your path)", path),
        }
    }
}

pub fn status(app_dir: &Path) -> Helper {
    if let Some(record) = crate::install::read_record(app_dir) {
        let path = crate::install::dest(app_dir);
        if path.exists() {
            return Helper::Installed { version: record.version, path: path.display().to_string() };
        }
    }
    if crate::install::dest(app_dir).exists() {
        return Helper::Installed {
            version: "no record beside it".to_string(),
            path: crate::install::dest(app_dir).display().to_string(),
        };
    }
    match crate::find_on_path("cloudflared") {
        Some(path) => Helper::OnPath { path: path.display().to_string() },
        None => Helper::None,
    }
}

/// Start the fetch and hand back the channel the window polls. Nothing is returned for "already fetching": the caller
/// holds the receiver and simply does not start a second one.
pub fn spawn(app_dir: PathBuf) -> Receiver<Progress> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let source = crate::install::official_source();
        let _ = sender.send(Progress::Reading { source: source.clone() });
        let bytes = match crate::source::read_reporting(&source, &mut |got, total| {
            let _ = sender.send(Progress::Got { got, total });
        }) {
            Ok(bytes) => bytes,
            Err(reason) => {
                let _ = sender.send(Progress::Failed(reason));
                return;
            }
        };
        let blake3 = proxtrace_tunnel::verify::hash(&bytes);
        let _ = sender.send(Progress::Read { bytes: bytes.len(), blake3: blake3.clone() });
        // The attempt is written down before the file is placed, exactly as the command does it, so the record says
        // what was about to happen even if placing it fails.
        let _ = crate::ledger(&app_dir, "helper.install.asked", &format!("{} from {}", blake3, source));
        let version = format!("downloaded {}", blake3.chars().take(12).collect::<String>());
        match crate::install::place(&bytes, &version, &app_dir, proxtrace_server::now_ms()) {
            Ok(installed) => {
                let _ = sender.send(Progress::Installed {
                    version: installed.version,
                    blake3: installed.blake3_hex,
                    bytes: installed.bytes,
                });
            }
            Err(reason) => {
                let _ = sender.send(Progress::Failed(reason));
            }
        }
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-fetch-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn with_nothing_installed_and_nothing_on_the_path_there_is_no_helper() {
        let dir = a_dir("none");
        // The test's own PATH is emptied, because a machine that happens to have cloudflared installed would
        // otherwise make this test about this machine.
        let before = std::env::var_os("PATH");
        std::env::set_var("PATH", "");
        let status = status(&dir);
        match before {
            Some(path) => std::env::set_var("PATH", path),
            None => std::env::remove_var("PATH"),
        }
        assert_eq!(status, Helper::None);
        assert!(!status.is_there());
    }

    #[test]
    fn a_file_this_app_placed_is_the_helper_and_it_says_which_version() {
        let dir = a_dir("installed");
        crate::install::place(b"pretend to be a tunnel helper", "2026.12.0", &dir, 1).unwrap();
        match status(&dir) {
            Helper::Installed { version, path } => {
                assert_eq!(version, "2026.12.0");
                assert!(path.contains("cloudflared"), "{}", path);
            }
            other => panic!("the helper was not seen: {:?}", other),
        }
    }

    #[test]
    fn the_source_is_cloudflares_own_release_for_this_platform() {
        // The window must not have its own idea of where the helper comes from.
        assert_eq!(crate::install::official_source(), super::super::install::official_source());
        assert!(crate::install::official_source().contains("cloudflare/cloudflared/releases"));
    }
}
