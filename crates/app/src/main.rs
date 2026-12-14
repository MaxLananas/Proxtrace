//! The app you run.
//!
//! Two ways in and no third. `proxtrace --workspace DIR` opens the one window: the screen, with the session on it,
//! the pairing code on it, and every key that changes anything on it. `proxtrace serve --workspace DIR` does the
//! same work and prints lines instead, for a machine with no terminal, a CI job, or a person who would rather read a
//! log than a panel.
//!
//! The loop, in the order it happens:
//!
//! 1. An agent asks to pair, naming a key and proving it holds the private half.
//! 2. The app makes a twelve character code and shows it. The code never appears in an HTTP response, so the agent
//!    cannot read it and a human has to hand it over.
//! 3. The human reads the code out, the agent sends it back, and only then is anything admitted.
//! 4. From that point the agent's signed calls reach the kernel, which is where the folder line, the policy, the
//!    audit log lives.
//!
//! Everything the app keeps lives in one folder outside any workspace, so an agent can never read the record of what
//! it did, and a workspace can be deleted without losing what makes the app work.

mod approval;
mod config;
mod conversation;
mod feed;
mod fetch;
mod guide;
mod handoff;
mod install;
mod keys;
mod live;
mod launch;
mod paths;
mod release;
mod removal;
mod report;
mod runner;
mod settings;
mod sink;
mod source;
mod toolbox;
mod toolbox_folder;
mod trust;
mod update;
mod upkeep;

use live::Live;
use proxtrace_core::audit::Chain;
use proxtrace_core::jail::Jail;
use proxtrace_core::kernel::Kernel;
use proxtrace_platform::ThisMachine;
use proxtrace_core::perm::ToolPerms;
use proxtrace_server::ask::{Answer, AskDesk};
use proxtrace_server::pairing::PairingRoom;
use proxtrace_server::{now_ms, Server};
use proxtrace_tunnel::{ProcessLauncher, Supervisor};
use paths::shown;
use settings::WorkspacePolicy;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use toolbox::ToolBox;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "\
proxtrace
    With no arguments and a terminal, show the folders this machine has opened, newest first, and one
    line for making a new one. enter opens the one under the cursor, n makes a folder, x takes one off
    the list without touching it, q quits. this is the way in for somebody who did not want to type.

proxtrace --workspace DIR [--helper PATH] [--port N] [--tool PATH ...]
proxtrace DIR
    Open one folder to one agent, and show the one window. A folder on its own is the same thing, which
    is what dragging a folder onto the program gives.

proxtrace delete DIR [--yes]
    Delete a folder this machine has opened, everything in it, and the rules kept for it. Without --yes it
    says what it would do and stops. There is no undo, and a folder too close to the root of the machine
    is refused even with --yes.

proxtrace serve --workspace DIR [--helper PATH] [--port N] [--tool PATH ...]
    The same session, printed as lines instead of drawn. For a machine with no terminal.
    --workspace DIR   the folder the agent may work inside. with no helper anywhere, serve asks once
                      before fetching Cloudflare's release for this platform
    --helper PATH     the tunnel helper to run in front of this machine, instead of the one this
                      app would find: the one it installed, or a cloudflared already on your path
    --port N          the loopback port to answer on, 0 to let the system choose
    --tool PATH       a tool to offer the agent, repeatable

proxtrace multi
    Open the guided Multi-agents interface (also available from the main folder picker).
    The complete Windows archive includes its runtime; no Python setup is required.

proxtrace multi --workspace DIR --state ABSOLUTE_PRIVATE_SQLITE --accept-private-state [--port N]
    Optional multi-agent terminal scheduler (Python 3.10+, cryptography, blake3). Separate pairing,
    permissions and /pxm1 protocol; folder-only read/create. No shared desktop/browser/commands.
    PROXTRACE_PYTHON chooses a local Python interpreter. See docs/MULTI-AGENTS.md.

proxtrace policy --workspace DIR [--allow CAP ...] [--deny CAP ...] [--ignore PATTERN ...] [--no-ignore PATTERN ...]
                 [--grant PATH[:read|write|readwrite] ...] [--no-grant PATH ...]
                 [--tool TOOL:auto|ask|deny ...] [--no-tool TOOL ...]
                 [--export FILE] [--import FILE]
    What that folder allows. read, write, delete and env are the capabilities this build enforces.
    --grant PATH[:read]  one path with its own read and write; a folder covers everything inside it. the most
                         specific grant wins, and where none covers a path the --allow rows decide.
    --tool TOOL:ask      what a tool does without being asked: auto runs it, ask waits for a person, deny refuses it
                         before anybody is bothered. reading runs and everything that changes a file asks.
    --no-tool TOOL       put one tool back to what this build does by default.

proxtrace settings [--privacy full|redacted] [--motion on|off] [--sound on|off] [--port N]
                   [--helper PATH] [--memory-mb N] [--total-mb N] [--cpu PERCENT]
                   [--processes N] [--seconds N] [--export FILE] [--import FILE]
    What this machine is set to. An export holds no secrets, so it is safe to share.
    --memory-mb N     the most one tool may use, 1024 by default
    --total-mb N      the most all of them together may use, 2048 by default, never below the first
    --cpu PERCENT     the share of the processor a tool may have, 50 by default
    --processes N     how many processes a session may have at once, 32 by default
    --seconds N       how long one call may take, 30 by default, whatever the tool asks for
    --sound on|off    whether an agent asking to pair may make a sound. on by default

proxtrace --version
    Say which version this file is. Worth having in a build that will not update itself.

proxtrace report [--note TEXT] [--output FILE] [--open]
    Write down what a maintainer would need, with no user name, machine name, folder name, file name,
    file contents, key or session id in it, and say where to send it. Nothing leaves this machine
    unless you send it. --open opens the issue page in your browser.

proxtrace register
    Put Proxtrace in settings, apps, installed apps, with an uninstall button. Windows only, and only
    when you ask for it: nothing is written into the system on first run.

proxtrace uninstall [--yes]
    Delete everything this program keeps — settings, the record, the helper, the pins,
    the approvals, the per-folder policies — and then the program itself. The folders you opened to
    agents are not touched and are not this program's to delete.

proxtrace key
    Say which keys this build carries, as fingerprints you can read out loud, and which one this machine last
    accepted an update from. An update signed by a different key is refused with both fingerprints named, because a
    key change is the one thing that can turn a newer version into somebody else's program.

proxtrace key trust FINGERPRINT --yes
    Accept a new release key on purpose, after checking it on the project's own channel. This is the only way a
    change of key is ever accepted, and it says so in the record.

proxtrace guide [--address URL] [--write] [--into DIR]
    The brief for the agent: what is signed, exactly — the seven-line canonical string, the headers, blake3 of the
    body, ed25519 — then every endpoint, what each refusal means, and why a change can sit there for two minutes.
    With --address it names the address it was printed for; with --write it leaves the same text in the folder as
    AGENTS.md. The working client is clients/proxtrace_agent.py in the release, which is this document as a program.

proxtrace forget [--workspace DIR]
    Drop the agent that was admitted, so the next one has to pair again. Admission is per folder, so without a
    folder every folder's remembered agent is dropped, and with one only that folder's.

proxtrace lend, proxtrace unlend, --lend
    Removed in 1.9.0. Lending is gone: there is no second folder, no name for one, and no flag for one. All three
    still answer, and all three refuse out loud rather than doing nothing quietly, because a person who typed one of
    them believes a folder was handed over. To work on another folder, open that folder as the workspace.

proxtrace tools
    Say which tools a session can call: the ones built into the program, and the programs in this app's tools
    folder with the state of each. The window shows the same list on its Tools tab, where a is approve, x is take
    the approval away, and r reads the folder again. A program is never started until a person approves that exact
    file by its hash, and a program that was rebuilt is a different file.

proxtrace tool PROGRAM [--trust]
    Approve one program as a tool, once, by the hash of its bytes. This is the boundary: a tool that
    has not been approved here does not start, is not offered to an agent, and cannot be called. A
    tool that is rebuilt or replaced is a different file, so it has to be approved again.

proxtrace tool PROGRAM --workspace DIR [--describe] [--call COMMAND [NAME=VALUE ...]] [--timeout MS]
    Run a tool by hand, the way the app runs it, inside the same limits. Useful for checking what
    a tool says about itself before an agent ever sees it. A call gets the deadline the tool's own
    manifest asks for, ten seconds if it says nothing, and never more than sixty.

proxtrace helper
    Say which tunnel helper is installed, if any. In the window, h fetches one: from the list of folders before a
    session, and on the settings tab during one. Without a helper nothing outside this machine can reach it, so the
    window says so and offers the key rather than leaving it to a command nobody knows about.

proxtrace helper add [--from PATH_OR_HTTP] [--pin FILE] [--expect BLAKE3] [--version NAME]
    Install a tunnel helper. With no flags it fetches Cloudflare's own release for this platform
    over https, prints the hash of what arrived, and puts it in place: the tunnel works from then
    on without a path on the command line. --expect makes the hash a condition instead of a note,
    and --pin makes it a signature. A pinned install needs a build that carries a key.

proxtrace helper pin --from PATH [--version V]
    Development builds only: make a pin for a file with the development key, so the install path
    can be walked before there is a release.

proxtrace update [--from PATH_OR_HTTP | --expect SHA256] [--check] [--yes]
    With no --from it asks github for this project's newest release, downloads the program from it,
    compares the file against the hash published beside it, and replaces this program after one
    question. --check stops before replacing. --expect names the hash yourself, for a release that
    publishes none.

proxtrace handoff --address URL [--local] [--tool NAME=SUMMARY ...]
    Print the note to paste to the agent.

Nothing runs before a human admits an agent.
";

fn main() {
    // Reached only once a program is running, which is the proof that the last update is worth keeping.
    if let Ok(current) = std::env::current_exe() {
        update::clean(&current);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(String::as_str);
    // Asking what this program is, and which version of it this is, are the two flags that are not a way into the
    // screen. The version matters more than usual here: a release build refuses to update itself, so the only way a
    // person can find out what they are running is if the program says so.
    match first {
        Some("--help") | Some("-h") => {
            println!("{}", USAGE);
            return;
        }
        Some("--version") | Some("-V") => {
            println!("proxtrace {}", VERSION);
            return;
        }
        _ => {}
    }
    let code = match first {
        // A flag first means the screen: `proxtrace --workspace DIR` is the way in for a person.
        Some(flag) if flag.starts_with('-') => finish(open_command(&args)),
        Some("open") => finish(open_command(&args[1..])),
        Some("serve") => finish(serve_command(&args[1..])),
        Some("multi") => finish(if args.len() == 1 { multi_ui_command(&[]) } else { multi_command(&args[1..]) }),
        Some("multi-ui") => finish(multi_ui_command(&args[1..])),
        Some("policy") => finish(policy_command(&args[1..])),
        Some("settings") => finish(settings_command(&args[1..])),
        Some("forget") => forget_command(&args[1..]),
        Some("delete") => finish(delete_command(&args[1..])),
        Some("report") => finish(report_command(&args[1..])),
        Some("register") => finish(register_command()),
        Some("uninstall") => finish(uninstall_command(&args[1..])),
        Some("tool") => finish(tool_command(&args[1..])),
        Some("tools") => finish(tools_command()),
        Some("key") => finish(key_command(&args[1..])),
        // 1.9.0 removed lending. Both names still answer, and both refuse out loud: a person who typed one of these
        // believes a folder was handed over, and silence would leave them believing it.
        Some("lend") | Some("unlend") => finish(Err(lending_is_gone())),
        Some("helper") => finish(helper_command(&args[1..])),
        Some("update") => finish(update_command(&args[1..])),
        Some("handoff") => finish(handoff_command(&args[1..])),
        Some("guide") => finish(guide_command(&args[1..])),
        Some("--help") | Some("-h") => {
            println!("{}", USAGE);
            0
        }
        // No arguments at all is what a double-click looks like. A console program that exits closes its window, so
        // the usage would be gone before it could be read: this is the difference between a flash and an answer.
        None => {
            // With a terminal there is a window to show, and the window is the way in: pick a folder, or make one.
            // With no terminal there is nowhere to draw, so the answer is the shortest command that opens a folder
            // and then the usage, and nothing is held open.
            use std::io::IsTerminal;
            if std::io::stdin().is_terminal() {
                launcher()
            } else {
                println!("proxtrace {}", VERSION);
                println!();
                println!("this program has to be told which folder to open to an agent. the shortest run is:");
                println!();
                println!("    proxtrace --workspace DIR");
                println!();
                println!("with a terminal it shows a window instead, and you pick the folder there.");
                println!();
                println!("{}", USAGE);
                0
            }
        }
        // A folder on the command line is a folder to open. Dragging one onto the program produces exactly this,
        // which makes the icon do the obvious thing without a second entry point.
        Some(folder) if Path::new(folder).is_dir() => {
            finish(open_command(&["--workspace".to_string(), folder.to_string()]))
        }
        Some(other) => {
            eprintln!("proxtrace does not know the command {}", other);
            eprintln!("{}", USAGE);
            2
        }
    };
    std::process::exit(code);
}

/// The window before the session: the folders this machine has opened, and one line for making a new one.
///
/// It comes back after a session ends rather than closing the program, because closing the window to change folder
/// would mean starting the exe again, which is the typing this screen exists to avoid.
fn launcher() -> i32 {
    let dir = match paths::app_dir() {
        Ok(dir) => dir,
        Err(reason) => {
            eprintln!("{}", reason);
            return 1;
        }
    };
    loop {
        let mut picking = launch::Launcher::new(&dir);
        if let Err(error) = proxtrace_screen::run_panel(&mut picking, live::tick_period()) {
            eprintln!("{}: {}", error.code, error.message);
            return 1;
        }
        match picking.choice() {
            Some(launch::Choice::Multi) => {
                if let Err(reason) = multi_ui_command(&[]) {
                    eprintln!("{}", reason);
                    println!("Appuyez sur Entree pour revenir a Proxtrace.");
                    let _ = std::io::stdin().read_line(&mut String::new());
                }
            }
            Some(launch::Choice::Open(folder)) => {
                let args = vec!["--workspace".to_string(), folder.display().to_string()];
                // A folder that fails to open is a sentence and another turn of the list, not the end of the program.
                if let Err(reason) = open_command(&args) {
                    eprintln!("{}", reason);
                    println!();
                    println!("press enter to go back to the list of folders.");
                    let mut line = String::new();
                    let _ = std::io::stdin().read_line(&mut line);
                }
            }
            _ => return 0,
        }
    }
}

/// Optional bundled control plane; no interpreter installation in the complete Windows archive.
fn multi_ui_command(args: &[String]) -> Result<(), String> {
    if !args.is_empty() && args != ["--self-test"] {
        return Err("Multi-agents s'ouvre depuis l'ecran principal, sans parametres techniques.".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let parent = exe.parent().unwrap_or(Path::new("."));
    let bundled = parent.join("multi-agent").join("proxtrace-multi.exe");
    let dir = paths::app_dir()?;
    paths::ensure(&dir)?;
    let settings = settings::load_settings(&dir).unwrap_or_default();
    let helper = settings.helper.or_else(|| match fetch::status(&dir) {
        fetch::Helper::Installed { path, .. } | fetch::Helper::OnPath { path } => Some(path),
        fetch::Helper::None => None,
    });
    let mut command = if bundled.is_file() {
        std::process::Command::new(bundled)
    } else if let Some(python) = std::env::var_os("PROXTRACE_PYTHON") {
        let mut command = std::process::Command::new(python);
        let script = parent.join("proxtrace_multi_ui.py");
        command.arg(if script.is_file() { script } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/proxtrace_multi_ui.py")
        });
        command
    } else {
        return Err("Le composant Multi-agents manque. Telechargez et extrayez l'archive Windows complete de cette version (pas le fichier proxtrace.exe seul), puis relancez Proxtrace. Aucun Python a installer avec cette archive.".into());
    };
    command.args(args).arg("--app-dir").arg(dir).arg("--proxtrace-exe").arg(&exe);
    if let Some(helper) = helper { command.arg("--helper").arg(helper); }
    let status = command.status().map_err(|e| format!("Impossible d'ouvrir Multi-agents : {e}. Reextrayez l'archive complete sans desactiver vos protections."))?;
    if status.success() { Ok(()) } else { Err(format!("Multi-agents s'est ferme ({status}). Vos missions enregistrees restent sur ce PC.")) }
}

/// The optional scheduler has its own authority domain; never lends the legacy host lease.
fn multi_command(args: &[String]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundled = exe.parent().unwrap_or(Path::new(".")).join("proxtrace_multi.py");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/proxtrace_multi.py");
    let script = if bundled.is_file() { bundled } else { source };
    if !script.is_file() {
        return Err("multi-agent scheduler source missing; use the full archive or source checkout (docs/MULTI-AGENTS.md)".into());
    }
    // A local interpreter selected by the human, never a remote request or a shell command string.
    let python = std::env::var_os("PROXTRACE_PYTHON").unwrap_or_else(|| "python".into());
    let status = std::process::Command::new(python).arg(script).args(args).status()
        .map_err(|e| format!("Python 3.10+ and multi-agent dependencies required: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("multi-agent scheduler exited {status}")) }
}

fn finish(outcome: Result<(), String>) -> i32 {
    // O-12: a configuration file that had to be converted is said once, on the line a person reads. The session paths
    // drain this list themselves (into the record, before anything is served), so this is the command line's share —
    // `proxtrace settings` after an upgrade says what it did to the file rather than changing it in silence.
    for said in config::take_conversions() {
        println!("config: {}", said);
    }
    match outcome {
        Ok(()) => 0,
        Err(reason) => {
            eprintln!("{}", reason);
            1
        }
    }
}

fn forget_command(args: &[String]) -> i32 {
    let mut workspace = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workspace" => {
                workspace = args.get(index + 1).cloned();
                index += 2;
            }
            other => {
                eprintln!("{} is not a flag this command takes", other);
                return 1;
            }
        }
    }
    let dir = match paths::app_dir() {
        Ok(d) => d,
        Err(reason) => {
            eprintln!("{}", reason);
            return 1;
        }
    };
    match paths::forget_paired(&dir, workspace.as_deref()) {
        Ok(forgotten) => {
            if forgotten == 0 {
                println!("nothing was remembered, so nothing was forgotten.");
            } else {
                println!("forgotten. the next agent has to pair from the beginning.");
            }
            0
        }
        Err(reason) => {
            eprintln!("{}", reason);
            1
        }
    }
}

/// Delete a folder and everything in it, and this machine's memory of it.
///
/// The guard is a word rather than a flag, because a flag beside a path is one keystroke from a deletion nobody meant:
/// `--yes` is accepted for a script that has already decided, and without either the command says what it would do and
/// stops. There is no undo anywhere in this program, and the audit log is about writes an agent made rather than a person
/// choosing to end a folder.
fn delete_command(args: &[String]) -> Result<(), String> {
    let mut workspace = None;
    let mut yes = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workspace" => {
                workspace = args.get(index + 1).cloned();
                index += 2;
            }
            "--yes" => {
                yes = Some(true);
                index += 1;
            }
            other if other.starts_with('-') => return Err(format!("{} is not a flag this command takes", other)),
            other => {
                workspace = Some(other.to_string());
                index += 1;
            }
        }
    }
    let workspace = workspace.ok_or("delete needs a folder: proxtrace delete DIR")?;
    let root = std::fs::canonicalize(&workspace).map_err(|e| format!("{} cannot be opened: {}", workspace, e))?;
    if !root.is_dir() {
        return Err(format!("{} is not a folder", workspace));
    }
    // A folder that is somebody's home, or a drive root, is refused before the guard: a word typed on autopilot should
    // not be able to take a whole disk.
    let depth = root.components().count();
    if depth <= 2 {
        return Err(format!(
            "{} is too close to the root of this machine. this command deletes folders, not machines.",
            root.display()
        ));
    }
    if yes.is_none() {
        println!("this would delete {} and everything in it.", shown(&root));
        println!("that cannot be taken back. run it again with --yes, or delete the folder yourself.");
        return Ok(());
    }
    let files = count_files(&root);
    std::fs::remove_dir_all(&root).map_err(|e| format!("nothing was deleted: {}", e))?;
    let dir = paths::app_dir()?;
    let root_text = shown(&root);
    match settings::forget_policy(&dir, &root_text) {
        Ok(()) => println!("deleted: {} ({} files), and the rules kept for it", root_text, files),
        Err(reason) => println!("deleted: {} ({} files). the rules could not be removed: {}", root_text, files, reason),
    }
    println!("if it was on the list this machine opens, it is gone from that too the next time the list is read.");
    Ok(())
}

fn count_files(root: &Path) -> usize {
    let mut total = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else { continue };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(entry.path()),
                Ok(_) => total += 1,
                Err(_) => {}
            }
        }
    }
    total
}

struct Options {
    workspace: String,
    helper: Option<String>,
    port: Option<u16>,
    tools: Vec<String>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut workspace = None;
    let mut helper = None;
    let mut port = None;
    let mut tools = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = args.get(index + 1).cloned();
        match (flag, value) {
            ("--workspace", Some(v)) => workspace = Some(v),
            ("--helper", Some(v)) => helper = Some(v),
            ("--port", Some(v)) => {
                port = Some(v.parse::<u16>().map_err(|_| format!("{} is not a port number", v))?)
            }
            ("--tool", Some(v)) => tools.push(v),
            (other, _) => return Err(format!("{} is not a flag this command takes", other)),
        }
        index += 2;
    }
    Ok(Options {
        workspace: workspace.ok_or("--workspace is required, because nothing opens without a folder")?,
        helper,
        port,
        tools,
    })
}

/// Everything a session needs, built once and used by both ways of watching it.
struct Built {
    live: Live,
    /// What the printed mode says before anything happens.
    lines: Vec<String>,
}

fn build(options: &Options, may_ask: bool) -> Result<Built, String> {
    let root = std::fs::canonicalize(&options.workspace)
        .map_err(|e| format!("{} cannot be opened: {}", options.workspace, e))?;
    if !root.is_dir() {
        return Err(format!("{} is not a folder", options.workspace));
    }
    let root_text = shown(&root);

    let dir = paths::app_dir()?;
    paths::ensure(&dir)?;
    let first_run = !settings::exists(&dir);
    // Before anything else, make sure windows can get rid of this program. A portable zip registers nothing, so
    // without this the answer to "how do I uninstall it" is "find the folder yourself" — and an entry left by an older
    // version points at a file that may not be there any more.
    let registration_note = match std::env::current_exe() {
        Ok(exe) => removal::ensure_registered(&exe, VERSION),
        Err(_) => None,
    };
    let settings = settings::load_settings(&dir)?;
    let policy = match settings::load_policy(&dir, &root_text)? {
        Some(policy) => policy,
        None => {
            let policy = WorkspacePolicy::first_session();
            settings::save_policy(&dir, &root_text, &policy)?;
            policy
        }
    };

    // O-12: a configuration file that was converted from json is said once. Kept until the record exists, because the
    // line belongs in both places and the record is built a few lines below.
    let converted = config::take_conversions();

    // A session id is derived from this run rather than reused, so a recorded signature from yesterday cannot be
    // replayed into today's session even if its timestamp were still inside the window.
    let mut boot_nonce = [0u8; 32];
    proxtrace_core::rng::Rng::fill(&proxtrace_core::rng::OsRng, &mut boot_nonce);
    let hostname = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "unknown".to_string());
    let session_id = proxtrace_core::ids::session_id(&boot_nonce, &hostname, now_ms() / 1000);

    // Every run starts unpaired, and that is the whole of it. A folder used to keep its admission in a file, so
    // reopening yesterday's workspace meant nobody was asked again — and the only way back was the F key, which is a
    // key a person has to already know about to look for. Starting empty puts every session in front of the person who
    // owns the machine: the code on the screen, once, and then the work. The cost is one paste per run.
    let room = PairingRoom::new();
    // What the note to the next agent can say about last time. The name is a memory, not a permission.
    let last_agent = paths::load_last_agent(&dir, &root_text);

    // One session record per folder. Two folders writing into one file interleaved two chains, and a chain that
    // verifies is the whole value of the record.
    let audit_path = paths::session_dir(&dir, &root_text).join("session.jsonl");
    let file = sink::FileSink::open(&paths::session_dir(&dir, &root_text));
    let chain = Chain::new(Box::new(file));
    let chain = match settings.privacy {
        settings::Privacy::Redacted => chain.redacting(sink::redact),
        settings::Privacy::Full => chain,
    };
    // The folder's own ignore file is read here, into the jail, and merged with the person's list rather than used
    // instead of it: the file can add hiding, never remove it.
    // The folder's own policy is the whole of it: there is no ignore file inside the workspace any more, because the
    // agent can write there and a list the agent can edit is not a list.
    let ignoring = policy.ignore.clone();
    let mut kernel = Kernel::new(
        Jail::new(&root_text, cfg!(windows)).with_ignores(ignoring.clone()),
        policy.to_kernel(),
        chain,
        Box::new(ThisMachine),
        500,
    );
    // The same sentence, in the record, before anything is served: a session should not be able to begin without the
    // record saying which files it was configured from.
    for said in &converted {
        let _ = kernel.note(now_ms(), "config.migrated", said);
    }

    // Tools come up before the server does, so an agent never sees a manifest for something that cannot run. And
    // they come up only if a person has approved that exact file: the command line says which tool is wanted, the
    // approval list says which ones are allowed to exist.
    let mut lines = Vec::new();
    let approved = approval::load(&dir)?;
    let mut permitted = Vec::new();
    let mut unapproved = Vec::new();
    // Programs in the app's own tools folder that a person approved are started too, with no flag anywhere. That is
    // what makes a session opened by double-clicking have tools: the folder is the list, and the approval list
    // decides which of them run.
    let mut wanted: Vec<String> = options.tools.clone();
    for program in toolbox_folder::programs_to_start(&dir) {
        if !wanted.contains(&program) {
            lines.push(format!("tool: {} (from the tools folder)", program));
            wanted.push(program);
        }
    }
    for program in &wanted {
        let bytes = match std::fs::read(program) {
            Ok(bytes) => bytes,
            Err(e) => {
                lines.push(format!("tool: {} cannot be read: {}", program, e));
                continue;
            }
        };
        let digest = proxtrace_tunnel::verify::hash(&bytes);
        if approval::is_approved(&approved, None, program, &digest) {
            permitted.push(program.clone());
        } else {
            lines.push(format!(
                "tool: {} has not been approved on this machine, so it was not started. run proxtrace tool {} --trust to allow that exact file.",
                program, program
            ));
            unapproved.push(program.clone());
        }
    }
    let (toolbox, problems) = ToolBox::start(&permitted, &root, settings.limits.to_job_limits());
    for problem in problems {
        lines.push(format!("tool: {}", problem));
    }
    // The list of tools, kept as manifests rather than as two strings: the permission list needs to know whether a
    // tool reads or writes to give it a sensible default, and the window shows the summary beside the name.
    let started_tools: Vec<proxtrace_core::tool::Manifest> = {
        use proxtrace_server::tools::ToolHost;
        toolbox.list()
    };
    let tool_summaries: Vec<(String, String)> = started_tools
        .iter()
        .map(|manifest| (manifest.name.clone(), manifest.summary.clone()))
        .collect();

    let (notices, inbox) = std::sync::mpsc::channel();
    let kernel = Arc::new(Mutex::new(kernel));

    // The permission list and the place asks wait. Both are shared with the window, because the person answering
    // questions is the same person looking at the screen, and a copy would mean a change made on the Policy tab took
    // effect only after a restart.
    let perms = Arc::new(Mutex::new(ToolPerms::from_map(&policy.tools)));
    // Every tool this session actually has gets a row of its own on the Policy tab. Before 2.1.0 there was one row for
    // all of them and a person could not let `find` run unasked while `pwsh` still asked. The default follows the same
    // rule the built-ins use: a tool that only reads starts silent, a tool that writes starts by asking.
    {
        let mut held = perms.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for manifest in &started_tools {
            let default = match manifest.access {
                proxtrace_core::tool::Access::Read => proxtrace_core::perm::Mode::Auto,
                proxtrace_core::tool::Access::Write => proxtrace_core::perm::Mode::Ask,
            };
            held.register(&manifest.name, &manifest.summary, default);
        }
    }
    let desk = AskDesk::attended();
    // Whether a correct code is enough. Shared with the window, where the person changes it, and with the server,
    // which asks the question when it is not.
    let admission = Arc::new(Mutex::new(settings.pairing));
    let server = Arc::new(Mutex::new(
        Server::new_shared(kernel.clone(), room, &session_id, notices, Box::new(toolbox))
            .answering_to(desk.clone(), perms.clone())
            .admitting(admission.clone()),
    ));

    let port = options.port.or(Some(settings.port)).unwrap_or(0);
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("could not answer on a local port: {}", e))?;
    let port = listener.local_addr().map_err(|e| format!("{}", e))?.port();
    let local = format!("http://127.0.0.1:{}", port);

    lines.push(format!("workspace: {}", root_text));
    lines.push(format!("session: {}", session_id));
    lines.push(format!("listening: {}", local));
    lines.push(format!("audit: {}", paths::session_dir(&dir, &root_text).display()));
    lines.push(format!("privacy: {}", settings.privacy.as_str()));
    if tool_summaries.is_empty() {
        lines.push("tools: none, so the agent can only read and write files".to_string());
    } else {
        let named: Vec<String> =
            tool_summaries.iter().map(|(name, summary)| format!("{} ({})", name, summary)).collect();
        lines.push(format!("tools: {}", named.join(", ")));
    }
    match &last_agent {
        // `pairing:` and not `paired:`, because nothing is paired: the line a person greps for should not be a word
        // that says somebody is already in.
        Some(name) => lines.push(format!(
            "pairing: unpaired, as every run starts; {} was here last time and has to ask again",
            name
        )),
        None => lines.push("pairing: waiting for an agent to ask".to_string()),
    }

    // Where the helper comes from, in the order a person would look: the path they typed, the one they saved, the one
    // this app installed, and finally whatever is already on their path. Only when all four come up empty does the app
    // offer to fetch one, and only in the printed mode where a question can be asked.
    let mut chosen: Option<(String, &'static str)> = match options.helper.clone() {
        Some(named) => Some((named, "named by hand, so it was not checked against a pin")),
        None => match settings.helper.clone() {
            Some(saved) => Some((saved, "remembered from settings")),
            None if install::dest(&dir).exists() => {
                Some((install::dest(&dir).to_string_lossy().to_string(), "installed by this app"))
            }
            None => {
                find_on_path("cloudflared").map(|found| {
                    (found.to_string_lossy().to_string(), "found on your path, so this app did not install it")
                })
            }
        },
    };

    if chosen.is_none() && may_ask {
        if let Some(fetched) = offer_to_fetch(&dir) {
            chosen = Some((install::dest(&dir).to_string_lossy().to_string(), "installed just now"));
            lines.push(format!("tunnel: fetched and installed {} ({} bytes)", fetched.version, fetched.bytes));
        }
    }

    let mut supervisor = match chosen {
        Some((helper, provenance)) => {
            if options.helper.is_some() {
                lines.push(format!("helper: {} {}", helper, provenance));
            } else {
                lines.push(format!("helper: {} ({})", helper, provenance));
            }
            // The helper is a child like any other, and gets the same ceiling: it is a network program, not a licence
            // to spend the machine.
            let launcher = ProcessLauncher::new(helper)
                .with_args(["tunnel", "--url", &local])
                .with_limits(settings.limits.to_job_limits());
            let mut supervisor = Supervisor::new(launcher);
            if let Err(reason) = supervisor.start(now_ms()) {
                lines.push(format!("tunnel: {}", reason));
            }
            Some(supervisor)
        }
        None => {
            lines.push(
                "tunnel: none, this machine is only reachable from itself. proxtrace helper add fetches one."
                    .to_string(),
            );
            None
        }
    };

    let agent_name = server
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .room()
        .paired()
        .map(|paired| paired.name.clone());
    // Read before the policy is moved into the session: a migration note is for the person, and the policy itself is
    // the kernel's.
    let notice = policy.notice.clone();
    let mut live = Live::new(
        server.clone(),
        inbox,
        supervisor.take(),
        dir.clone(),
        root_text.clone(),
        session_id.clone(),
        settings,
        policy,
        tool_summaries,
        audit_path,
        local,
        now_ms(),
        desk,
        perms,
        kernel.clone(),
        agent_name,
        admission,
    );
    live.apply_policy();
    // Once, in the background, and only in a build a person runs: the answer is a line and a key, never a download.
    if let Some(note) = registration_note {
        live.say(&note);
    }
    if let Some(note) = notice {
        live.say(&note);
    }
    if let Some(program) = unapproved.first() {
        live.say(&format!(
            "{} is not approved, so no tool is offered to the agent. proxtrace tool {} --trust allows that exact file.",
            program, program
        ));
    }

    // The listener is handed to a thread here, so both modes start serving before anything is drawn or printed.
    {
        let server = server.clone();
        std::thread::spawn(move || {
            if let Err(reason) = proxtrace_server::serve_shared(listener, server) {
                eprintln!("the local server stopped: {}", reason);
            }
        });
    }

    if first_run {
        for line in live::first_run_lines(&root_text) {
            lines.push(line);
        }
    }

    Ok(Built { live, lines })
}

/// What a line typed at the printed mode means. Every key also accepts its word, because somebody reading a prompt at
/// two in the morning should not have to guess whether it is `y` or `yes`.
fn answer_from(typed: &str) -> Answer {
    let typed = typed.trim();
    let lower = typed.to_ascii_lowercase();
    match lower.as_str() {
        "" | "y" | "yes" | "a" | "accept" | "allow" => Answer::Accept,
        "n" | "no" | "d" | "deny" | "refuse" => Answer::Deny,
        _ => {
            let note = typed
                .strip_prefix("n ")
                .or_else(|| typed.strip_prefix("no "))
                .or_else(|| typed.strip_prefix("d "))
                .or_else(|| typed.strip_prefix("deny "))
                .or_else(|| typed.strip_prefix("because "))
                .unwrap_or(typed)
                .trim()
                .to_string();
            // A sentence typed at the prompt is a refusal with that sentence: the prompt only exists because there is
            // a question, so there is nothing else a sentence could mean.
            Answer::DenyNote(note)
        }
    }
}

/// The printed mode: the same session, one line per fact.
fn serve_command(args: &[String]) -> Result<(), String> {
    let options = parse(args)?;
    let mut built = build(&options, true)?;
    for line in built.lines.drain(..) {
        println!("{}", line);
    }
    let _ = std::io::stdout().flush();

    built.live.print_handoff_if_idle();
    for line in built.live.take_output() {
        println!("{}", line);
    }
    let _ = std::io::stdout().flush();

    loop {
        std::thread::sleep(live::tick_period());
        built.live.pump();
        for line in built.live.take_output() {
            println!("{}", line);
        }
        // A request that is waiting for a person, in the printed mode. One line, then a line of input: `y` lets it
        // run, `n` refuses it, and `n <why>` refuses it with a sentence the agent will read. Reading nothing is a
        // refusal rather than a yes, because a script with no terminal is exactly the case this must not get wrong.
        if let Some(ask) = built.live.desk.head() {
            println!("ask: {}   [y] let it run  [n] refuse  [n <why>] refuse with a note", ask.line());
            if let Some(detail) = ask.detail_line() {
                println!("     {}", detail);
            }
            let _ = std::io::stdout().flush();
            let mut typed = String::new();
            let read = std::io::stdin().read_line(&mut typed).unwrap_or(0);
            let answer = if read == 0 {
                Answer::DenyNote("nobody was reading the terminal, so this was refused".to_string())
            } else {
                answer_from(&typed)
            };
            built.live.answer_ask(answer);
        }
        for line in built.live.take_output() {
            println!("{}", line);
        }
        let _ = std::io::stdout().flush();
        if built.live.done {
            return Ok(());
        }
    }
}

/// The one window.
fn open_command(args: &[String]) -> Result<(), String> {
    let options = parse(args)?;
    // The screen owns the terminal, so it never asks a question before the first frame: an unanswered prompt on a
    // window that has not been drawn is a program that looks hung.
    let mut built = build(&options, false)?;
    // The screen owns the terminal, so anything worth saying before the first frame is said through it.
    if let Some(first) = built.lines.first() {
        let _ = first;
    }
    let outcome = proxtrace_screen::run_panel(
        &mut conversation::Conversation::new(&mut built.live), live::tick_period());
    // Whatever happened, the tunnel goes with the window. A session nobody is watching is a session nobody is
    // guarding, and the whole promise of this app is that it stops when you close it.
    built.live.stop();
    match outcome {
        Ok(()) => {
            // A folder joins the list when it has actually been shown, not when it was asked for: a folder that
            // failed to open is not one to put in front of somebody next time. Every session feeds the same list, so
            // a folder opened by typing it also turns up in the window.
            if let Ok(dir) = paths::app_dir() {
                let _ = launch::remember(&dir, Path::new(&built.live.workspace), now_ms());
            }
            println!("session closed. the tunnel is stopped and the agent is alone.");
            Ok(())
        }
        Err(error) => Err(format!("{}: {}", error.code, error.message)),
    }
}

/// Where a program is, if it is anywhere on this machine's path. Used for one thing: a person who already has
/// `cloudflared` should not be made to download a second copy of it.
pub(crate) fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{}.exe", name), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    for folder in std::env::split_paths(&path) {
        for candidate in &names {
            let full = folder.join(candidate);
            // Executable rather than merely present: a folder with a file of that name in it is not a program.
            if full.is_file() && is_executable(&full) {
                return Some(full);
            }
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> bool {
    true
}

/// Ask once, before anything is downloaded, whether to fetch a tunnel helper. Nothing is fetched without a yes, and
/// nothing is asked when there is nobody to answer: a program that downloads fifty megabytes when started by a
/// scheduler has done something nobody agreed to.
fn offer_to_fetch(dir: &Path) -> Option<install::Installed> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return None;
    }
    print!(
        "tunnel: no helper is installed and there is no cloudflared on your path. fetch Cloudflare's release for this platform now? it is about 55 MB. y or n: "
    );
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let yes = match std::io::stdin().read_line(&mut answer) {
        Ok(0) => false,
        Ok(_) => matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"),
        Err(_) => false,
    };
    if !yes {
        println!("tunnel: left alone. proxtrace helper add fetches one whenever you want it.");
        return None;
    }
    match download_and_install(dir, &install::official_source(), None, None) {
        Ok(installed) => {
            if let Err(reason) = finish_install(dir, &installed) {
                println!("record: the install is done and the record of it failed: {}", reason);
            }
            Some(installed)
        }
        Err(reason) => {
            println!("tunnel: {}", reason);
            println!("tunnel: this machine is only reachable from itself until a helper is there.");
            None
        }
    }
}

/// Fetch a helper from `source`, check it against `expect` when one is named, put it in place and record it.
///
/// This is the road both the offered fetch and `helper add` take. It prints what it did as it goes, because a fifty
/// megabyte download with no output looks like a hang, and it writes the attempt to the record before the file is put
/// anywhere.
fn download_and_install(
    dir: &Path,
    source: &str,
    expect: Option<&str>,
    version: Option<String>,
) -> Result<install::Installed, String> {
    println!("source: {}", source);
    let bytes = source::read(source)?;
    let digest = proxtrace_tunnel::verify::hash(&bytes);
    println!("read: {} bytes from {}", bytes.len(), source);
    println!("blake3: {}", digest);
    ledger(dir, "helper.install.asked", &format!("{} from {}", digest, source))?;

    match expect {
        Some(expected) if expected != digest => {
            return Err(format!(
                "this is not the file you asked for. the download hashes to {}, and you named {}. nothing was installed.",
                digest, expected
            ))
        }
        Some(_) => println!("checked: the download hashes to what you named, so it is the file you meant."),
        None => println!(
            "note: this proves where the file came from and not who built it. the hash above is recorded beside it and in the app's record, so it can be compared against anything Cloudflare publishes. pass --expect to require a hash, or --pin to require a signature."
        ),
    }

    let name = version.unwrap_or_else(|| format!("downloaded {}", digest.chars().take(12).collect::<String>()));
    install::place(&bytes, &name, dir, now_ms())
}

/// Write down what a maintainer would need, and say where to send it.
fn report_command(args: &[String]) -> Result<(), String> {
    let mut note = String::new();
    let mut output = None;
    let mut open = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--note" => {
                note = args.get(index + 1).cloned().ok_or("--note needs the words you want in the report")?;
                index += 2;
            }
            "--output" => {
                output = args.get(index + 1).cloned();
                index += 2;
            }
            "--open" => {
                open = true;
                index += 1;
            }
            other => return Err(format!("{} is not a flag this command takes", other)),
        }
    }
    let dir = std::env::current_dir().map_err(|e| format!("there is no folder to write into: {}", e))?;
    let path = match output {
        Some(given) => PathBuf::from(given),
        None => report::default_path(&dir, now_ms()),
    };
    let text = report::build(&paths::app_dir()?, &note);
    std::fs::write(&path, text).map_err(|e| format!("{} could not be written: {}", path.display(), e))?;
    println!("report: {}", path.display());
    println!("{}", report::PROMISE);
    println!("send it here: {}", report::ISSUES);
    if open {
        open_in_browser(report::ISSUES);
    } else {
        println!("--open opens that page in your browser. nothing has been sent.");
    }
    Ok(())
}

/// Hand a URL to whatever this platform uses for one. Failure is not an error: the address is printed either way, and
/// a person can click it.
fn open_in_browser(url: &str) {
    #[cfg(windows)]
    let opened = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let opened = std::process::Command::new("xdg-open").arg(url).spawn();
    if opened.is_err() {
        println!("the browser could not be opened from here, so the address is above.");
    }
}

/// What a session can call, on the command line, for anybody who would rather read it than press a tab.
fn tools_command() -> Result<(), String> {
    let dir = paths::app_dir()?;
    let workspace = std::env::current_dir().map_err(|e| format!("there is no folder to look from: {}", e))?;
    println!("built in:");
    for tool in proxtrace_core::caps::BUILTIN {
        let caps: Vec<&str> = tool.caps.iter().map(|cap| cap.as_str()).collect();
        println!("  {:<12} {:<10} {}", tool.name, caps.join(","), tool.summary);
    }
    println!();
    println!("in {}:", toolbox_folder::folder(&dir).display());
    let limits = settings::load_settings(&dir).map(|settings| settings.limits).unwrap_or_default();
    let found = toolbox_folder::scan(&dir, &workspace, true, limits.to_job_limits());
    if found.is_empty() {
        println!("  nothing. a program put in that folder is listed here and is not started until it is approved.");
        println!("  in the window, the Tools tab does this with a for approve and x for take it away.");
    }
    for each in found {
        let state = match each.state {
            toolbox_folder::State::Ready => "ready",
            toolbox_folder::State::NeedsApproval => "needs approval",
            toolbox_folder::State::Changed => "changed since approval",
            toolbox_folder::State::Gone => "gone from the folder",
            toolbox_folder::State::NotATool => "not a tool",
        };
        println!("  {:<12} {:<22} {}", each.name, state, each.path);
        if !each.summary.is_empty() {
            println!("  {:<12} {:<22} {}", "", "", each.summary);
        }
        // O-10 item 5. The hash used to be written down in exactly one place: the detail that opened under a tool row
        // when somebody pressed Enter. That row no longer opens — the tab is a list of decisions, not a document — and
        // a hash is something a person compares against a downloads page rather than something they read in a window.
        // So the whole detail is printed here, in full, where it can be copied out, and the Tools tab says where it
        // went. The labels are the ones the window used, so a person who read them there finds them here.
        for (label, value) in toolbox_folder::detail(&each) {
            for (at, line) in value.split('\n').enumerate() {
                println!("  {:<12} {:<22} {}: {}", "", "", if at == 0 { label.as_str() } else { "" }, line);
            }
        }
    }
    Ok(())
}

/// Put this program in the list windows uninstalls from, when asked to.
fn register_command() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("this program cannot find itself: {}", e))?;
    removal::register(&exe, VERSION)
}

/// Take everything back off: the app's own folder, the list entry, and the program.
fn uninstall_command(args: &[String]) -> Result<(), String> {
    let mut say_yes = false;
    for argument in args {
        match argument.as_str() {
            "--yes" => say_yes = true,
            other => return Err(format!("{} is not a flag this command takes", other)),
        }
    }
    let dir = paths::app_dir()?;
    let exe = std::env::current_exe().map_err(|e| format!("this program cannot find itself: {}", e))?;

    println!("this will delete:");
    let mut total = 0;
    for (name, size) in removal::will_delete(&dir, &exe) {
        total += size;
        println!("  {}  ({} bytes)", name, size);
    }
    println!("  {} in all", total);
    println!();
    println!("the folders you opened to agents are not in that list. they are yours, and this program only ever held a path to them.");

    if !say_yes {
        print!("delete all of it? y or n: ");
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let yes = match std::io::stdin().read_line(&mut answer) {
            Ok(0) => false,
            Ok(_) => matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"),
            Err(_) => false,
        };
        if !yes {
            println!("left alone. nothing was deleted.");
            return Ok(());
        }
    }

    if removal::unregister() {
        println!("removed: the entry in installed apps");
    }
    match removal::remove(&dir, &exe) {
        Ok(aside) => {
            if cfg!(windows) {
                println!("deleted: everything in {}. the program itself goes in a moment.", dir.display());
                println!("left on disk until then: {}", aside.display());
            } else {
                println!("deleted: everything in {}, and the program itself", dir.display());
            }
            Ok(())
        }
        Err(reason) => Err(reason),
    }
}

/// This machine's limits, or the defaults if the settings file cannot be read. A command that is about to start a
/// program still gets a ceiling even when the file that remembers it is missing.
fn limits_here() -> settings::Limits {
    paths::app_dir()
        .ok()
        .and_then(|dir| settings::load_settings(&dir).ok())
        .map(|settings| settings.limits)
        .unwrap_or_default()
}

/// Which keys this build carries, and which one this machine last accepted an update from.
///
/// `key trust` is the whole of key continuity from the person's side: nothing else accepts a change, and an update
/// signed by an unfamiliar key is refused rather than offered. The command exists because there has to be a way
/// through, and it should be one deliberate act with a fingerprint typed into it.
fn key_command(args: &[String]) -> Result<(), String> {
    let dir = paths::app_dir()?;
    let seen = keys::load(&dir);
    let mut index = 0;
    let mut trust = None;
    let mut say_yes = false;
    while index < args.len() {
        match args[index].as_str() {
            "trust" => {
                trust = args.get(index + 1).cloned();
                index += 2;
            }
            "--yes" => {
                say_yes = true;
                index += 1;
            }
            other => return Err(format!("{} is not a flag this command takes", other)),
        }
    }

    let release = trust::release_key().map(|key| keys::fingerprint(&key));
    let root = trust::root_key().map(|key| keys::fingerprint(&key));
    println!("release key: {}", release.clone().unwrap_or_else(|| "none in this build".to_string()));
    println!(
        "root key:    {}",
        root.unwrap_or_else(|| "none in this build, so a key change is accepted by hand only".to_string())
    );
    println!(
        "this machine last accepted: {}",
        seen.fingerprint.clone().unwrap_or_else(|| "nothing yet".to_string())
    );
    if seen.history.len() > 1 {
        println!("keys this machine has accepted: {}", seen.history.join(", "));
    }

    let Some(wanted) = trust else {
        println!("{}", trust::note());
        return Ok(());
    };
    let wanted = tidy_fingerprint(&wanted);
    if !is_fingerprint(&wanted) {
        return Err(format!("{} is not a fingerprint. they look like 4F2C 9AB1", wanted));
    }
    if seen.fingerprint.as_deref() == Some(wanted.as_str()) {
        println!("{} is already the key this machine accepts. nothing changed.", wanted);
        return Ok(());
    }
    if !say_yes {
        println!(
            "this would make {} the key this machine accepts for updates, in place of {}.",
            wanted,
            seen.fingerprint.clone().unwrap_or_else(|| "nothing".to_string())
        );
        println!("only do that if you checked it on the project's own channel. add --yes to do it.");
        return Ok(());
    }
    keys::remember(&dir, &wanted)?;
    let line = format!(
        "{} accepted by hand, replacing {}",
        wanted,
        seen.fingerprint.clone().unwrap_or_else(|| "nothing".to_string())
    );
    println!("{}", line);
    match ledger(&dir, "update.key.trusted", &line) {
        Ok(()) => println!("the record says so."),
        Err(reason) => println!("the record of it failed: {}", reason),
    }
    Ok(())
}

/// One copy, in `keys`, because the window accepts a fingerprint too and two copies would be two chances to disagree.
use keys::{is_fingerprint, tidy as tidy_fingerprint};

/// Which of the keys this build carries signed a pin. A pin is about a helper, so it is checked against the helper
/// statement and not the update one: the two domains exist precisely so that neither can be read as the other.
fn key_that_signed_pin(claim: &install::Claim) -> Result<[u8; 32], String> {
    let keys = trust::accepted_keys();
    for key in &keys {
        if proxtrace_tunnel::verify::verify_claim(&claim.version, &claim.blake3_hex, &claim.signature_b64, key).is_ok()
        {
            return Ok(*key);
        }
    }
    Err(install::explain(proxtrace_tunnel::verify::VerifyError::BadSignature))
}

/// Hand one folder outside the workspace to the agent, read only.
///
/// The one sentence a removed feature says. Named rather than written inline because both the commands and the flag
/// have to say the same thing, and because the next person to ask "why did --lend stop working" should find the answer
/// in one place.
fn lending_is_gone() -> String {
    "lending was removed in 1.9.0: nothing is lent, and nothing outside the folder is reachable. open the folder you want an agent to work in as the workspace instead".to_string()
}

/// What a folder allows.
fn policy_command(args: &[String]) -> Result<(), String> {
    let mut workspace = None;
    let mut allow: Vec<String> = Vec::new();
    let mut deny: Vec<String> = Vec::new();
    let mut ignore: Vec<String> = Vec::new();
    let mut unignore: Vec<String> = Vec::new();
    let mut grants: Vec<String> = Vec::new();
    let mut taken_back: Vec<String> = Vec::new();
    // `--tool fs.write:ask`, and `--no-tool fs.write` to put a tool back to its default.
    let mut tool_modes: Vec<String> = Vec::new();
    let mut tool_defaults: Vec<String> = Vec::new();
    let mut export = None;
    let mut import = None;
    let mut index = 0;
    while index < args.len() {
        let value = args.get(index + 1).cloned();
        match (args[index].as_str(), value) {
            ("--workspace", Some(v)) => workspace = Some(v),
            ("--allow", Some(v)) => allow.extend(split_list(&v)),
            ("--deny", Some(v)) => deny.extend(split_list(&v)),
            ("--ignore", Some(v)) => ignore.push(v),
            // `--ignore` sets the whole list, because that is what a policy file holds. Taking one pattern away used
            // to mean retyping every other one, so this removes from the list that is already there instead.
            ("--no-ignore", Some(v)) => unignore.push(v),
            // 1.9.0 removed lending. The flag is an error rather than ignored, for the same reason the command is: the
            // person typing it believes a folder was handed to an agent.
            ("--lend", _) => return Err(lending_is_gone()),
            // `--grant docs:read` or `--grant docs:readwrite`, and `--no-grant docs` to take it away again.
            ("--grant", Some(v)) => grants.push(v),
            ("--no-grant", Some(v)) => taken_back.push(v),
            ("--tool", Some(v)) => tool_modes.push(v),
            ("--no-tool", Some(v)) => tool_defaults.push(v),
            ("--export", Some(v)) => export = Some(v),
            ("--import", Some(v)) => import = Some(v),
            (other, _) => return Err(format!("{} is not a flag this command takes", other)),
        }
        index += 2;
    }
    let workspace = workspace.ok_or("--workspace is required, because a policy belongs to a folder")?;
    let root = std::fs::canonicalize(&workspace).map_err(|e| format!("{} cannot be opened: {}", workspace, e))?;
    let root_text = root.to_string_lossy().to_string();
    let dir = paths::app_dir()?;
    paths::ensure(&dir)?;

    let mut policy = settings::load_policy(&dir, &root_text)?.unwrap_or_else(WorkspacePolicy::first_session);

    if let Some(file) = import {
        let text = source::read(&file)?;
        let text = String::from_utf8(text).map_err(|_| format!("{} is not text", file))?;
        let settings_now = settings::load_settings(&dir)?;
        let report = settings::import(&text, &settings_now, Some(&policy))?;
        let Some(imported) = report.policy else {
            return Err("that file has no policy in it".to_string());
        };
        for line in &report.kept_mine {
            println!("kept mine: {}", line);
        }
        for line in &report.less_safe {
            println!("less safe: {}", line);
        }
        policy = imported;
    }

    for capability in &deny {
        policy.set(capability, false);
    }
    for capability in &allow {
        if !settings::ENFORCED.iter().any(|(name, _)| name == capability) {
            return Err(format!(
                "{} is not a capability this build enforces, so allowing it would be a promise with nothing behind it",
                capability
            ));
        }
        policy.set(capability, true);
    }
    for pattern in &unignore {
        policy.ignore.retain(|held| held != pattern);
    }
    if !ignore.is_empty() {
        // Named patterns are added to what is there rather than replacing it: a person taking one thing away with
        // `--no-ignore`, or adding one beside what a file already holds, should not have to recite the whole list.
        for pattern in &ignore {
            policy.ignore.retain(|held| held != pattern);
            policy.ignore.push(pattern.clone());
        }
    }
    for spec in &grants {
        let (path, what) = match spec.split_once(':') {
            Some((path, what)) => (path.trim(), what.trim().to_lowercase()),
            None => (spec.trim(), "read".to_string()),
        };
        let (read, write) = match what.as_str() {
            "read" | "r" => (true, false),
            "write" | "w" => (false, true),
            "readwrite" | "rw" | "both" => (true, true),
            other => return Err(format!("{} is not read, write or readwrite", other)),
        };
        let path = path.trim_matches(['/', '\\']).to_string();
        if path.is_empty() {
            return Err("a grant needs a path inside the folder".to_string());
        }
        if !root.join(&path).exists() {
            return Err(format!("{} is not in {}, so a grant on it would describe nothing", path, root_text));
        }
        policy.grants.retain(|held| held.path != path);
        policy.grants.push(settings::PathGrant { path, read, write });
    }
    for path in &taken_back {
        let path = path.trim().trim_matches(['/', '\\']).to_string();
        policy.grants.retain(|held| held.path != path);
    }
    // What each tool does unasked. The three words are the whole command line for the permission system: what a tool
    // does by default belongs in the file, and what it does for one request belongs to a person answering a question.
    if !tool_modes.is_empty() || !tool_defaults.is_empty() {
        let mut perms = ToolPerms::from_map(&policy.tools);
        for spec in &tool_modes {
            let (tool, word) = spec
                .split_once(':')
                .ok_or_else(|| format!("{} should be TOOL:MODE, like fs.write:ask", spec))?;
            let mode = proxtrace_core::perm::Mode::from_str(word)
                .ok_or_else(|| format!("{} is not auto, ask or deny", word.trim()))?;
            perms.set(tool.trim(), mode);
        }
        for tool in &tool_defaults {
            perms.set(tool.trim(), ToolPerms::default_for(tool.trim()));
        }
        policy.tools = perms.to_map();
    }

    settings::save_policy(&dir, &root_text, &policy)?;

    if let Some(file) = export {
        let target = export_path(&file, &root_text)?;
        let text = settings::export(&settings::load_settings(&dir)?, Some(&policy));
        std::fs::write(&target, text).map_err(|e| format!("could not write {}: {}", target.display(), e))?;
        println!("exported: {}", target.display());
    }

    // A policy file this build had to change says so here as well as in the window: one sentence, two places, and the
    // command line is the one a script reads.
    if let Some(note) = &policy.notice {
        println!("{}", note);
    }
    println!("folder: {}", root_text);
    println!("allowed: {}", if policy.allow.is_empty() { "nothing".to_string() } else { policy.allow.join(", ") });
    println!(
        "kept out: {}",
        if policy.ignore.is_empty() { "nothing".to_string() } else { policy.ignore.join(", ") }
    );
    println!(
        "grants: {}",
        if policy.grants.is_empty() {
            "nothing".to_string()
        } else {
            policy
                .grants
                .iter()
                .map(|grant| format!("{} ({})", grant.path, grant.said()))
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    // Every tool, not only the ones somebody changed: a list that shows the defaults is the only way to notice that a
    // tool which should be asking is not.
    let perms = ToolPerms::from_map(&policy.tools);
    println!(
        "tools: {}",
        perms
            .rows()
            .iter()
            .map(|row| format!("{} {}", row.name, row.mode.as_str()))
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!("the running app picks this up the next time it opens.");
    Ok(())
}

/// What this machine is set to.
fn settings_command(args: &[String]) -> Result<(), String> {
    let mut privacy = None;
    let mut motion = None;
    let mut sound = None;
    let mut port = None;
    let mut helper: Option<String> = None;
    // The limits are five numbers that belong together: setting one without seeing the rest is how a ceiling becomes
    // a guess, so they are collected here and shown as one line afterwards.
    let mut limits = None;
    let mut export = None;
    let mut import = None;
    let mut index = 0;
    while index < args.len() {
        let value = args.get(index + 1).cloned();
        match (args[index].as_str(), value) {
            ("--privacy", Some(v)) => privacy = Some(settings::Privacy::parse(&v)?),
            ("--motion", Some(v)) => {
                motion = Some(match v.trim().to_lowercase().as_str() {
                    "on" | "yes" | "true" => true,
                    "off" | "no" | "false" => false,
                    other => return Err(format!("{} is not on or off", other)),
                })
            }
            ("--sound", Some(v)) => {
                sound = Some(match v.trim().to_lowercase().as_str() {
                    "on" | "yes" | "true" => true,
                    "off" | "no" | "false" => false,
                    other => return Err(format!("{} is not on or off", other)),
                })
            }
            // A number for one of the five, on the limits the machine already has, so one flag is one change.
            ("--memory-mb", Some(v)) => {
                limits.get_or_insert(current_limits()?).memory_mb = number(&v, "megabytes")?
            }
            ("--total-mb", Some(v)) => {
                limits.get_or_insert(current_limits()?).job_memory_mb = number(&v, "megabytes")?
            }
            ("--cpu", Some(v)) => limits.get_or_insert(current_limits()?).cpu_percent = number(&v, "a share of the processor")? as u32,
            ("--processes", Some(v)) => limits.get_or_insert(current_limits()?).processes = number(&v, "a number of processes")? as u32,
            ("--seconds", Some(v)) => limits.get_or_insert(current_limits()?).seconds = number(&v, "a number of seconds")?,
            ("--port", Some(v)) => port = Some(v.parse::<u16>().map_err(|_| format!("{} is not a port number", v))?),
            ("--helper", Some(v)) => helper = Some(v),
            ("--export", Some(v)) => export = Some(v),
            ("--import", Some(v)) => import = Some(v),
            (other, _) => return Err(format!("{} is not a flag this command takes", other)),
        }
        index += 2;
    }
    let dir = paths::app_dir()?;
    paths::ensure(&dir)?;
    let mut current = settings::load_settings(&dir)?;

    if let Some(file) = import {
        let text = String::from_utf8(source::read(&file)?).map_err(|_| format!("{} is not text", file))?;
        let report = settings::import(&text, &current, None)?;
        for line in &report.kept_mine {
            println!("kept mine: {}", line);
        }
        for line in &report.less_safe {
            println!("less safe: {}", line);
        }
        if let Some(applied) = report.settings {
            current = applied;
        }
    }

    if let Some(value) = privacy {
        current.privacy = value;
    }
    if let Some(value) = motion {
        current.motion = value;
    }
    if let Some(value) = sound {
        current.sound = value;
    }
    if let Some(value) = limits {
        if let Some(problem) = value.problem() {
            return Err(format!("those limits do not work: {}. nothing was saved.", problem));
        }
        current.limits = value;
    }
    if let Some(value) = port {
        current.port = value;
    }
    if let Some(value) = helper {
        current.helper = Some(value);
    }
    settings::save_settings(&dir, &current)?;

    if let Some(file) = export {
        let target = export_path(&file, "")?;
        let text = settings::export(&current, None);
        std::fs::write(&target, text).map_err(|e| format!("could not write {}: {}", target.display(), e))?;
        println!("exported: {}", target.display());
    }

    println!("settings: {}", settings::settings_path(&dir).display());
    println!("privacy: {}", current.privacy.as_str());
    println!("motion: {}", if current.motion { "on" } else { "off" });
    println!("port: {}", if current.port == 0 { "chosen by the system".to_string() } else { current.port.to_string() });
    println!("helper: {}", current.helper.clone().unwrap_or_else(|| "none named".to_string()));
    println!("sound: {}", if current.sound { "on" } else { "off" });
    println!("limits: {}", current.limits.sentence());
    Ok(())
}

/// The limits this machine has now, for a flag that changes one of them.
fn current_limits() -> Result<settings::Limits, String> {
    let dir = paths::app_dir()?;
    Ok(settings::load_settings(&dir)?.limits)
}

fn number(text: &str, what: &str) -> Result<u64, String> {
    text.trim().parse::<u64>().map_err(|_| format!("{} is not {}", text, what))
}

/// An export never lands inside the folder the agent can write to, unless a person insists with a path of their own.
/// A settings file inside a workspace is a settings file an agent can rewrite.
fn export_path(given: &str, workspace: &str) -> Result<PathBuf, String> {
    let target = PathBuf::from(given);
    if !workspace.is_empty() {
        let target_absolute = std::path::absolute(&target).map_err(|e| format!("{}: {}", given, e))?;
        if target_absolute.starts_with(workspace) {
            return Err(format!(
                "{} is inside the folder the agent can write to, so an export there could be rewritten by the agent. write it somewhere else.",
                target.display()
            ));
        }
    }
    Ok(target)
}

fn split_list(text: &str) -> Vec<String> {
    text.split(',').map(|item| item.trim().to_lowercase()).filter(|item| !item.is_empty()).collect()
}

/// `proxtrace guide`: the brief for the agent, printed or written into a folder.
///
/// The handoff note says how to get in, once, with one address. This says the rest: what is signed and how, what every
/// endpoint takes, why a change can sit there for two minutes, and what each refusal means. A person can print it,
/// paste it, or drop `AGENTS.md` into the folder so the agent can read it as soon as it is in.
fn guide_command(args: &[String]) -> Result<(), String> {
    let mut address: Option<String> = None;
    let mut write = false;
    let mut into: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        match (args[index].as_str(), args.get(index + 1).cloned()) {
            ("--address", Some(value)) => {
                address = Some(value);
                index += 2;
            }
            ("--write", _) => {
                write = true;
                index += 1;
            }
            ("--into", Some(value)) => {
                into = Some(PathBuf::from(value));
                write = true;
                index += 2;
            }
            (other, _) => {
                return Err(format!("{} is not a flag this command takes. it takes --address URL, --write, --into DIR", other))
            }
        }
    }
    if write {
        let folder = match into {
            Some(folder) => folder,
            None => std::env::current_dir().map_err(|e| format!("no folder to write into: {}", e))?,
        };
        let path = guide::write_into(&folder, address.as_deref())?;
        println!("wrote: {}", path.display());
        println!("the agent can read it once it is in. the same text without an address: proxtrace guide");
    } else {
        print!("{}", guide::text(address.as_deref()));
    }
    Ok(())
}

/// The app's own record of what was installed on this machine and what replaced the program.
///
/// It is a chain in its own file rather than part of a session, because it is about this machine: an install happens
/// before any folder is opened, and an update happens after the folder it was opened for is closed. Keeping it in the
/// same shape as the session record means the same check works on it, so a line that was edited afterwards is a line
/// that fails.
pub(crate) fn ledger(dir: &Path, kind: &str, detail: &str) -> Result<(), String> {
    let path = paths::audit_dir(dir).join("installs.jsonl");
    let existing: Vec<String> = std::fs::read_to_string(&path)
        .map(|text| text.lines().map(|line| line.to_string()).collect())
        .unwrap_or_default();
    let (seq, prev) = proxtrace_core::audit::resume_from(&existing);
    let mut chain = Chain::resuming(Box::new(sink::FileSink::at(&path)?), seq, prev);
    chain.begin(now_ms(), kind, detail).map(|_| ())
}

/// The tunnel helper: what is installed, and how one gets installed.
fn helper_command(args: &[String]) -> Result<(), String> {
    let dir = paths::app_dir()?;
    match args.first().map(String::as_str) {
        None => {
            println!("helper: {}", install::dest(&dir).display());
            match install::read_record(&dir) {
                Some(record) => {
                    println!("version: {}", record.version);
                    println!("blake3: {}", record.blake3_hex);
                    println!("size: {} bytes", record.bytes);
                    if !install::dest(&dir).exists() {
                        println!("the record is there and the file is not. install it again.");
                    }
                }
                None => println!("version: none, so serve opens no tunnel until one is installed"),
            }
            println!("{}", trust::note());
            Ok(())
        }
        Some("add") => helper_add(&args[1..], &dir),
        #[cfg(debug_assertions)]
        Some("pin") => helper_pin(&args[1..]),
        #[cfg(not(debug_assertions))]
        Some("pin") => Err(
            "this build cannot sign a pin, which is the point: a release build checks pins rather than making them"
                .to_string(),
        ),
        Some(other) => {
            Err(format!("proxtrace helper does not know {}. it takes add, or nothing for the state of it.", other))
        }
    }
}

fn helper_add(args: &[String], dir: &Path) -> Result<(), String> {
    let mut from = None;
    let mut pin = None;
    let mut expect = None;
    let mut version = None;
    let mut index = 0;
    while index < args.len() {
        let value = args.get(index + 1).cloned();
        match (args[index].as_str(), value) {
            ("--from", Some(v)) => from = Some(v),
            ("--pin", Some(v)) => pin = Some(v),
            ("--expect", Some(v)) => expect = Some(v.trim().to_lowercase()),
            ("--version", Some(v)) => version = Some(v),
            (other, _) => return Err(format!("{} is not a flag this command takes", other)),
        }
        index += 2;
    }

    let named = from.is_some();
    let source = from.unwrap_or_else(install::official_source);

    match pin {
        Some(pin_path) => {
            // The pinned path. A pin is a signature, so it needs a key, and a build without one says so rather than
            // pretending the download was checked.
            if trust::accepted_keys().is_empty() {
                return Err("a pin has to be checked against a key, and this build carries none, so it cannot install from one. run proxtrace helper add without --pin to install a download, or with --expect to require a hash.".to_string());
            }
            let bytes = source::read(&source)?;
            let digest = proxtrace_tunnel::verify::hash(&bytes);
            println!("read: {} bytes from {}", bytes.len(), source);
            println!("blake3: {}", digest);
            ledger(dir, "helper.install.asked", &format!("{} from {} (pinned)", digest, source))?;

            let pin_text =
                std::fs::read_to_string(&pin_path).map_err(|e| format!("{} cannot be read: {}", pin_path, e))?;
            let claim = install::parse_claim(&pin_text)?;
            println!("pin: helper {} read from {}", claim.version, pin_path);
            let key = key_that_signed_pin(&claim)?;
            println!("key: signed by {}", keys::fingerprint(&key));
            if trust::is_development() {
                println!("trust: this is a development build. the check below proves the checking works and nothing about who made the file.");
            }
            let installed = install::install(&bytes, &claim, key, dir, now_ms())?;
            finish_install(dir, &installed)?;
            Ok(())
        }
        None => {
            if !named {
                println!("source: {}, which is Cloudflare's own release for this platform", source);
            }
            let installed = download_and_install(dir, &source, expect.as_deref(), version)?;
            finish_install(dir, &installed)?;
            Ok(())
        }
    }
}

/// The lines both install paths end with, including the record of what was put where.
fn finish_install(dir: &Path, installed: &install::Installed) -> Result<(), String> {
    println!("installed: {} at {}", installed.version, install::dest(dir).display());
    println!("blake3: {}", installed.blake3_hex);
    if let Err(reason) = ledger(
        dir,
        "helper.install.done",
        &format!("{} {} at {}", installed.version, installed.blake3_hex, install::dest(dir).display()),
    ) {
        println!("record: the install is done and the record of it failed: {}", reason);
    }
    println!("a helper runs with your rights, the same as any program you install. this check says it is the file we chose, not that it behaves.");
    Ok(())
}

/// Make a pin for a file, using the development key. Compiled out of release builds.
#[cfg(debug_assertions)]
fn helper_pin(args: &[String]) -> Result<(), String> {
    use ed25519_dalek::Signer;
    let mut from = None;
    let mut version = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--from" => {
                from = args.get(index + 1).cloned();
                index += 2;
            }
            "--version" => {
                version = args.get(index + 1).cloned();
                index += 2;
            }
            other => return Err(format!("{} is not a flag this command takes", other)),
        }
    }
    let from = from.ok_or("--from is required, because a pin is about a particular file")?;
    let version = version.unwrap_or_else(|| "development".to_string());
    let bytes = source::read(&from)?;
    let digest = proxtrace_tunnel::verify::hash(&bytes);
    let signing = ed25519_dalek::SigningKey::from_bytes(&trust::DEV_SEED);
    let signature = signing.sign(proxtrace_tunnel::verify::statement(&version, &digest).as_bytes());
    let pin = serde_json::json!({
        "schema": 1,
        "version": version,
        "blake3": digest,
        "signature": proxtrace_core::auth::b64_encode(&signature.to_bytes()),
    });
    println!("{}", serde_json::to_string_pretty(&pin).unwrap_or_default());
    eprintln!(
        "this pin was signed with the development key, whose seed is printed in this build's source. it proves the install path works and nothing about who made the file."
    );
    Ok(())
}

/// One question, and a program that cannot walk itself backwards.
///
/// Two roads lead here and they check different things, so the difference is said out loud. With `--from` a person
/// hands over a signed manifest, and a key decides. Without it the program asks GitHub for this project's newest
/// release, downloads the program, and compares it against the hash published beside it in that release: a check on
/// the transfer and on GitHub's record. From 2.0.0 the release also publishes a signed manifest, and then the file is
/// checked against what the release key signed rather than against what GitHub holds.
fn update_command(args: &[String]) -> Result<(), String> {
    let mut from = None;
    let mut check_only = false;
    let mut say_yes = false;
    let mut expect = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--from" => {
                from = args.get(index + 1).cloned();
                index += 2;
            }
            "--expect" => {
                expect = args.get(index + 1).map(|v| v.trim().to_lowercase());
                index += 2;
            }
            "--check" => {
                check_only = true;
                index += 1;
            }
            "--yes" => {
                say_yes = true;
                index += 1;
            }
            other => return Err(format!("{} is not a flag this command takes", other)),
        }
    }

    let dir = paths::app_dir()?;
    paths::ensure(&dir)?;
    let current = std::env::current_exe().map_err(|e| format!("this program cannot find itself: {}", e))?;

    match from {
        Some(from) => update_from_manifest(&from, &dir, &current, check_only, say_yes),
        None => update_from_release(&dir, &current, check_only, say_yes, expect.as_deref()),
    }
}

/// The road with a signed manifest: the same check the helper install makes, on the program itself.
fn update_from_manifest(from: &str, dir: &Path, current: &Path, check_only: bool, say_yes: bool) -> Result<(), String> {
    let text = String::from_utf8(source::read(from)?)
        .map_err(|_| format!("{} is not a text file, so it is not an update", from))?;
    let manifest = update::parse(&text)?;
    // Which of the keys this build carries signed it. A development build has two candidates and says which one won
    // rather than treating its own signature as the publisher's.
    let key = update::key_that_signed(&manifest)?;
    println!("key: signed by {}", keys::fingerprint(&key));
    // Key continuity, before the version is even compared: an update signed by a key this machine has never seen is
    // not a newer version of anything, it is a different publisher.
    let now = keys::fingerprint(&key);
    let continuity = keys::compare(dir, &key);
    if let keys::Continuity::Changed { from, to } = &continuity {
        return Err(keys::changed_sentence(from, to));
    }
    match update::check(&manifest, key, VERSION)? {
        update::Decision::UpToDate => {
            println!("version: {} is what you have, so there is nothing to do.", VERSION);
            return Ok(());
        }
        update::Decision::Newer { version } => {
            println!("update: {} is newer than {}.", version, VERSION);
        }
    }
    if !manifest.notes.is_empty() {
        println!("notes: {}", manifest.notes);
    }

    let payload_from = source::beside(from, &manifest.payload);
    let bytes = source::read(&payload_from)?;
    let digest = proxtrace_tunnel::verify::hash(&bytes);
    if !digest.eq_ignore_ascii_case(&manifest.claim.blake3_hex) {
        return Err(format!(
            "the file at {} is not the one the signed update describes, so nothing was replaced",
            payload_from
        ));
    }
    println!("file: {} bytes from {}, matching the signed update", bytes.len(), payload_from);
    if check_only {
        println!("checked only. nothing was replaced.");
        return Ok(());
    }
    if !say_yes && !answered_yes(&manifest.claim.version)? {
        println!("left alone. nothing was replaced.");
        return Ok(());
    }
    let previous = update::swap(current, &bytes)?;
    // The key that signed this is now the pin, written before the record so a machine that crashes between the two
    // still knows what it just accepted.
    if let Err(reason) = keys::remember(dir, &now) {
        println!("keys: the update is done and the pin could not be written: {}", reason);
    }
    ledger(
        dir,
        "update.key",
        &format!("{} accepted for {}", now, manifest.claim.version),
    )?;
    ledger(dir, "update.asked", &format!("{} replacing {} from {}", manifest.claim.version, VERSION, from))?;
    println!("replaced: {} now holds {}", current.display(), manifest.claim.version);
    if let Err(reason) = ledger(
        dir,
        "update.done",
        &format!("{} replaced {}, old one at {}", manifest.claim.version, VERSION, previous.display()),
    ) {
        println!("record: the update is done and the record of it failed: {}", reason);
    }
    println!("the version you were running is at {}. it goes away the next time the new one starts.", previous.display());
    Ok(())
}

/// The road with no manifest: this project's newest release, and the hash published beside the program in it.
fn update_from_release(
    dir: &Path,
    current: &Path,
    check_only: bool,
    say_yes: bool,
    expect: Option<&str>,
) -> Result<(), String> {
    println!("looking: {} for the newest release", release::latest_url());
    let latest = release::latest()?;
    println!("newest: {} at {}", latest.tag, latest.page);
    if !update::newer(latest.version(), VERSION) {
        if update::newer(VERSION, latest.version()) {
            println!("version: {} is newer than the newest release, so there is nothing to do.", VERSION);
        } else {
            println!("version: {} is the newest release, so there is nothing to do.", VERSION);
        }
        return Ok(());
    }
    println!("update: {} is newer than {}.", latest.version(), VERSION);

    // Every release this project makes is a Windows program, because that is the machine the owner uses and the only
    // one the workflow builds. Taking a windows executable over a linux or macos one would not be an update, it would
    // be a replaced binary that cannot run, so it is refused before anything is downloaded.
    if !cfg!(windows) {
        println!(
            "not taken: the program in release {} is a windows executable and this build is for {}. on this platform \
             an update is a new build from source, or a signed manifest with --from.",
            latest.tag,
            std::env::consts::OS
        );
        return Ok(());
    }

    let fetched = release::fetch_latest(expect)?;
    println!("file: {} bytes, version {}", fetched.bytes.len(), fetched.version);
    // Key continuity on this road too, and before anything is replaced: a release signed by a key this machine has
    // never seen is not a newer version of anything, it is a different publisher.
    if let Some(key) = fetched.signed_by {
        if let keys::Continuity::Changed { from, to } = keys::compare(dir, &key) {
            return Err(keys::changed_sentence(&from, &to));
        }
    }
    if check_only {
        println!("checked only. nothing was replaced.");
        return Ok(());
    }
    if !say_yes && !answered_yes(&fetched.version)? {
        println!("left alone. nothing was replaced.");
        return Ok(());
    }
    ledger(dir, "update.asked", &format!("{} replacing {} from {}", fetched.version, VERSION, release::latest_url()))?;
    let previous = update::swap(current, &fetched.bytes)?;
    println!("replaced: {} now holds {}", current.display(), fetched.version);
    println!("sha256: {}", fetched.hash);
    // What the key agrees with is worth writing down: it is what makes the next release checkable, and it is the one
    // fact on this screen a person can compare with the project's own channel.
    if let Some(key) = fetched.signed_by {
        let fingerprint = keys::fingerprint(&key);
        println!("key: signed by {}, and that is what this machine now expects next time", fingerprint);
        if let Err(reason) = keys::remember(dir, &fingerprint) {
            println!("pin: the update is done and the pin failed: {}", reason);
        }
    }
    if let Err(reason) = ledger(
        dir,
        "update.done",
        &format!("{} replaced {}, old one at {}", fetched.version, VERSION, previous.display()),
    ) {
        println!("record: the update is done and the record of it failed: {}", reason);
    }
    println!("the version you were running is at {}. it goes away the next time the new one starts.", previous.display());
    match fetched.signed_by {
        Some(_) => {}
        None if !fetched.hash_was_published => {
            println!("note: nothing signed this. the address and the transfer were checked and the file was not.");
        }
        None => println!(
            "note: release {} publishes no signed manifest, so what was checked is the transfer and the hash GitHub \
             holds. a release from 2.0.0 on is signed, and this one was not.",
            fetched.version
        ),
    }
    Ok(())
}

/// The single question. Anything other than yes is no, including an end of input.
fn answered_yes(version: &str) -> Result<bool, String> {
    print!("replace this program with {}? y or n: ", version);
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    match std::io::stdin().read_line(&mut answer) {
        Ok(0) => {
            println!();
            Ok(false)
        }
        Ok(_) => Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")),
        Err(e) => Err(format!("the question could not be asked: {}", e)),
    }
}

/// The note for the agent, printed again without having to be running a session.
fn handoff_command(args: &[String]) -> Result<(), String> {
    let mut address = None;
    let mut local = false;
    let mut tools: Vec<(String, String)> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--address" => {
                address = args.get(index + 1).cloned();
                index += 2;
            }
            "--local" => {
                local = true;
                index += 1;
            }
            "--tool" => {
                let pair = args.get(index + 1).cloned().ok_or("--tool needs NAME=SUMMARY")?;
                let (name, summary) = pair
                    .split_once('=')
                    .ok_or_else(|| format!("{} should be NAME=SUMMARY", pair))?;
                tools.push((name.to_string(), summary.to_string()));
                index += 2;
            }
            other => return Err(format!("{} is not a flag this command takes", other)),
        }
    }
    let address = address.ok_or("--address is required, because the note is useless without one")?;
    print!("{}", handoff::text(&address, &tools, local));
    Ok(())
}

fn tool_command(args: &[String]) -> Result<(), String> {
    let mut program = None;
    let mut workspace = None;
    let mut describe = false;
    let mut trust = false;
    let mut call = None;
    // None means "whatever the tool asked for", which is only known once the manifest has been read.
    let mut timeout: Option<u64> = None;
    let mut values: Vec<String> = Vec::new();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workspace" => {
                workspace = args.get(index + 1).cloned();
                index += 2;
            }
            "--timeout" => {
                timeout = Some(
                    args.get(index + 1)
                        .and_then(|v| v.parse::<u64>().ok())
                        .ok_or("--timeout needs a number of milliseconds")?,
                );
                index += 2;
            }
            "--describe" => {
                describe = true;
                index += 1;
            }
            "--trust" => {
                trust = true;
                index += 1;
            }
            "--call" => {
                call = args.get(index + 1).cloned();
                index += 2;
            }
            other if other.starts_with("--") => return Err(format!("{} is not a flag this command takes", other)),
            other => {
                if program.is_none() {
                    program = Some(other.to_string());
                } else {
                    values.push(other.to_string());
                }
                index += 1;
            }
        }
    }

    let program = program.ok_or("which tool? give the path to the program as the first argument")?;

    if trust {
        return trust_tool(&program);
    }

    let workspace = workspace.ok_or("--workspace is required, because a tool is given a folder to work in")?;
    let root = std::fs::canonicalize(&workspace).map_err(|e| format!("{} cannot be opened: {}", workspace, e))?;

    // The command line starts tools with the same ceiling the window does: a limit that only applies when nobody is
    // looking is not a limit.
    let limits = limits_here().to_job_limits();
    let mut tool = runner::ToolRunner::start(Path::new(&program), &root, limits)
        .map_err(|reason| format!("{}", reason))?;

    if describe || call.is_none() {
        let manifest = serde_json::to_string_pretty(tool.manifest()).unwrap_or_default();
        println!("{}", manifest);
        return Ok(());
    }

    let command = call.unwrap();
    let mut map = serde_json::Map::new();
    for pair in values {
        let (name, value) = pair
            .split_once('=')
            .ok_or_else(|| format!("{} should be NAME=VALUE", pair))?;
        let parsed = serde_json::from_str::<serde_json::Value>(value)
            .unwrap_or_else(|_| serde_json::Value::String(value.to_string()));
        map.insert(name.to_string(), parsed);
    }

    // The ceiling holds here too: the command line is not a way to leave a tool running for an hour.
    let deadline = timeout.unwrap_or_else(|| tool.deadline());
    let deadline = deadline.clamp(1, proxtrace_core::tool::MAX_TIMEOUT_MS);
    match tool.call(&command, &map, deadline) {
        Ok(result) => {
            println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
            Ok(())
        }
        // The hint too: a refusal that says which files were looked for is one an agent can act on, and this is the
        // command a person runs to see what a tool would do.
        Err(error) => Err(match error.hint.as_deref() {
            Some(hint) if !hint.is_empty() => format!("{}: {} ({})", error.code, error.message, hint),
            _ => format!("{}: {}", error.code, error.message),
        }),
    }
}

/// Approve one program as a tool, by the hash of its bytes.
///
/// The program is started once, with limits, to ask it what it is called: approving a file under a name it does not
/// answer to would make the list lie. Its bytes are read before it runs, so what is approved is the file that was
/// there when the person said yes rather than whatever replaced it a moment later.
fn trust_tool(program: &str) -> Result<(), String> {
    let path = std::path::absolute(program).map_err(|e| format!("{}: {}", program, e))?;
    let bytes = std::fs::read(&path).map_err(|e| format!("{} cannot be read: {}", path.display(), e))?;
    let digest = proxtrace_tunnel::verify::hash(&bytes);
    let root = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let tool = runner::ToolRunner::start(&path, &root, limits_here().to_job_limits())
        .map_err(|reason| format!("{} would not start, so it cannot be approved: {}", path.display(), reason))?;
    let manifest = tool.manifest();
    let dir = paths::app_dir()?;
    paths::ensure(&dir)?;
    approval::approve(
        &dir,
        approval::Approved {
            name: manifest.name.clone(),
            path: path.to_string_lossy().to_string(),
            blake3: digest.clone(),
            at_ms: now_ms(),
        },
    )?;
    println!("approved: {} as {} at {}", manifest.name, digest, path.display());
    println!(
        "this says which file it is, not what it does. it runs with your rights, so read it before you say yes to the next one."
    );
    Ok(())
}
