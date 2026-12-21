//! The clipboard's image saved to a file: every board box (a message, an answer typed into a
//! Claude dialog field, an assign, a plan comment, a triage note) carries the file's path,
//! which the agent reads with its Read tool, as Claude Code's own paste does. Saved images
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
    std::fs::create_dir_all(dir)?;
    prune(dir, SystemTime::now());
    let path = dir.join(format!("img-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")));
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
        _ => anyhow::bail!("reading the clipboard failed: {}", String::from_utf8_lossy(&out.stderr).trim()),
    }
}

/// Windows PowerShell: stdin's bytes, read as UTF-8 (the console's code page would mangle
/// Cyrillic), set as the clipboard's text.
const SET_TEXT: &str = "$s = [Console]::OpenStandardInput(); $m = New-Object System.IO.MemoryStream; \
    $s.CopyTo($m); Set-Clipboard -Value ([System.Text.Encoding]::UTF8.GetString($m.ToArray()))";

/// Put `text` on the clipboard.
pub fn set_text(text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let mut child = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", SET_TEXT])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot run powershell to write the clipboard: {e}"))?;
    child.stdin.take().expect("piped stdin").write_all(text.as_bytes())?;
    let out = child.wait_with_output()?;
    anyhow::ensure!(
        out.status.success(),
        "writing the clipboard failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

/// Remove `img-*.png` files older than `KEEP` (a copied image file used as it is is not ours
/// and never lives here).
pub fn prune(dir: &Path, now: SystemTime) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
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
    fn prune_removes_only_old_saved_images() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["img-a.png", "img-b.png", "other.png"] {
            std::fs::write(dir.path().join(n), b"x").unwrap();
        }
        prune(dir.path(), SystemTime::now());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3, "fresh files stay");
        prune(dir.path(), SystemTime::now() + KEEP + Duration::from_secs(60));
        let left: Vec<String> =
            std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
        assert_eq!(left, vec!["other.png".to_string()]);
    }

    /// Touches the real clipboard: run by hand (`cargo test --lib clipboard -- --ignored`).
    #[test]
    #[ignore]
    fn saves_a_bitmap_from_the_clipboard() {
        let ps = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
                  $b = New-Object System.Drawing.Bitmap 8,8; \
                  [System.Windows.Forms.Clipboard]::SetImage($b)";
        assert!(Command::new("powershell").args(["-NoProfile", "-STA", "-Command", ps]).status().unwrap().success());
        let dir = tempfile::tempdir().unwrap();
        let p = save_image(dir.path()).unwrap();
        assert!(p.starts_with(dir.path()) && p.is_file(), "{p:?}");
        let bytes = std::fs::read(&p).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
        let ps = "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Clipboard]::SetText('hi')";
        assert!(Command::new("powershell").args(["-NoProfile", "-STA", "-Command", ps]).status().unwrap().success());
        assert!(save_image(dir.path()).unwrap_err().to_string().contains("no image"));
    }
}
