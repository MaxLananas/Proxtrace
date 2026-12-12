//! The app you run.
//!
//! Two commands. `serve` opens one folder and answers on a loopback port, and `forget` drops the agent that was
//! admitted so the next one has to pair from the beginning.
//!
//! The loop, in the order it happens:
//!
//! 1. An agent asks to pair, naming a key and proving it holds the private half.
//! 2. The app makes a twelve symbol code and prints it. The code never appears in an HTTP response, so the agent
//!    cannot read it and the human has to hand it over.
//! 3. The human reads the code out, the agent sends it back, and only then is anything admitted.
//! 4. From that point the agent's signed calls reach the kernel, which is where the folder line, the policy, the
//!    audit log and the refusals live.
//!
//! Deliberate limits at this stage, so nothing here reads as more finished than it is: no screens, the policy is
//! the read-only first session, and the tunnel helper is not yet inside a job object.

mod handoff;
mod install;
mod paths;
mod runner;
mod source;
mod toolbox;
mod trust;
mod update;

use proxtrace_core::audit::{Chain, Sink};
use proxtrace_core::jail::Jail;
use proxtrace_core::kernel::Kernel;
use proxtrace_core::policy::Policy;
use proxtrace_core::session::State;
use proxtrace_platform::limits::JobLimits;
use proxtrace_platform::ThisMachine;
use proxtrace_server::pairing::{Notice, PairingRoom};
use toolbox::ToolBox;
use proxtrace_server::{now_ms, Server};
use proxtrace_tunnel::{ProcessLauncher, Supervisor, TunnelEvent};
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "\
proxtrace serve --workspace DIR [--helper PATH] [--port N]
    Open one folder to one agent and keep it open.

    --workspace DIR   the folder the agent may work inside
    --helper PATH     the tunnel helper to run in front of this machine
    --port N          the loopback port to answer on, 0 to let the system choose
    --tool PATH       a tool to offer the agent, repeatable

proxtrace forget
    Drop the agent that was admitted, so the next one has to pair again.

proxtrace undo --workspace DIR
    Take back the most recent write to that folder, using the journal the app keeps.

proxtrace tool PROGRAM --workspace DIR [--describe] [--call COMMAND [NAME=VALUE ...]] [--timeout MS]
    Run a tool by hand, the way the app runs it, inside the same limits. Useful for checking what
    a tool says about itself before an agent ever sees it.

proxtrace helper
    Say which tunnel helper is installed, if any.

proxtrace helper add --from PATH_OR_HTTP [--pin FILE]
    Install a tunnel helper, but only if the file matches a pin signed by the key this build carries.
    The pin defaults to the one stored beside the app.

proxtrace helper pin --from PATH [--version V]
    Development builds only: make a pin for a file with the development key, so the install path
    can be walked before there is a release.

proxtrace update --from PATH_OR_HTTP [--check] [--yes]
    Read an update, check it, and replace this program with the new one after one question.

proxtrace handoff --address URL [--local] [--tool NAME=SUMMARY ...]
    Print the note to paste to the agent.

Nothing runs before a human admits an agent. This build prints lines instead of showing screens.
";

/// Appends one line per record and flushes it, because an audit line still in a buffer when the machine dies did
/// not happen.
struct FileSink {
    file: Option<std::fs::File>,
    path: std::path::PathBuf,
}

impl FileSink {
    fn open(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join("session.jsonl");
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok();
        FileSink { file, path }
    }
}

impl Sink for FileSink {
    fn append(&mut self, line: &str) -> Result<(), String> {
        match self.file.as_mut() {
            Some(file) => writeln!(file, "{}", line).map_err(|e| format!("{}: {}", self.path.display(), e)),
            None => Err(format!("{} could not be opened", self.path.display())),
        }
    }

    fn flush(&mut self) -> Result<(), String> {
        match self.file.as_mut() {
            Some(file) => file.flush().map_err(|e| format!("{}: {}", self.path.display(), e)),
            None => Err(format!("{} could not be opened", self.path.display())),
        }
    }
}

fn main() {
    // Reached only once a program is running, which is the proof that the last update is worth keeping.
    if let Ok(current) = std::env::current_exe() {
        update::clean(&current);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("serve") => match serve_command(&args[1..]) {
            Ok(()) => 0,
            Err(reason) => {
                eprintln!("{}", reason);
                1
            }
        },
        Some("forget") => forget_command(),
        Some("undo") => match undo_command(&args[1..]) {
            Ok(()) => 0,
            Err(reason) => {
                eprintln!("{}", reason);
                1
            }
        },
        Some("helper") => match helper_command(&args[1..]) {
            Ok(()) => 0,
            Err(reason) => {
                eprintln!("{}", reason);
                1
            }
        },
        Some("update") => match update_command(&args[1..]) {
            Ok(()) => 0,
            Err(reason) => {
                eprintln!("{}", reason);
                1
            }
        },
        Some("handoff") => match handoff_command(&args[1..]) {
            Ok(()) => 0,
            Err(reason) => {
                eprintln!("{}", reason);
                1
            }
        },
        Some("tool") => match tool_command(&args[1..]) {
            Ok(()) => 0,
            Err(reason) => {
                eprintln!("{}", reason);
                1
            }
        },
        Some("--help") | Some("-h") | None => {
            println!("{}", USAGE);
            0
        }
        Some(other) => {
            eprintln!("proxtrace does not know the command {}", other);
            eprintln!("{}", USAGE);
            2
        }
    };
    std::process::exit(code);
}

fn forget_command() -> i32 {
    let dir = match paths::app_dir() {
        Ok(d) => d,
        Err(reason) => {
            eprintln!("{}", reason);
            return 1;
        }
    };
    match paths::forget_paired(&dir) {
        Ok(()) => {
            println!("forgotten. the next agent has to pair from the beginning.");
            0
        }
        Err(reason) => {
            eprintln!("{}", reason);
            1
        }
    }
}

struct Options {
    workspace: String,
    helper: Option<String>,
    port: u16,
    tools: Vec<String>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut workspace = None;
    let mut helper = None;
    let mut port = 0u16;
    let mut tools = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = args.get(index + 1).cloned();
        match (flag, value) {
            ("--workspace", Some(v)) => workspace = Some(v),
            ("--helper", Some(v)) => helper = Some(v),
            ("--port", Some(v)) => port = v.parse::<u16>().map_err(|_| format!("{} is not a port number", v))?,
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

fn serve_command(args: &[String]) -> Result<(), String> {
    let options = parse(args)?;

    let root = std::fs::canonicalize(&options.workspace)
        .map_err(|e| format!("{} cannot be opened: {}", options.workspace, e))?;
    if !root.is_dir() {
        return Err(format!("{} is not a folder", options.workspace));
    }
    let root_text = root.to_string_lossy().to_string();

    let dir = paths::app_dir()?;
    paths::ensure(&dir)?;

    // A session id is derived from this run rather than reused, so a recorded signature from yesterday cannot be
    // replayed into today's session even if its timestamp were still inside the window.
    let mut boot_nonce = [0u8; 32];
    proxtrace_core::rng::Rng::fill(&proxtrace_core::rng::OsRng, &mut boot_nonce);
    let hostname = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "unknown".to_string());
    let session_id = proxtrace_core::ids::session_id(&boot_nonce, &hostname, now_ms() / 1000);

    let room = match paths::load_paired(&dir) {
        Some((name, public)) => PairingRoom::already_paired(name, public),
        None => PairingRoom::new(),
    };
    let remembered = room.paired().map(|a| a.name.clone());

    let chain = Chain::new(Box::new(FileSink::open(&paths::audit_dir(&dir))));
    let journal = proxtrace_journal::Journal::open(&paths::journal_dir(&dir), proxtrace_journal::DEFAULT_LIMIT)
        .map_err(|reason| format!("writes would not be reversible, so none are allowed: {}", reason))?;
    let kernel = Kernel::new(
        Jail::new(&root_text, cfg!(windows)),
        Policy::first_session(),
        chain,
        Box::new(ThisMachine),
        500,
        journal,
    );

    // Tools come up before the server does, so an agent never sees a manifest for something that cannot run.
    let (toolbox, problems) = ToolBox::start(&options.tools, &root);
    for problem in problems {
        eprintln!("tool: {}", problem);
    }
    // Taken now, because the toolbox moves into the server. The note for the agent is written from these, so it
    // can only ever name tools that really came up.
    let tool_summaries: Vec<(String, String)> = {
        use proxtrace_server::tools::ToolHost;
        toolbox.list().into_iter().map(|manifest| (manifest.name, manifest.summary)).collect()
    };

    let (notices, inbox) = std::sync::mpsc::channel();
    let server = Server::new(kernel, room, &session_id, notices, Box::new(toolbox));

    let listener = TcpListener::bind(("127.0.0.1", options.port))
        .map_err(|e| format!("could not answer on a local port: {}", e))?;
    let port = listener.local_addr().map_err(|e| format!("{}", e))?.port();
    let local = format!("http://127.0.0.1:{}", port);

    println!("workspace: {}", root_text);
    println!("session: {}", session_id);
    println!("listening: {}", local);
    println!("audit: {}", paths::audit_dir(&dir).display());
    println!("journal: {}", paths::journal_dir(&dir).display());
    if tool_summaries.is_empty() {
        println!("tools: none, so the agent can only read and write files");
    } else {
        let named: Vec<String> =
            tool_summaries.iter().map(|(name, summary)| format!("{} ({})", name, summary)).collect();
        println!("tools: {}", named.join(", "));
    }
    match remembered {
        Some(name) => println!("paired: {} (from a previous run)", name),
        None => println!("pairing: waiting for an agent to ask"),
    }
    let _ = std::io::stdout().flush();

    std::thread::spawn(move || {
        if let Err(reason) = proxtrace_server::serve(listener, server) {
            eprintln!("the local server stopped: {}", reason);
        }
    });

    // A helper that was installed with `proxtrace helper add` is used without being named again, because a person
    // who installed it did so in order to have a tunnel.
    let installed_helper = install::dest(&dir);
    let chosen_helper = match options.helper.clone() {
        Some(named) => Some(named),
        None if installed_helper.exists() => {
            println!("helper: {}", installed_helper.display());
            Some(installed_helper.to_string_lossy().to_string())
        }
        None => None,
    };

    let mut supervisor = match chosen_helper {
        Some(helper) => {
            if options.helper.is_some() {
                println!("helper: {} named by hand, so it was not checked against a pin", helper);
            }
            let launcher = ProcessLauncher::new(helper)
                .with_args(["tunnel", "--url", &local])
                .with_limits(JobLimits::default());
            let mut supervisor = Supervisor::new(launcher);
            if let Err(reason) = supervisor.start(now_ms()) {
                eprintln!("tunnel: {}", reason);
            }
            Some(supervisor)
        }
        None => {
            println!("tunnel: none, this machine is only reachable from itself");
            None
        }
    };
    // With no tunnel the only address there is is this machine, so the note says so rather than leaving a person to
    // discover it.
    if supervisor.is_none() {
        print_handoff(&local, &tool_summaries, true);
    }
    let _ = std::io::stdout().flush();

    loop {
        for notice in drain(&inbox) {
            match notice {
                Notice::Asking { name, code } => {
                    println!("pairing: {} is asking. the code is {}", name, code);
                    println!("pairing: read that code to the agent you are talking to. nobody is admitted yet.");
                }
                Notice::Refused { name, code } => {
                    println!("pairing: {} was refused ({})", name, code);
                }
                Notice::Paired { name, public } => {
                    println!("paired: {}", name);
                    println!("session: admitted");
                    match paths::save_paired(&dir, &name, &public) {
                        Ok(()) => println!("pairing: remembered, so {} comes back next time", name),
                        Err(reason) => eprintln!("pairing: {}", reason),
                    }
                }
            }
            let _ = std::io::stdout().flush();
        }

        if let Some(supervisor) = supervisor.as_mut() {
            for event in supervisor.poll(now_ms()) {
                match event {
                    TunnelEvent::Address { url, .. } => {
                        println!("tunnel: {}", url);
                        // A new address is a new address, so the note is printed again rather than edited.
                        print_handoff(&url, &tool_summaries, false);
                    }
                    TunnelEvent::Exited { code } => println!("tunnel: helper stopped, code {:?}", code),
                    TunnelEvent::RestartScheduled { attempt, in_ms } => {
                        println!("tunnel: restart {} in {} ms", attempt, in_ms)
                    }
                    TunnelEvent::GaveUp { reason } => {
                        println!("tunnel: gave up, {}", reason);
                        return Err("the tunnel stopped and will not be retried".to_string());
                    }
                    TunnelEvent::Stopped => println!("tunnel: stopped"),
                }
                let _ = std::io::stdout().flush();
            }
        }

        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Undo from the terminal, for the person at the keyboard rather than the agent.
///
/// The kernel is built admitted on purpose: the human is the session owner, and this command exists so that a
/// person who is not talking to an agent can still take something back. It goes through the same folder line and
/// writes the same audit lines as any other undo, because the fact that a human asked does not make a mistake
/// reversible by itself.
fn undo_command(args: &[String]) -> Result<(), String> {
    let mut workspace = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workspace" => {
                workspace = args.get(index + 1).cloned();
                index += 2;
            }
            other => return Err(format!("{} is not a flag this command takes", other)),
        }
    }
    let workspace = workspace.ok_or("--workspace is required, because a journal entry names a folder")?;
    let root = std::fs::canonicalize(&workspace).map_err(|e| format!("{} cannot be opened: {}", workspace, e))?;
    let root_text = root.to_string_lossy().to_string();

    let dir = paths::app_dir()?;
    paths::ensure(&dir)?;
    let journal = proxtrace_journal::Journal::open(&paths::journal_dir(&dir), proxtrace_journal::DEFAULT_LIMIT)
        .map_err(|reason| format!("there is no journal to read: {}", reason))?;
    let kernel = Kernel::new(
        Jail::new(&root_text, cfg!(windows)),
        Policy::deny_all().allowing(proxtrace_core::policy::Cap::Write),
        Chain::new(Box::new(FileSink::open(&paths::audit_dir(&dir)))),
        Box::new(ThisMachine),
        100,
        journal,
    );
    let mut kernel = kernel;
    kernel.set_state(State::Admitted);

    match kernel.undo_last(now_ms()) {
        Ok(undone) => {
            if undone.removed {
                println!("took back the creation of {}", undone.path);
            } else {
                println!("put {} back as it was, {} bytes", undone.path, undone.bytes);
            }
            Ok(())
        }
        Err(proxtrace_core::kernel::KernelError::NothingToUndo) => {
            Err("there is nothing left to take back".to_string())
        }
        Err(other) => Err(format!("{}: the write was not taken back", other.code())),
    }
}

fn tool_command(args: &[String]) -> Result<(), String> {
    let mut program = None;
    let mut workspace = None;
    let mut describe = false;
    let mut call = None;
    let mut timeout = runner::DEFAULT_CALL_MS;
    let mut values: Vec<String> = Vec::new();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workspace" => {
                workspace = args.get(index + 1).cloned();
                index += 2;
            }
            "--timeout" => {
                timeout = args
                    .get(index + 1)
                    .and_then(|v| v.parse::<u64>().ok())
                    .ok_or("--timeout needs a number of milliseconds")?;
                index += 2;
            }
            "--describe" => {
                describe = true;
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
    let workspace = workspace.ok_or("--workspace is required, because a tool is given a folder to work in")?;
    let root = std::fs::canonicalize(&workspace).map_err(|e| format!("{} cannot be opened: {}", workspace, e))?;

    let mut tool = runner::ToolRunner::start(Path::new(&program), &root, JobLimits::default())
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
        // Numbers and true/false go through as themselves, everything else as text, so `limit=5` works without a
        // quoting ceremony.
        let parsed = serde_json::from_str::<serde_json::Value>(value)
            .unwrap_or_else(|_| serde_json::Value::String(value.to_string()));
        map.insert(name.to_string(), parsed);
    }

    match tool.call(&command, &map, timeout) {
        Ok(result) => {
            println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
            Ok(())
        }
        Err(error) => Err(format!("{}: {}", error.code, error.message)),
    }
}

/// The tunnel helper: what is installed, and how one gets installed.
///
/// Installing is one order and no shortcuts. The pin is read first, then checked against the key this build
/// carries, then the download is hashed against the pin. A file that fails either check is not written anywhere.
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
        Some(other) => Err(format!("proxtrace helper does not know {}. it takes add, or nothing for the state of it.", other)),
    }
}

fn helper_add(args: &[String], dir: &Path) -> Result<(), String> {
    let mut from = None;
    let mut pin = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--from" => {
                from = args.get(index + 1).cloned();
                index += 2;
            }
            "--pin" => {
                pin = args.get(index + 1).cloned();
                index += 2;
            }
            other => return Err(format!("{} is not a flag this command takes", other)),
        }
    }
    let from = from.ok_or("--from is required, because it is the only way to say which file to install")?;
    let pin_path = pin.unwrap_or_else(|| dir.join("pins").join("tunnel.json").to_string_lossy().to_string());

    let key = trust::release_key().ok_or(
        "this build carries no key for downloads, so it cannot vouch for a helper. a release build carries one.",
    )?;
    let pin_text = std::fs::read_to_string(&pin_path).map_err(|e| {
        format!(
            "{} cannot be read: {}. a pin says which helper is the right one, and it is signed by the key this build carries.",
            pin_path, e
        )
    })?;
    let claim = install::parse_claim(&pin_text)?;
    println!("pin: helper {} read from {}", claim.version, pin_path);
    if trust::is_development() {
        println!("trust: this is a development build. the check below proves the checking works and nothing about who made the file.");
    }

    let bytes = source::read(&from)?;
    println!("read: {} bytes from {}", bytes.len(), from);
    let installed = install::install(&bytes, &claim, key, dir, now_ms())?;
    println!("installed: {} at {}", installed.version, install::dest(dir).display());
    println!("blake3: {}", installed.blake3_hex);
    println!("a helper runs with your rights, the same as any program you install. this check says it is the file we chose, not that it behaves.");
    Ok(())
}

/// Make a pin for a file, using the development key.
///
/// This exists so the install path can be walked end to end before there is a release key, and it is compiled out
/// of release builds, because a program that can sign its own pins has stopped checking them. The pin it prints is
/// real json in the real format and the real checks run against it. What it proves is that the machinery works.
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
fn update_command(args: &[String]) -> Result<(), String> {
    let mut from = None;
    let mut check_only = false;
    let mut say_yes = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--from" => {
                from = args.get(index + 1).cloned();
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
    let from = from.ok_or("--from is required, because an update has to come from somewhere")?;
    let key = trust::release_key().ok_or(
        "this build carries no key for downloads, so it cannot vouch for an update. a release build carries one.",
    )?;

    let text = String::from_utf8(source::read(&from)?)
        .map_err(|_| format!("{} is not a text file, so it is not an update", from))?;
    let manifest = update::parse(&text)?;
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

    let payload_from = source::beside(&from, &manifest.payload);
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

    let current = std::env::current_exe().map_err(|e| format!("this program cannot find itself: {}", e))?;
    let previous = update::swap(&current, &bytes)?;
    println!("replaced: {} now holds {}", current.display(), manifest.claim.version);
    println!("the version you were running is at {}. it goes away the next time the new one starts.", previous.display());
    Ok(())
}

/// The single question. Anything other than yes is no, including an end of input, because a script that never
/// answers must not replace a program by accident.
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

/// The note, printed once per address. The heading is a line of its own so a person scrolling back can find where
/// the thing to copy begins.
fn print_handoff(address: &str, tools: &[(String, String)], local_only: bool) {
    println!("handoff: everything below is for the agent. paste it as it is.");
    for line in handoff::text(address, tools, local_only).lines() {
        println!("{}", line);
    }
}

fn drain(inbox: &Receiver<Notice>) -> Vec<Notice> {
    let mut notices = Vec::new();
    while let Ok(notice) = inbox.try_recv() {
        notices.push(notice);
    }
    notices
}

#[allow(dead_code)]
fn _state_is_named(_: State) {}
