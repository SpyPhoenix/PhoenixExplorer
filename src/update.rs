//! Looks for a newer release on GitHub. Pressing the notification builds it, installs it and restarts.
use eframe::egui::{self, vec2, Color32, RichText};
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::mpsc, thread};

const VERSION: &str = include_str!("../VERSION.txt");
const REPO: &str = "https://github.com/SpyPhoenix/PhoenixExplorer";

/// Runs under a lock as `sh -c SCRIPT sh <source url> <work folder>`. Everything it prints goes to the log.
const SCRIPT: &str = r#"set -e
exec > "$2/update.log" 2>&1
rm -rf "$2/src" && mkdir -p "$2/src"
curl -fsSL --max-time 900 "$1" -o "$2/release.tar.gz"
tar -xzf "$2/release.tar.gz" -C "$2/src" --strip-components=1 --exclude='*/target'
cd "$2/src"
CARGO_TARGET_DIR="$2/target" sh install.sh
rm -rf "$2/src" "$2/release.tar.gz""#;

/// "v3.0.0" becomes [3, 0, 0].
fn number(version: &str) -> Option<Vec<u64>> {
    let mut n = version.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u64>>>()?;
    n.resize(n.len().max(3), 0);
    Some(n)
}

/// The latest release's tag, if it is newer than this build. Offline or any error just means no.
fn latest() -> Option<String> {
    // /releases/latest redirects to the newest tag, which avoids GitHub's API and its rate limit.
    let url = format!("{REPO}/releases/latest");
    let out = Command::new("curl").args(["-fsSIL", "--max-time", "15", "-o", "/dev/null", "-w", "%{url_effective}", &url]).stdin(Stdio::null()).output().ok()?;
    let tag = String::from_utf8(out.stdout).ok()?.rsplit_once("/releases/tag/")?.1.trim().to_string();
    (number(&tag)? > number(VERSION)?).then_some(tag)
}

fn install(tag: &str) -> Result<(), String> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::sys::home().join(".cache")).join("phoenix-explorer");
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    // Started from the app menu, PATH can miss a rustup install.
    let path = format!("{}:{}", crate::sys::home().join(".cargo/bin").display(), std::env::var("PATH").unwrap_or_default());
    // The lock stops two windows building over each other; -o keeps the restarted service from holding on to it.
    let done = Command::new("flock").args(["-n", "-o", "-E", "75"]).arg(cache.join("lock")).args(["sh", "-c", SCRIPT, "sh"])
        .arg(format!("{REPO}/archive/refs/tags/{tag}.tar.gz")).arg(&cache)
        .env("PATH", path).stdin(Stdio::null()).status().map_err(|e| e.to_string())?;
    match done.code() {
        Some(0) => Ok(()),
        Some(75) => Err("Another window is already updating.".into()),
        _ => Err(format!("Details: {}", cache.join("update.log").display())),
    }
}

enum Card { Hidden, Available(String), Updating(String), Failed(String, String) }
enum Msg { Found(String), Installed(Result<(), String>) }

pub struct Update { card: Card, tx: mpsc::Sender<Msg>, rx: mpsc::Receiver<Msg>, packaged: bool }

impl Update {
    /// Checks in the background and says nothing unless there is something newer.
    pub fn check(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let found = tx.clone();
        thread::spawn(move || if let Some(tag) = latest() { let _ = found.send(Msg::Found(tag)); ctx.request_repaint(); });
        // A copy in /usr belongs to the package manager, so it must not overwrite itself.
        let packaged = std::env::current_exe().is_ok_and(|x| x.starts_with("/usr"));
        Update { card: Card::Hidden, tx, rx, packaged }
    }

    pub fn show(&mut self, ctx: &egui::Context, here: &Path) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Found(tag) => self.card = Card::Available(tag),
                Msg::Installed(Ok(())) => {
                    let _ = Command::new(crate::sys::home().join(".local/bin/phoenix-explorer")).arg(here).spawn();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Msg::Installed(Err(why)) => if let Card::Updating(tag) = &self.card { self.card = Card::Failed(tag.clone(), why); }
            }
        }
        let (title, text) = match &self.card {
            Card::Hidden => return,
            Card::Available(_) if self.packaged => ("New update available!".to_string(), "Update it through the AUR (yay or paru).".to_string()),
            Card::Available(_) => ("New update available!".into(), "Press the notification to update.".into()),
            Card::Updating(tag) => (format!("Updating to {tag}…"), "This takes a few minutes, then Phoenix restarts.".into()),
            Card::Failed(_, why) => ("The update failed".into(), format!("{why}\nPress to try again.")),
        };
        let busy = matches!(self.card, Card::Updating(_));
        let (mut press, mut close) = (false, false);
        egui::Area::new(egui::Id::new("update")).order(egui::Order::Foreground).anchor(egui::Align2::RIGHT_BOTTOM, [-24.0, -24.0]).show(ctx, |ui| {
            egui::Frame::none().fill(crate::SIDE).stroke(egui::Stroke::new(1.0_f32, Color32::from_white_alpha(30))).rounding(14.0).inner_margin(14.0)
                .shadow(egui::Shadow { offset: vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(120) }).show(ui, |ui| {
                    ui.style_mut().interaction.selectable_labels = false;
                    ui.horizontal_top(|ui| {
                        let body = ui.vertical(|ui| {
                            ui.set_width(270.0);
                            ui.label(RichText::new(title).strong().color(Color32::WHITE));
                            ui.label(RichText::new(text).color(crate::MUTED));
                        }).response.interact(egui::Sense::click());
                        press = !busy && body.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                        if !busy {
                            let (r, x) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::click());
                            if x.hovered() { ui.painter().rect_filled(r, 7.0, Color32::from_white_alpha(25)); }
                            crate::icon(ui, "close", r.center(), 12.0, crate::MUTED);
                            close = x.clicked();
                        }
                    });
                });
        });
        if close { self.card = Card::Hidden; }
        if press && !self.packaged {
            let (Card::Available(tag) | Card::Failed(tag, _)) = &self.card else { return };
            let tag = tag.clone();
            self.card = Card::Updating(tag.clone());
            let (done, ctx) = (self.tx.clone(), ctx.clone());
            thread::spawn(move || { let _ = done.send(Msg::Installed(install(&tag))); ctx.request_repaint(); });
        }
    }
}
