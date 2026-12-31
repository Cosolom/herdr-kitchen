//! The clipboard's image saved to a file: every board box (a message, an answer typed into a
//! Claude dialog field, an assign, a plan comment, a triage note) carries the file's path,
//! which the agent reads with its Read tool, as Claude Code's own paste does (Windows:
//! PowerShell; macOS: `pbcopy` / `pngpaste`; Linux: `wl-clipboard` or `xclip`). Saved images
//! live in `<state>/images` and are removed after `KEEP`: on each save and by the bus hourly.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

/// Saved images older than this are removed (an agent reads one when it gets the text; a
/// queued or drafted text waits hours, not weeks).
pub const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

/// Where the board saves clipboard images.
pub fn images_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("images")
}

/// Exit code of the script when the clipboard holds no image.
const NO_IMAGE: i32 = 3;

/// Windows PowerShell (STA, as the clipboard needs): the clipboard's bitmap saved as PNG to
/// `$env:KITCHEN_IMG`, or a single copied image file's path printed as it is.
const SCRIPT: &str = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
    $c = [System.Windows.Forms.Clipboard]; \
    if ($c::ContainsImage()) { $c::GetImage().Save($env:KITCHEN_IMG, [System.Drawing.Imaging.ImageFormat]::Png); exit 0 }; \
    if ($c::ContainsFileDropList()) { $f = @($c::GetFileDropList()); \
      if ($f.Count -eq 1 -and $f[0] -match '\\.(png|jpe?g|gif|webp|bmp)$') { Write-Output $f[0]; exit 0 } }; \
    exit 3";

/// Save the clipboard's image under `dir` (`img-<time>.png`) and return its path; a copied
/// image file is returned as it is, not copied.
pub fn save_image(dir: &Path) -> anyhow::Result<PathBuf> {
    save_image_with(tool()?, dir, None)
}

/// The program that reaches the clipboard on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    /// Windows PowerShell (`System.Windows.Forms.Clipboard`).
    PowerShell,
    /// `pbcopy` for text, `pngpaste` for an image (macOS).
    Mac,
    /// `wl-copy` / `wl-paste` (Wayland, package `wl-clipboard`).
    WlClipboard,
    /// `xclip` (X11).
    Xclip,
}

/// The tool for `os` (`std::env::consts::OS`); on Linux Wayland goes first, else X11, else none.
fn pick(os: &str, wayland: bool, x11: bool) -> Option<Tool> {
    match os {
        "windows" => Some(Tool::PowerShell),
        "macos" => Some(Tool::Mac),
        _ if wayland => Some(Tool::WlClipboard),
        _ if x11 => Some(Tool::Xclip),
        _ => None,
    }
}

fn tool() -> anyhow::Result<Tool> {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    pick(std::env::consts::OS, set("WAYLAND_DISPLAY"), set("DISPLAY"))
        .ok_or_else(|| anyhow::anyhow!("no clipboard: neither WAYLAND_DISPLAY nor DISPLAY is set"))
}

/// A command of `tool`, with `path` as its PATH when given (tests).
fn cmd(program: &str, path: Option<&str>) -> Command {
    let mut c = Command::new(program);
    if let Some(p) = path {
        c.env("PATH", p);
    }
    c
}

/// What to install when the tool is missing.
fn missing(program: &str, e: std::io::Error) -> anyhow::Error {
    let hint = match program {
        "wl-paste" | "wl-copy" => " (install the wl-clipboard package)",
        "xclip" => " (install xclip)",
        "pngpaste" => " (brew install pngpaste)",
        _ => "",
    };
    anyhow::anyhow!("cannot run {program} to reach the clipboard{hint}: {e}")
}

/// Run `program args`, its stdout as bytes; a failed exit is an error with its stderr.
fn output(program: &str, args: &[&str], path: Option<&str>) -> anyhow::Result<Vec<u8>> {
    let out = cmd(program, path)
        .args(args)
        .output()
        .map_err(|e| missing(program, e))?;
    anyhow::ensure!(
        out.status.success(),
        "reading the clipboard failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(out.stdout)
}

fn save_image_with(tool: Tool, dir: &Path, path_env: Option<&str>) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    prune(dir, SystemTime::now());
    let path = dir.join(format!(
        "img-{}.png",
        chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
    ));
    // Linux: list the clipboard's types, then fetch its PNG.
    let (program, list, fetch): (&str, &[&str], &[&str]) = match tool {
        Tool::PowerShell => return save_image_windows(&path),
        Tool::Mac => {
            let out = cmd("pngpaste", path_env)
                .arg(&path)
                .output()
                .map_err(|e| missing("pngpaste", e))?;
            anyhow::ensure!(
                out.status.success() && path.is_file(),
                "no image in the clipboard"
            );
            return Ok(path);
        }
        Tool::WlClipboard => (
            "wl-paste",
            &["--list-types"],
            &["--no-newline", "--type", "image/png"],
        ),
        Tool::Xclip => (
            "xclip",
            &["-selection", "clipboard", "-t", "TARGETS", "-o"],
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        ),
    };
    // An empty clipboard makes the list fail: that too is "no image".
    let types = output(program, list, path_env).unwrap_or_default();
    if !String::from_utf8_lossy(&types)
        .lines()
        .any(|l| l.trim() == "image/png")
    {
        anyhow::bail!("no image in the clipboard");
    }
    let png = output(program, fetch, path_env)?;
    anyhow::ensure!(!png.is_empty(), "the clipboard's image was empty");
    std::fs::write(&path, png)?;
    Ok(path)
}

fn save_image_windows(path: &Path) -> anyhow::Result<PathBuf> {
    let path = path.to_path_buf();
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", SCRIPT])
        .env("KITCHEN_IMG", &path)
        .output()
        .map_err(|e| anyhow::anyhow!("cannot run powershell to read the clipboard: {e}"))?;
    match out.status.code() {
        Some(0) => {
            let printed = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !printed.is_empty() {
                return Ok(PathBuf::from(printed));
            }
            anyhow::ensure!(path.is_file(), "the clipboard's image was not saved");
            Ok(path)
        }
        Some(NO_IMAGE) => anyhow::bail!("no image in the clipboard"),
        _ => anyhow::bail!(
            "reading the clipboard failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

/// Windows PowerShell: stdin's bytes, read as UTF-8 (the console's code page would mangle
/// Cyrillic), set as the clipboard's text.
const SET_TEXT: &str = "$s = [Console]::OpenStandardInput(); $m = New-Object System.IO.MemoryStream; \
    $s.CopyTo($m); Set-Clipboard -Value ([System.Text.Encoding]::UTF8.GetString($m.ToArray()))";

/// Put `text` on the clipboard.
pub fn set_text(text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let backend = tool()?;
    let (program, args): (&str, &[&str]) = match backend {
        Tool::PowerShell => (
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-Command",
                SET_TEXT,
            ],
        ),
        Tool::Mac => ("pbcopy", &[]),
        Tool::WlClipboard => ("wl-copy", &[]),
        Tool::Xclip => ("xclip", &["-selection", "clipboard", "-i"]),
    };
    // Linux clipboard owners fork after accepting the text. Their serving process may
    // keep stderr open until another application replaces the selection.
    let stderr = match backend {
        Tool::WlClipboard | Tool::Xclip => std::process::Stdio::null(),
        _ => std::process::Stdio::piped(),
    };
    let mut child = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(stderr)
        .spawn()
        .map_err(|e| missing(program, e))?;
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(text.as_bytes())?;
    let out = child.wait_with_output()?;
    anyhow::ensure!(
        out.status.success(),
        "{program} failed to write the clipboard ({}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

/// Remove `img-*.png` files older than `KEEP` (a copied image file used as it is is not ours
/// and never lives here).
/// Saved images that `texts` name (answers not yet delivered) are marked as new, so `prune`
/// keeps them however long their answer waits.
pub fn keep_named(dir: &Path, texts: &[String], now: SystemTime) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("img-")
            && texts.iter().any(|t| t.contains(&name))
            && let Ok(f) = std::fs::File::options().write(true).open(e.path())
        {
            let _ = f.set_modified(now);
        }
    }
}

pub fn prune(dir: &Path, now: SystemTime) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("img-") && name.ends_with(".png")) {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > KEEP);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_keeps_an_image_of_an_undelivered_answer() {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("img-1.png");
        std::fs::write(&img, b"png").unwrap();
        let later = SystemTime::now() + KEEP + Duration::from_secs(60);
        keep_named(
            dir.path(),
            &[format!(
                "Answer to #3 (Which?): this [image: {}]",
                img.display()
            )],
            later,
        );
        prune(dir.path(), later);
        assert!(img.exists());
    }

    #[test]
    fn prune_removes_only_old_saved_images() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["img-a.png", "img-b.png", "other.png"] {
            std::fs::write(dir.path().join(n), b"x").unwrap();
        }
        prune(dir.path(), SystemTime::now());
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            3,
            "fresh files stay"
        );
        prune(
            dir.path(),
            SystemTime::now() + KEEP + Duration::from_secs(60),
        );
        let left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into())
            .collect();
        assert_eq!(left, vec!["other.png".to_string()]);
    }

    #[test]
    fn the_tool_follows_the_os_and_the_display() {
        assert_eq!(pick("windows", false, false), Some(Tool::PowerShell));
        assert_eq!(pick("macos", false, false), Some(Tool::Mac));
        assert_eq!(
            pick("linux", true, true),
            Some(Tool::WlClipboard),
            "Wayland first, even with XWayland"
        );
        assert_eq!(pick("linux", false, true), Some(Tool::Xclip));
        assert_eq!(
            pick("linux", false, false),
            None,
            "no display: no clipboard"
        );
    }

    /// A stub `wl-paste` on PATH: the image is saved from its PNG output, a text-only
    /// clipboard reads "no image".
    #[cfg(unix)]
    #[test]
    fn wayland_image_is_saved_from_wl_paste() {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        let types = bin.path().join("types");
        let stub = bin.path().join("wl-paste");
        std::fs::write(
            &stub,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --list-types ]; then cat '{}'; else printf '\\211PNGdata'; fi\n",
                types.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            bin.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(&types, "text/plain\nimage/png\n").unwrap();
        let p = save_image_with(Tool::WlClipboard, dir.path(), Some(&path)).unwrap();
        assert_eq!(&std::fs::read(&p).unwrap()[1..4], b"PNG");
        std::fs::write(&types, "text/plain\n").unwrap();
        let err = save_image_with(Tool::WlClipboard, dir.path(), Some(&path))
            .unwrap_err()
            .to_string();
        assert!(err.contains("no image"), "{err}");
    }

    /// Touches the real clipboard: run by hand (`cargo test --lib clipboard -- --ignored`).
    #[test]
    #[ignore]
    fn saves_a_bitmap_from_the_clipboard() {
        let ps = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
                  $b = New-Object System.Drawing.Bitmap 8,8; \
                  [System.Windows.Forms.Clipboard]::SetImage($b)";
        assert!(
            Command::new("powershell")
                .args(["-NoProfile", "-STA", "-Command", ps])
                .status()
                .unwrap()
                .success()
        );
        let dir = tempfile::tempdir().unwrap();
        let p = save_image(dir.path()).unwrap();
        assert!(p.starts_with(dir.path()) && p.is_file(), "{p:?}");
        let bytes = std::fs::read(&p).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
        let ps = "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Clipboard]::SetText('hi')";
        assert!(
            Command::new("powershell")
                .args(["-NoProfile", "-STA", "-Command", ps])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            save_image(dir.path())
                .unwrap_err()
                .to_string()
                .contains("no image")
        );
    }
}
