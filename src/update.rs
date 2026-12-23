use eframe::egui::{self, vec2, Color32, RichText};
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::mpsc, thread};

const VERSION: &str = include_str!("../VERSION.txt");
const REPO: &str = "https://github.com/SpyPhoenix/PhoenixExplorer";

const SCRIPT: &str = r#"set -e
exec > "$2/update.log" 2>&1
rm -rf "$2/src" && mkdir -p "$2/src"
curl -fsSL --max-time 900 "$1" -o "$2/release.tar.gz"
tar -xzf "$2/release.tar.gz" -C "$2/src" --strip-components=1 --exclude='*/target'
cd "$2/src"
CARGO_TARGET_DIR="$2/target" sh install.sh
rm -rf "$2/src" "$2/release.tar.gz""#;

fn number(version: &str) -> Option<Vec<u64>> {
    let mut n = version.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u64>>>()?;
    n.resize(n.len().max(3), 0);
    Some(n)
}

fn latest() -> Result<Option<String>, ()> {
    let url = format!("{REPO}/releases/latest");
    let out = Command::new("curl").args(["-fsSIL", "--connect-timeout", "8", "--max-time", "15", "-o", "/dev/null", "-w", "%{url_effective}", &url]).stdin(Stdio::null()).output().map_err(|_| ())?;
    if !out.status.success() { return Err(()); }
    let to = String::from_utf8_lossy(&out.stdout);
    let tag = to.rsplit_once("/releases/tag/").map(|(_, tag)| tag.trim().to_string());
    Ok(tag.filter(|tag| matches!((number(tag), number(VERSION)), (Some(theirs), Some(ours)) if theirs > ours)))
}

fn install(tag: &str) -> Result<(), String> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::sys::home().join(".cache")).join("phoenix-explorer");
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let path = format!("{}:{}", crate::sys::home().join(".cargo/bin").display(), std::env::var("PATH").unwrap_or_default());
    let done = Command::new("flock").args(["-n", "-o", "-E", "75"]).arg(cache.join("lock")).args(["sh", "-c", SCRIPT, "sh"])
        .arg(format!("{REPO}/archive/refs/tags/{tag}.tar.gz")).arg(&cache)
        .env("PATH", path).stdin(Stdio::null()).status().map_err(|e| e.to_string())?;
    match done.code() {
        Some(0) => Ok(()),
        Some(75) => Err("Another window is already updating.".into()),
        _ => Err(format!("Details: {}", cache.join("update.log").display())),
    }
}

enum Check { Running, Latest, Newer(String), Failed }
enum Install { Idle, Running(String), Failed(String) }
enum Msg { Checked(Result<Option<String>, ()>, bool), Installed(Result<(), String>) }

pub struct Update { check: Check, install: Install, card: bool, pub open: bool, tx: mpsc::Sender<Msg>, rx: mpsc::Receiver<Msg>, packaged: bool }

impl Update {
    pub fn check(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let packaged = std::env::current_exe().is_ok_and(|x| x.starts_with("/usr"));
        let mut update = Update { check: Check::Latest, install: Install::Idle, card: false, open: false, tx, rx, packaged };
        update.look(&ctx, true);
        update
    }

    fn look(&mut self, ctx: &egui::Context, at_start: bool) {
        self.check = Check::Running;
        let (done, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || { let _ = done.send(Msg::Checked(latest(), at_start)); ctx.request_repaint(); });
    }

    pub fn open(&mut self, ctx: &egui::Context) {
        self.open = true;
        if !matches!(self.check, Check::Running | Check::Newer(_)) { self.look(ctx, false); }
    }

    fn start(&mut self, ctx: &egui::Context) {
        let Check::Newer(tag) = &self.check else { return };
        if self.packaged || matches!(self.install, Install::Running(_)) { return; }
        let tag = tag.clone();
        self.install = Install::Running(tag.clone());
        let (done, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || { let _ = done.send(Msg::Installed(install(&tag))); ctx.request_repaint(); });
    }

    pub fn show(&mut self, ctx: &egui::Context, here: &Path, since: f64) -> bool {
        let mut offline = false;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Checked(result, at_start) => self.check = match result {
                    Ok(Some(tag)) => { self.card |= at_start; Check::Newer(tag) }
                    Ok(None) => Check::Latest,
                    Err(()) => { offline |= at_start; Check::Failed }
                },
                Msg::Installed(Ok(())) => {
                    let _ = Command::new(crate::sys::home().join(".local/bin/phoenix-explorer")).arg(here).spawn();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Msg::Installed(Err(why)) => self.install = Install::Failed(why),
            }
        }
        if self.open { self.panel(ctx, since); } else if self.card { self.notification(ctx); }
        offline
    }

    fn panel(&mut self, ctx: &egui::Context, since: f64) {
        let (mut close, mut again, mut go) = (false, false, false);
        let note = |ui: &mut egui::Ui, text: String| { ui.label(RichText::new(text).color(crate::MUTED)); };
        let outside = crate::modal(ctx, since, "version", |ui| {
            crate::title(ui, "Version");
            ui.label(RichText::new(format!("You're on {}", VERSION.trim())).color(Color32::WHITE));
            match (&self.install, &self.check) {
                (Install::Running(tag), _) => {
                    note(ui, format!("Updating to {tag}. This takes a few minutes, then Phoenix restarts."));
                    ui.spinner();
                }
                (Install::Failed(why), _) => {
                    note(ui, format!("The update failed. {why}"));
                    go = crate::primary(ui, "Try again", true);
                }
                (_, Check::Running) => { ui.horizontal(|ui| { ui.spinner(); note(ui, "Checking for updates…".into()); }); }
                (_, Check::Latest) => note(ui, "Phoenix Explorer is up to date.".into()),
                (_, Check::Newer(tag)) if self.packaged => note(ui, format!("{tag} is available. Update it through the AUR (yay or paru).")),
                (_, Check::Newer(tag)) => {
                    note(ui, format!("{tag} is available."));
                    go = crate::primary(ui, "Update now", true);
                }
                (_, Check::Failed) => {
                    note(ui, "Version checking for updates failed. Please connect to the internet and press try again.".into());
                    again = crate::primary(ui, "Try again", true);
                }
            }
            close = ui.button("Close").clicked();
        });
        if close || outside { self.open = false; }
        if again { self.look(ctx, false); }
        if go { self.start(ctx); }
    }

    fn notification(&mut self, ctx: &egui::Context) {
        let (title, text) = match (&self.install, &self.check) {
            (Install::Running(tag), _) => (format!("Updating to {tag}…"), "This takes a few minutes, then Phoenix restarts.".to_string()),
            (Install::Failed(why), _) => ("The update failed".into(), format!("{why}\nPress to try again.")),
            (_, Check::Newer(_)) if self.packaged => ("New update available!".into(), "Update it through the AUR (yay or paru).".into()),
            (_, Check::Newer(_)) => ("New update available!".into(), "Press the notification to update.".into()),
            _ => return,
        };
        let busy = matches!(self.install, Install::Running(_));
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
        if close { self.card = false; }
        if press { self.start(ctx); }
    }
}
