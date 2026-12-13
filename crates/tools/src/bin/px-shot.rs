//! Take a picture of the screen and put it in the folder.
//!
//! This is the second tool in this pack that has authority the folder line does not cover, and the smaller of the two:
//! a screenshot is everything the screen was showing — other windows, other people's messages, whatever was open — and
//! it lands in a folder an agent can read. That is a real thing to be asked about, which is why the manifest says it in
//! one line and why the app's question names the file it is about to write.
//!
//! It uses whatever this machine already has rather than shipping a capture library: PowerShell on Windows, the
//! built-in `screencapture` on macOS, and on Linux the first of `grim`, `scrot`, `import`, `gnome-screenshot` or
//! `spectacle` that is installed. A machine with none of them says so, and says which names it looked for, because
//! "cannot take a screenshot" without a list is a dead end.
//!
//! The output always goes **inside the workspace** — that part is not given up — and the answer carries the size and the
//! dimensions read out of the PNG header, so an agent can tell a blank capture from a real one without decoding it.

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_tools::place::{number, optional_text, Place};
use proxtrace_tools::protocol::{serve, Tool};
use proxtrace_tools::shell::{find_on_path, find_powershell};
use serde_json::{json, Map, Value};
use std::io::BufReader;
use std::path::{Path, PathBuf};

const MANIFEST: &str = r#"{
  "schema": 1,
  "name": "shot",
  "version": "0.1.0",
  "summary": "Capture the whole screen into a png in the workspace — the screen is not part of the folder, so this asks",
  "access": "write",
  "timeout_ms": 30000,
  "commands": [
    {
      "name": "screen",
      "summary": "Capture the whole screen to a file",
      "args": [
        { "name": "path", "kind": "path", "summary": "where to write the png", "default": "" },
        { "name": "timeout", "kind": "number", "summary": "seconds to allow, up to 30", "default": 20 }
      ]
    },
    {
      "name": "info",
      "summary": "Say what would be used to capture, without capturing anything",
      "args": []
    }
  ]
}"#;

pub const NO_CAPTURE: &str = "px1.shot.no_capture";
pub const EMPTY: &str = "px1.shot.empty";

/// The programs this machine might have, in the order they are preferred. `forced` exists for the tests: the argv is
/// worth proving without a screen, and a test that needs a display server is a test that does not run.
struct Shot {
    place: Place,
    forced: Option<(String, PathBuf)>,
}

impl Shot {
    /// The capture command, and what to call it in the answer.
    fn backend(&self, out: &Path) -> Option<(String, PathBuf, Vec<String>)> {
        if let Some((name, program)) = &self.forced {
            return Some((name.clone(), program.clone(), vec![out.to_string_lossy().to_string()]));
        }
        if cfg!(windows) {
            let shell = find_powershell()?;
            return Some(("powershell".to_string(), shell, vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-Command".to_string(),
                windows_script(out),
            ]));
        }
        if cfg!(target_os = "macos") {
            let program = find_on_path(&["screencapture"])?;
            return Some(("screencapture".to_string(), program, vec![
                "-x".to_string(),
                "-t".to_string(),
                "png".to_string(),
                out.to_string_lossy().to_string(),
            ]));
        }
        // Linux, and anything else that is unixish: whichever of these is installed. Each takes the output path
        // differently, which is why the argument list is built beside the name rather than after it.
        if let Some(program) = find_on_path(&["grim"]) {
            return Some(("grim".to_string(), program, vec![out.to_string_lossy().to_string()]));
        }
        if let Some(program) = find_on_path(&["scrot"]) {
            return Some(("scrot".to_string(), program, vec![
                "-o".to_string(),
                out.to_string_lossy().to_string(),
            ]));
        }
        if let Some(program) = find_on_path(&["import"]) {
            return Some(("import".to_string(), program, vec![
                "-window".to_string(),
                "root".to_string(),
                out.to_string_lossy().to_string(),
            ]));
        }
        if let Some(program) = find_on_path(&["gnome-screenshot"]) {
            return Some(("gnome-screenshot".to_string(), program, vec![
                "-f".to_string(),
                out.to_string_lossy().to_string(),
            ]));
        }
        if let Some(program) = find_on_path(&["spectacle"]) {
            return Some(("spectacle".to_string(), program, vec![
                "-b".to_string(),
                "-n".to_string(),
                "-o".to_string(),
                out.to_string_lossy().to_string(),
            ]));
        }
        None
    }

    fn screen(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let asked = optional_text(args, "path").unwrap_or_default();
        let asked = if asked.trim().is_empty() { default_name() } else { asked };
        let out = self.place.creatable(&asked)?;
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ToolError::new("px1.shot.write_failed", format!("shot: {}: {}", parent.display(), e)))?;
        }
        let Some((name, program, argv)) = self.backend(&out) else {
            return Err(ToolError::new(
                NO_CAPTURE,
                "shot: there is nothing on this machine that can capture the screen".to_string(),
            )
            .hint("this looks for grim, scrot, import, gnome-screenshot or spectacle on linux, screencapture on macOS, and PowerShell on windows"));
        };
        let seconds = number(args, "timeout").unwrap_or(20).clamp(1, 30);
        let outcome = proxtrace_tools::process::run(
            &program.to_string_lossy(),
            &argv,
            self.place.root(),
            proxtrace_tools::process::Env::Inherit,
            std::time::Duration::from_secs(seconds),
        )
        .map_err(|e| ToolError::new("px1.shot.cannot_start", format!("shot: {}", e)))?;
        let bytes = std::fs::read(&out).unwrap_or_default();
        if bytes.is_empty() {
            let _ = std::fs::remove_file(&out);
            // The program's own words, when it had any: "no display server" is worth more to a reader than "failed".
            let reason = outcome.stderr.trim();
            let mut error = ToolError::new(
                EMPTY,
                match reason.is_empty() {
                    true => format!("shot: {} wrote nothing", name),
                    false => format!("shot: {} wrote nothing: {}", name, reason),
                },
            );
            error = error.hint(if reason.is_empty() {
                "on a machine with no display, or a locked screen, there is nothing to capture"
            } else {
                "that is what the capture program said, in its own words"
            });
            return Err(error);
        }
        let (width, height) = png_size(&bytes).unwrap_or((0, 0));
        Ok(json!({
            "path": out.to_string_lossy(),
            "bytes": bytes.len(),
            "width": width,
            "height": height,
            "backend": name,
            "seconds": (outcome.ms as f64 / 1000.0 * 10.0).round() / 10.0,
            "note": "this captured the whole screen, which is everything that was on it, not only the workspace",
        }))
    }

    fn info(&self) -> Result<Value, ToolError> {
        let probe = self.place.root().join(".shot-probe");
        let backend = self.backend(&probe).map(|(name, program, _)| (name, program));
        Ok(json!({
            "backend": backend.as_ref().map(|(name, _)| name.clone()),
            "program": backend.map(|(_, program)| program.to_string_lossy().to_string()),
        }))
    }
}

fn default_name() -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("screen-{}.png", stamp)
}

/// The PowerShell that ends up doing the work on Windows. Written out rather than assembled from pieces so it can be
/// read: a bitmap the size of the primary screen, a copy from the screen onto it, and a png.
fn windows_script(out: &Path) -> String {
    format!(
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
         $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \
         $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height; \
         $g = [System.Drawing.Graphics]::FromImage($bmp); \
         $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); \
         $bmp.Save('{}', [System.Drawing.Imaging.ImageFormat]::Png); \
         $g.Dispose(); $bmp.Dispose()",
        out.to_string_lossy().replace('\'', "''")
    )
}

/// Width and height out of a PNG header, or nothing when the file is not a PNG.
///
/// Worth the twenty lines: a screenshot that "worked" and produced a 0×0 image is a thing an agent will otherwise
/// describe confidently to a person who cannot see it either.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 24 || bytes[..8] != SIGNATURE {
        return None;
    }
    if &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((width, height))
}

impl Tool for Shot {
    fn manifest(&self) -> Manifest {
        Manifest::parse(MANIFEST).expect("the built in manifest is valid")
    }

    fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        match command {
            "screen" => self.screen(args),
            "info" => self.info(),
            other => Err(ToolError::new("px1.tool.unknown_command", format!("shot has no command called {}", other))),
        }
    }
}

fn main() {
    let root = match std::env::args().nth(1) {
        Some(root) => root,
        None => {
            eprintln!("usage: px-shot WORKSPACE");
            std::process::exit(2);
        }
    };
    let place = match Place::new("shot", &root) {
        Ok(place) => place,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(2);
        }
    };
    let mut shot = Shot { place, forced: None };
    let _ = shot.manifest();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if let Err(e) = serve(&mut shot, BufReader::new(stdin.lock()), &mut stdout) {
        eprintln!("px-shot: {}", e);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxtrace_core::tool::Access;

    fn workspace(tag: &str) -> (Place, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("proxtrace-shot-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        (Place::new("shot", &base.to_string_lossy()).unwrap(), base)
    }

    fn args(pairs: &[(&str, Value)]) -> Map<String, Value> {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert(key.to_string(), value.clone());
        }
        map
    }

    /// The smallest real PNG there is: 1×1, and enough for the header parse to be worth testing.
    fn a_png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        bytes
    }

    #[test]
    fn the_manifest_says_the_screen_is_not_part_of_the_folder() {
        let (place, _dir) = workspace("manifest");
        let shot = Shot { place, forced: None };
        let manifest = shot.manifest();
        assert_eq!(manifest.name, "shot");
        assert_eq!(manifest.access, Access::Write);
        assert!(manifest.summary.contains("screen"), "{}", manifest.summary);
        assert_eq!(manifest.commands.len(), 2);
    }

    #[test]
    fn the_dimensions_come_out_of_the_header_and_a_file_that_is_not_a_png_says_nothing() {
        assert_eq!(png_size(&a_png(1920, 1080)), Some((1920, 1080)));
        assert_eq!(png_size(b"not a png at all, not even close"), None);
        assert_eq!(png_size(&[]), None);
    }

    /// A stand-in capture program writes a png, and the answer carries its size, its dimensions and where it went —
    /// without this machine having a screen or any of the real tools.
    #[cfg(unix)]
    #[test]
    fn a_capture_writes_the_file_the_tool_was_asked_for_and_reports_what_it_is() {
        let (place, dir) = workspace("capture");
        let fake = dir.join("fake-capture");
        std::fs::write(&fake, "#!/bin/sh\nprintf '\\211PNG\\r\\n\\032\\n' > \"$1\"\nhead -c 40 /dev/zero >> \"$1\"\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut shot = Shot { place, forced: Some(("fake".to_string(), fake)) };
        let said = shot.call("screen", &args(&[("path", json!("shots/one.png"))])).unwrap();
        assert_eq!(said["backend"], "fake");
        assert!(said["bytes"].as_u64().unwrap() > 8);
        assert!(dir.join("shots/one.png").exists(), "the capture did not land where it was asked");
    }

    /// A capture program that writes nothing is a failure with the program's own words in it, not a successful call
    /// that returns an empty file.
    #[cfg(unix)]
    #[test]
    fn a_capture_that_writes_nothing_is_a_refusal_that_quotes_the_program() {
        let (place, dir) = workspace("empty");
        let fake = dir.join("fake-capture");
        std::fs::write(&fake, "#!/bin/sh\necho 'no display server' >&2\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut shot = Shot { place, forced: Some(("fake".to_string(), fake)) };
        let error = shot.call("screen", &args(&[])).unwrap_err();
        assert_eq!(error.code, EMPTY);
        let said = error.to_json().to_string();
        assert!(said.contains("no display server"), "the program's reason was lost: {}", said);
    }

    #[test]
    fn a_screenshot_asked_for_outside_the_workspace_is_refused() {
        let (place, _dir) = workspace("escape");
        let mut shot = Shot { place, forced: None };
        let error = shot.call("screen", &args(&[("path", json!("../outside.png"))])).unwrap_err();
        assert!(error.code.starts_with("px1.jail."), "{}", error.code);
    }
}
