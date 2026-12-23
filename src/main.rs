mod sys;
mod viewer;
mod player;
mod picker;
mod archive;
mod update;
mod portal;
use eframe::egui::{self, vec2, Color32, RichText};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, process::Command, sync::{atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}, mpsc, Arc}, time::Instant};

static ACCENT_ID: AtomicUsize = AtomicUsize::new(0);
static ANIM: AtomicBool = AtomicBool::new(true);
const ACCENTS: [(&str, [u8; 3]); 6] = [("Blue", [0x59, 0x97, 0xff]), ("Violet", [0x9b, 0x7b, 0xff]), ("Green", [0x4c, 0xc2, 0x8a]), ("Orange", [0xff, 0x9a, 0x4a]), ("Pink", [0xff, 0x6e, 0xb0]), ("Red", [0xff, 0x5f, 0x6a])];
fn blue() -> Color32 { let c = ACCENTS[ACCENT_ID.load(Relaxed).min(5)].1; Color32::from_rgb(c[0], c[1], c[2]) }
fn deep() -> Color32 { let [r, g, b, _] = blue().to_array(); Color32::from_rgb((r as f32 * 0.68) as u8, (g as f32 * 0.68) as u8, (b as f32 * 0.68) as u8) }
/// Animation length, or 0 when animations are switched off.
fn anim(x: f32) -> f32 { if ANIM.load(Relaxed) { x } else { 0.0 } }
const LOGO: &[u8] = include_bytes!("../assets/PhoenixExplorerLogo.png");
const MAC: &[u8] = include_bytes!("../assets/PhoenixExplorerMac.png");

enum Act { Go(PathBuf), Back, Forward, Accept, Open(PathBuf), NewTab, CloseTab(usize), Reload, Run(&'static str, Vec<String>), Ask(Ask, PathBuf, String), Unpin(usize), Switch(usize), Select(PathBuf, egui::Modifiers), Deselect, Extract(Vec<PathBuf>, PathBuf), Compress(Vec<PathBuf>, &'static str), Typed(String) }
#[derive(Clone, Copy, PartialEq)]
enum Ask { Rename, Move, Copy, With, Shortcut, Folder, File, Extract }

struct Item { path: PathBuf, name: String, dir: bool, size: u64, modified: std::time::SystemTime }
#[derive(Clone)]
struct Toast { icon: &'static str, body: String, undo: Option<(usize, String, PathBuf)>, at: Instant }
/// A finished archive job: what was done, and the new path or why it failed.
type Done = (&'static str, Result<PathBuf, String>);
struct App {
    path_edit: Option<String>, path_focus: bool, update: Option<update::Update>,
    jobs: (mpsc::Sender<Done>, mpsc::Receiver<Done>), busy: usize, working: &'static str, started_in: PathBuf, made: Vec<(&'static str, PathBuf)>, job_error: Option<String>,
    tabs: Vec<(PathBuf, Vec<PathBuf>, Vec<PathBuf>)>, pick: Option<picker::Pick>, tab: usize, items: Vec<Item>,
    search: String, status: String, hidden: bool, list: bool, zoom: f32, mac: bool, settings: bool,
    shortcuts: Vec<(String, PathBuf)>, confirm: Option<usize>, toast: Option<Toast>,
    sel: Vec<PathBuf>, reveal_frames: u8, scroll_top: bool, sort: u8, desc: bool, folders_first: bool, previews: bool, single: bool, animations: bool, modal_t: f64, nav_at: f64, dialog: Option<(Ask, PathBuf, String, String)>,
    drives: Vec<sys::Drive>, usb: Vec<String>, polled: Instant,
    thumbs: HashMap<PathBuf, Option<egui::TextureHandle>>,
    req: mpsc::Sender<PathBuf>, res: mpsc::Receiver<(PathBuf, Option<egui::ColorImage>)>,
}

fn ext(p: &Path) -> String { p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }
fn kind(p: &Path) -> &'static str {
    match ext(p).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "svgz" => "image",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "video",
        "mp3" | "flac" | "wav" | "ogg" | "m4a" => "audio",
        "zip" | "7z" | "rar" => "zip",
        "tar" | "gz" | "xz" | "zst" | "bz2" | "tgz" => "tar",
        "rs" | "py" | "js" | "html" | "css" | "c" | "sh" | "json" | "toml" => "code",
        "pdf" => "pdf",
        "iso" | "img" => "disc",
        _ => "file",
    }
}
fn svg_bytes(k: &str) -> &'static [u8] {
    macro_rules! icons { ($($n:literal)*) => { match k { $($n => include_bytes!(concat!("../assets/icons/", $n, ".svg")).as_slice(),)* _ => include_bytes!("../assets/icons/file.svg").as_slice() } } }
    icons!("folder" "folder-documents" "folder-downloads" "folder-music" "folder-pictures" "folder-videos" "zip" "tar" "audio" "video" "image" "code" "pdf" "disc" "home" "documents" "downloads" "music" "pictures" "videos" "trash" "plus" "search" "copy" "drive" "usb" "settings" "pin" "left" "right" "minus" "fit" "rotate-left" "rotate-right" "close" "play" "pause" "prev" "next" "rewind" "forward" "volume" "mute" "loop")
}
/// egui caches an SVG at the first size it sees, so icons are drawn here at their exact pixel size instead.
fn raster(ctx: &egui::Context, name: &str, px: u32) -> egui::TextureHandle {
    use resvg::{tiny_skia, usvg};
    type Cache = Arc<std::sync::Mutex<HashMap<(String, u32), egui::TextureHandle>>>;
    let cache: Cache = ctx.data_mut(|d| d.get_temp_mut_or_insert_with(egui::Id::new("icon-cache"), Cache::default).clone());
    let mut c = cache.lock().unwrap();
    if c.len() > 300 { c.clear(); }
    c.entry((name.to_string(), px)).or_insert_with(|| {
        let tree = usvg::Tree::from_data(svg_bytes(name), &usvg::Options::default()).expect("bundled icon");
        let k = px as f32 / tree.size().width().max(tree.size().height());
        let mut pm = tiny_skia::Pixmap::new(px, px).unwrap();
        resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
        ctx.load_texture(format!("icon-{name}-{px}"), egui::ColorImage::from_rgba_premultiplied([px as usize; 2], pm.data()), egui::TextureOptions::LINEAR)
    }).clone()
}
const MUTED: Color32 = Color32::from_rgb(0x9a, 0xa0, 0xad);
const SIDE: Color32 = Color32::from_rgb(0x15, 0x16, 0x1a);
const RAISED: Color32 = Color32::from_rgb(0x26, 0x28, 0x2e);
/// Aligns a rect to whole physical pixels so images stay sharp.
fn snap(ui: &egui::Ui, r: egui::Rect) -> egui::Rect {
    let p = ui.ctx().pixels_per_point();
    let q = |v: f32| (v * p).round() / p;
    egui::Rect::from_min_size(egui::pos2(q(r.min.x), q(r.min.y)), vec2(q(r.width()).max(1.0 / p), q(r.height()).max(1.0 / p)))
}
fn icon(ui: &mut egui::Ui, name: &str, center: egui::Pos2, size: f32, tint: Color32) {
    let r = snap(ui, egui::Rect::from_center_size(center, vec2(size, size)));
    let tex = raster(ui.ctx(), name, (r.width() * ui.ctx().pixels_per_point()).round().max(1.0) as u32);
    egui::Image::new(&tex).tint(tint).paint_at(ui, r);
}
fn row(ui: &mut egui::Ui, ic: &str, label: &str, on: bool) -> egui::Response { row_ex(ui, ic, label, on, false).0 }
/// Sidebar row. With `closable` it ends in an X, and the bool says the X was clicked.
fn row_ex(ui: &mut egui::Ui, ic: &str, label: &str, on: bool, closable: bool) -> (egui::Response, bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), egui::Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), anim(0.12));
    let o = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, anim(0.2));
    if h > 0.0 { ui.painter().rect_filled(r, 10.0, RAISED.gamma_multiply(h)); }
    if o > 0.0 { ui.painter().rect_filled(r, 10.0, blue().gamma_multiply(0.18 * o)); }
    icon(ui, ic, egui::pos2(r.left() + 22.0, r.center().y), 19.0, if on { blue() } else { MUTED });
    let font = egui::FontId::proportional(14.5);
    let text = fit(ui, label, font.clone(), r.width() - 52.0 - if closable { 30.0 } else { 0.0 }, 1);
    ui.painter().text(egui::pos2(r.left() + 44.0, r.center().y), egui::Align2::LEFT_CENTER, text, font, if on { Color32::WHITE } else { Color32::from_gray(205) });
    let mut hit = false;
    if closable {
        let x = egui::Rect::from_center_size(egui::pos2(r.right() - 20.0, r.center().y), vec2(24.0, 24.0));
        let over = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| x.contains(p));
        if over { ui.painter().rect_filled(x, 7.0, Color32::from_white_alpha(32)); }
        icon(ui, "close", x.center(), 12.0, if over { Color32::WHITE } else { Color32::from_gray(110) });
        hit = over && resp.clicked();
    }
    (resp, hit)
}
/// Centred card over a dimmed window. Returns true on Esc or a click outside.
fn modal(ctx: &egui::Context, since: f64, id: &str, add: impl FnOnce(&mut egui::Ui)) -> bool {
    let screen = ctx.screen_rect();
    let t = if anim(1.0) > 0.0 { (((ctx.input(|i| i.time) - since) / 0.18) as f32).clamp(0.0, 1.0) } else { 1.0 };
    if t < 1.0 { ctx.request_repaint(); }
    let e = 1.0 - (1.0 - t).powi(3);
    let back = egui::Area::new(egui::Id::new("dim")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        let r = ui.allocate_response(screen.size(), egui::Sense::click());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha((170.0 * e) as u8));
        r
    }).inner;
    egui::Area::new(egui::Id::new(id)).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, 16.0 * (1.0 - e)]).show(ctx, |ui| {
        ui.set_opacity(e);
        egui::Frame::none().fill(SIDE).stroke(egui::Stroke::new(1.0_f32, RAISED)).rounding(16.0).inner_margin(24.0).show(ui, |ui| {
            ui.set_width(400.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            add(ui);
        });
    });
    back.clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape))
}
fn title(ui: &mut egui::Ui, text: &str) { ui.label(RichText::new(text).size(20.0).strong().color(Color32::WHITE)); ui.add_space(6.0); }
fn field(ui: &mut egui::Ui, value: &mut String, hint: &str) -> egui::Response {
    egui::Frame::none().fill(RAISED).rounding(10.0).inner_margin(10.0).show(ui, |ui| {
        ui.add(egui::TextEdit::singleline(value).hint_text(hint).frame(false).desired_width(f32::INFINITY))
    }).inner
}
fn primary(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    ui.add_enabled(enabled, egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(deep()).min_size(vec2(100.0, 34.0))).clicked()
}
fn toggle(ui: &mut egui::Ui, on: &mut bool, name: &str, hint: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), egui::Sense::click());
    if resp.clicked() { *on = !*on; }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let p = ui.painter();
    p.text(r.left_top() + vec2(0.0, 5.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(14.5), Color32::WHITE);
    p.text(r.left_bottom() - vec2(0.0, 4.0), egui::Align2::LEFT_BOTTOM, hint, egui::FontId::proportional(12.0), MUTED);
    let track = egui::Rect::from_min_size(egui::pos2(r.right() - 42.0, r.center().y - 12.0), vec2(42.0, 24.0));
    p.rect_filled(track, 12.0, if *on { deep() } else { RAISED });
    p.circle_filled(egui::pos2(track.left() + 12.0 + 18.0 * t, track.center().y), 9.0, Color32::WHITE);
    resp.clicked()
}
/// Shortens a name to fit, keeping the extension: "very long na….png".
fn fit(ui: &egui::Ui, name: &str, font: egui::FontId, width: f32, rows: usize) -> String {
    let fits = |t: &str| {
        let mut j = egui::text::LayoutJob::simple(t.into(), font.clone(), Color32::WHITE, width);
        j.wrap.max_rows = rows; j.wrap.break_anywhere = true;
        !ui.fonts(|f| f.layout_job(j)).elided
    };
    if fits(name) { return name.into(); }
    let mut cut = name.rfind('.').filter(|&i| i > 0 && name.len() - i <= 8).unwrap_or(name.len());
    if name[..cut].ends_with(".tar") { cut -= 4; }
    let (stem, ext): (Vec<char>, &str) = (name[..cut].chars().collect(), &name[cut..]);
    let make = |n: usize| format!("{}…{ext}", stem[..n].iter().collect::<String>());
    let (mut lo, mut hi) = (0, stem.len());
    while lo < hi { let mid = (lo + hi + 1) / 2; if fits(&make(mid)) { lo = mid } else { hi = mid - 1 } }
    make(lo)
}
fn bytes(n: u64) -> String {
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1000.0 && u < 4 { v /= 1000.0; u += 1; }
    if u == 0 { format!("{n} B") } else { format!("{v:.1} {}", ["B", "KB", "MB", "GB", "TB"][u]) }
}
fn is_svg(p: &Path) -> bool { matches!(ext(p).as_str(), "svg" | "svgz") }
fn svg_image(p: &Path, side: f32) -> Result<image::DynamicImage, String> {
    use resvg::{tiny_skia, usvg};
    static FONTS: std::sync::OnceLock<Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    let mut o = usvg::Options { resources_dir: p.parent().map(Into::into), ..Default::default() };
    o.fontdb = FONTS.get_or_init(|| { let mut db = usvg::fontdb::Database::new(); db.load_system_fonts(); Arc::new(db) }).clone();
    let tree = usvg::Tree::from_data(&fs::read(p).map_err(|e| e.to_string())?, &o).map_err(|e| e.to_string())?;
    let k = side / tree.size().width().max(tree.size().height());
    let mut pm = tiny_skia::Pixmap::new((tree.size().width() * k).ceil() as u32, (tree.size().height() * k).ceil() as u32).ok_or("This SVG is empty")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    let data = pm.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    image::RgbaImage::from_raw(pm.width(), pm.height(), data).map(Into::into).ok_or("This SVG is empty".into())
}
fn thumb(p: &Path) -> Option<egui::ColorImage> {
    let img = if kind(p) == "video" {
        let o = Command::new("ffmpeg").args(["-v", "quiet", "-i"]).arg(p).args(["-vf", "thumbnail,scale=256:-1", "-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"]).output().ok()?;
        image::load_from_memory(&o.stdout).ok()?
    } else if is_svg(p) { svg_image(p, 256.0).ok()? } else { image::open(p).ok()? };
    let t = img.resize(160, 160, image::imageops::FilterType::Lanczos3).to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([t.width() as usize, t.height() as usize], &t))
}
fn icon_data(mac: bool) -> Arc<egui::IconData> { Arc::new(eframe::icon_data::from_png_bytes(if mac { MAC } else { LOGO }).unwrap()) }
fn trash(paths: &[PathBuf]) -> Vec<String> { ["trash".into(), "--".into()].into_iter().chain(paths.iter().map(|p| s(p))).collect() }
fn config() -> PathBuf { sys::home().join(".config/phoenix-explorer/config") }
fn s(p: &Path) -> String { p.to_string_lossy().into_owned() }

impl App {
    fn new(ctx: &egui::Context, start: PathBuf) -> Self {
        let (req, rx) = mpsc::channel::<PathBuf>();
        let (tx, res) = mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || for p in rx { let t = thumb(&p); let _ = tx.send((p, t)); c.request_repaint(); });
        let mut a = App { update: None, path_edit: None, path_focus: false, jobs: mpsc::channel(), busy: 0, working: "", started_in: PathBuf::new(), made: vec![], job_error: None, tabs: vec![(start, vec![], vec![])], pick: None, tab: 0, items: vec![], search: String::new(), status: String::new(),
            hidden: false, list: false, zoom: 1.0, mac: false, settings: false, shortcuts: vec![], confirm: None, toast: None, sel: vec![], reveal_frames: 0, scroll_top: false, sort: 0, desc: false, folders_first: true, previews: true, single: false, animations: true, modal_t: -1.0, nav_at: -1.0, dialog: None,
            drives: sys::drives(), usb: sys::usb(), polled: Instant::now(), thumbs: HashMap::new(), req, res };
        for l in fs::read_to_string(config()).unwrap_or_default().lines() {
            let f: Vec<&str> = l.split('\t').collect();
            match f[..] { ["mac", v] => a.mac = v == "true", ["list", v] => a.list = v == "true", ["hidden", v] => a.hidden = v == "true",
                ["zoom", v] => a.zoom = v.parse().unwrap_or(1.0), ["sort", v] => a.sort = v.parse().unwrap_or(0), ["desc", v] => a.desc = v == "true",
                ["folders", v] => a.folders_first = v == "true", ["previews", v] => a.previews = v == "true", ["single", v] => a.single = v == "true",
                ["anim", v] => { a.animations = v == "true"; ANIM.store(a.animations, Relaxed) } ["short", n, p] => a.shortcuts.push((n.into(), p.into())), _ => {} }
        }
        a.reload();
        a
    }
    fn save_config(&self) {
        let mut t = format!("mac\t{}\nlist\t{}\nhidden\t{}\nzoom\t{}\nsort\t{}\ndesc\t{}\nfolders\t{}\npreviews\t{}\nsingle\t{}\nanim\t{}\naccent\t{}\n", self.mac, self.list, self.hidden, self.zoom, self.sort, self.desc, self.folders_first, self.previews, self.single, self.animations, ACCENT_ID.load(Relaxed));
        for (n, p) in &self.shortcuts { t += &format!("short\t{n}\t{}\n", s(p)); }
        let _ = fs::create_dir_all(config().parent().unwrap());
        let _ = fs::write(config(), t);
    }
    fn path(&self) -> PathBuf { self.tabs[self.tab].0.clone() }
    fn reload(&mut self) {
        self.thumbs.clear();
        self.items.clear();
        match fs::read_dir(self.path()) {
            Ok(rd) => { self.status.clear(); for e in rd.flatten() {
                let path = e.path();
                let md = e.metadata().ok();
                self.items.push(Item { name: e.file_name().to_string_lossy().into_owned(), dir: path.is_dir(), size: md.as_ref().map_or(0, |m| m.len()), modified: md.and_then(|m| m.modified().ok()).unwrap_or(std::time::UNIX_EPOCH), path });
            } }
            Err(e) => self.status = format!("Can't open this folder: {e}"),
        }
        if let Some(p) = &self.pick { self.items.retain(|i| p.shows(&i.path, i.dir)); }
        let (sort, desc, first) = (self.sort, self.desc, self.folders_first);
        let kind_of = |i: &Item| if i.dir { String::new() } else { i.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
        self.items.sort_by(|a, b| {
            let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
            // A folder's own size says nothing about its contents, so folders stay in name order by size.
            let o = match sort { 1 if !(a.dir && b.dir) => a.size.cmp(&b.size), 2 => a.modified.cmp(&b.modified), 3 => kind_of(a).cmp(&kind_of(b)), _ => by_name() };
            let o = if desc { o.reverse() } else { o }.then_with(by_name);
            if first { b.dir.cmp(&a.dir).then(o) } else { o }
        });
        let items = &self.items;
        self.sel.retain(|p| items.iter().any(|i| &i.path == p));
    }
    /// Selects these files in the current folder and scrolls to them.
    fn reveal(&mut self, files: &[PathBuf]) {
        if files.is_empty() { return; }
        let here = self.path();
        self.sel = files.iter().filter_map(|f| Some(here.join(f.file_name()?))).collect();
        self.hidden |= files.iter().any(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')));
        self.reveal_frames = 3; // the window may still be resizing on the first frame
    }
    /// The names on screen, in order.
    fn visible(&self) -> Vec<PathBuf> {
        let q = self.search.to_lowercase();
        self.items.iter().filter(|i| (self.hidden || !i.name.starts_with('.')) && i.name.to_lowercase().contains(&q)).map(|i| i.path.clone()).collect()
    }
    /// What a file action applies to: the whole selection if `p` is part of it.
    fn targets(&self, p: &Path) -> Vec<PathBuf> { if self.sel.iter().any(|x| x == p) { self.sel.clone() } else { vec![p.into()] } }
    fn run(&mut self, cmd: &str, args: &[String]) {
        match Command::new(cmd).args(args).output() {
            Ok(o) if o.status.success() => self.reload(),
            Ok(o) => self.status = String::from_utf8_lossy(&o.stderr).into_owned(),
            Err(e) => self.status = format!("{cmd}: {e}"),
        }
    }
    fn notify(&mut self, body: String) { self.toast = Some(Toast { icon: "folder", body, undo: None, at: Instant::now() }); }
    /// Archive work runs off the UI thread; `update` picks up the results.
    fn start(&mut self, working: &'static str, count: usize) -> mpsc::Sender<Done> {
        self.status.clear();
        self.busy += count;
        self.working = working;
        self.started_in = self.path();
        self.notify(working.into());
        self.jobs.0.clone()
    }
    fn extract(&mut self, archives: Vec<PathBuf>, into: PathBuf) {
        let done = self.start("Extracting…", archives.len());
        std::thread::spawn(move || for a in archives { let _ = done.send(("Extracted", archive::extract_in_child(&a, &into))); });
    }
    fn compress(&mut self, files: Vec<PathBuf>, suffix: &'static str) {
        let done = self.start("Compressing…", 1);
        std::thread::spawn(move || { let _ = done.send(("Created", archive::compress_in_child(&files, suffix))); });
    }
    /// Goes to what was just made and selects it, unless you've since moved somewhere else.
    fn finish_jobs(&mut self) {
        let made = std::mem::take(&mut self.made);
        self.toast = None;
        self.reload();
        if let Some((verb, last)) = made.last() {
            let name = last.file_name().unwrap_or_default().to_string_lossy();
            self.notify(if made.len() == 1 { format!("{verb} '{name}'") } else { format!("{verb} {} items", made.len()) });
            let here = self.path();
            if let Some(to) = last.parent().filter(|to| here == *to || here == self.started_in) {
                self.search.clear(); // a search would hide the new item
                if here != to { self.act(Act::Go(to.into())); }
                let files: Vec<PathBuf> = made.iter().filter(|m| m.1.parent() == Some(to)).map(|m| m.1.clone()).collect();
                self.reveal(&files);
                self.reload();
            }
        }
        if let Some(e) = self.job_error.take() { self.status = e; }
    }
    /// A typed or pasted path: opens a folder, or selects a file inside its folder.
    fn goto(&mut self, text: &str) {
        let t = text.trim();
        let t = ['\'', '"'].iter().find_map(|&q| t.strip_prefix(q)?.strip_suffix(q)).unwrap_or(t);
        let typed = if t == "~" { sys::home() }
            else if let Some(rest) = t.strip_prefix("~/") { sys::home().join(rest) }
            else if t.starts_with("file://") { gstreamer::glib::filename_from_uri(t).map_or_else(|_| t.into(), |u| u.0) }
            else { self.path().join(t) };
        let mut to: PathBuf = typed.components().collect();
        if to.components().any(|c| c == std::path::Component::ParentDir) { to = fs::canonicalize(&to).unwrap_or(to); }
        if to.is_dir() { self.path_edit = None; self.act(Act::Go(to)); }
        else if let Some(folder) = to.parent().filter(|_| to.exists()) {
            self.path_edit = None;
            self.act(Act::Go(folder.into()));
            self.reveal(&[to]);
            self.reload();
        } else {
            self.status = format!("Nothing found at {}", to.display());
            self.path_focus = true; // stay in the box so it can be corrected
        }
    }
    fn act(&mut self, a: Act) {
        // Clicking the folder you're already in just scrolls back to the top.
        if let Act::Go(p) = &a { if *p == self.path() { self.scroll_top = true; return; } }
        self.scroll_top = false;
        if matches!(a, Act::Go(_) | Act::Back | Act::Forward | Act::Switch(_) | Act::NewTab | Act::CloseTab(_)) { self.nav_at = -1.0; self.path_edit = None; }
        match a {
            Act::Go(p) => { if p != self.path() { let old = self.path(); let t = &mut self.tabs[self.tab]; t.1.push(old); t.2.clear(); t.0 = p; self.search.clear(); } self.reload(); }
            Act::Back => if let Some(p) = self.tabs[self.tab].1.pop() { let t = &mut self.tabs[self.tab]; t.2.push(std::mem::replace(&mut t.0, p)); self.search.clear(); self.reload(); },
            Act::Forward => if let Some(p) = self.tabs[self.tab].2.pop() { let t = &mut self.tabs[self.tab]; t.1.push(std::mem::replace(&mut t.0, p)); self.search.clear(); self.reload(); },
            Act::Accept => { let here = self.path(); if let Some(d) = self.pick.as_mut().and_then(|p| p.accept(&self.sel, &here)) { self.act(Act::Go(d)) } }
            Act::Open(p) => if p.is_dir() { self.act(Act::Go(p)) } else if let Some(pick) = &mut self.pick {
                if !self.sel.contains(&p) { pick.clicked(&p); self.sel = vec![p]; }
                self.act(Act::Accept)
            } else if matches!(kind(&p), "image" | "video" | "audio") {
                let flag = if kind(&p) == "image" { "--view" } else { "--play" };
                if let Err(e) = std::env::current_exe().and_then(|x| Command::new(x).arg(flag).arg(&p).spawn()) { self.status = e.to_string() }
            } else if let Err(e) = Command::new("xdg-open").arg(p).spawn() { self.status = e.to_string() },
            Act::Switch(i) => { self.tab = i; self.reload(); }
            Act::NewTab => { self.tabs.push((sys::home(), vec![], vec![])); self.tab = self.tabs.len() - 1; self.reload(); }
            Act::CloseTab(i) => if self.tabs.len() > 1 { self.tabs.remove(i); if self.tab >= i { self.tab = self.tab.saturating_sub(1); } self.reload(); }
            Act::Reload => self.reload(),
            Act::Select(p, m) => {
                let order = self.visible();
                if self.pick.as_ref().map_or(true, |k| k.multiple) { picker::select(&mut self.sel, &p, m, &order) } else { self.sel = vec![p.clone()] }
                if let Some(k) = &mut self.pick { k.clicked(&p); }
            }
            Act::Deselect => self.sel.clear(),
            Act::Typed(text) => self.goto(&text),
            Act::Extract(files, into) => self.extract(files, into),
            Act::Compress(files, suffix) => self.compress(files, suffix),
            Act::Run(c, args) => self.run(c, &args),
            Act::Ask(k, p, text) => self.dialog = Some((k, p, text, String::new())),
            Act::Unpin(i) => self.confirm = Some(i),
        }
    }
    fn submit(&mut self, k: Ask, p: PathBuf, a: String, b: String) {
        let full = |t: &str| match t.strip_prefix("~/") { Some(r) => sys::home().join(r), None => self.path().join(t) };
        match k {
            Ask::Rename => { let to = p.with_file_name(&a); if to.exists() { self.status = "That name is already taken.".into() } else { self.run("mv", &["-n".into(), "--".into(), s(&p), s(&to)]) } }
            Ask::Move | Ask::Copy => {
                let (cmd, flag) = if k == Ask::Move { ("mv", "-n") } else { ("cp", "-rn") };
                let mut args: Vec<String> = vec![flag.into(), "--".into()];
                args.extend(self.targets(&p).iter().map(|p| s(p)));
                args.push(s(&full(&a)));
                self.run(cmd, &args)
            }
            Ask::Extract => { let (files, to) = (self.targets(&p), full(&a)); self.extract(files, to) }
            Ask::With => if let Err(e) = Command::new(a.trim()).arg(p).spawn() { self.status = e.to_string() },
            Ask::Folder => { if let Err(e) = fs::create_dir(full(&a)) { self.status = e.to_string() } else { self.reload() } }
            Ask::File => { if let Err(e) = fs::OpenOptions::new().write(true).create_new(true).open(full(&a)) { self.status = e.to_string() } else { self.reload() } }
            Ask::Shortcut => { let d = full(&a); if d.is_dir() {
                let n = if b.trim().is_empty() { d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("/".into()) } else { b };
                self.shortcuts.push((n, d)); self.save_config(); } else { self.status = "That folder doesn't exist.".into() } }
        }
    }
    fn set_mac(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(icon_data(self.mac))));
        let dir = sys::home().join(".local/share/icons/hicolor/512x512/apps");
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join("phoenix-explorer.png"), if self.mac { MAC } else { LOGO });
    }
    fn entry(&mut self, ui: &mut egui::Ui, n: usize, size: egui::Vec2, out: &mut Vec<Act>) {
        let (path, name, dir, bytes_len) = { let i = &self.items[n]; (i.path.clone(), i.name.clone(), i.dir, i.size) };
        let here = self.path();
        let z = self.zoom;
        let special = name.to_lowercase();
        let k: String = if !dir { kind(&path).into() } else if here == sys::home() && ["documents", "downloads", "music", "pictures", "videos"].contains(&special.as_str()) { format!("folder-{special}") } else { "folder".into() };
        let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.context_menu_opened(), anim(0.12));
        if self.sel.contains(&path) { ui.painter().rect(r, 12.0, blue().gamma_multiply(0.2), egui::Stroke::new(1.5_f32, blue().gamma_multiply(0.8))); }
        else if h > 0.0 { ui.painter().rect(r, 12.0, RAISED.gamma_multiply(h), egui::Stroke::new(1.0_f32, blue().gamma_multiply(0.35 * h))); }
        let pic = if self.list { egui::Rect::from_center_size(egui::pos2(r.left() + 28.0 * z, r.center().y), vec2(30.0, 30.0) * z) }
            else { egui::Rect::from_center_size(r.center_top() + vec2(0.0, 52.0 * z), vec2(72.0, 72.0) * z) };
        let pic = snap(ui, pic.expand(pic.width() * 0.035 * h));
        if (k == "image" || k == "video") && self.previews && !self.thumbs.contains_key(&path) { self.thumbs.insert(path.clone(), None); let _ = self.req.send(path.clone()); }
        match self.thumbs.get(&path).and_then(|t| t.as_ref()) {
            Some(t) => { let fitted = snap(ui, egui::Rect::from_center_size(pic.center(), t.size_vec2() * (pic.width() / t.size_vec2().max_elem()))); egui::Image::new(t).rounding(6.0).paint_at(ui, fitted) }
            None => icon(ui, &k, pic.center(), pic.width(), Color32::WHITE),
        }
        let color = Color32::from_gray(225);
        let width = if self.list { r.width() - 180.0 * z } else { r.width() - 14.0 };
        let font = egui::FontId::proportional(13.5 * z.max(0.9));
        let shown = fit(ui, &name, font.clone(), width, if self.list { 1 } else { 2 });
        let resp = if shown != name { resp.on_hover_text(&name) } else { resp };
        let mut job = egui::text::LayoutJob::simple(shown, font, color, width);
        job.wrap.max_rows = if self.list { 1 } else { 2 };
        job.wrap.break_anywhere = true;
        if !self.list { job.halign = egui::Align::Center; }
        let galley = ui.fonts(|f| f.layout_job(job));
        let pos = if self.list { egui::pos2(pic.right() + 14.0, r.center().y - galley.size().y / 2.0) } else { egui::pos2(r.center().x, r.top() + 96.0 * z) };
        ui.painter().galley(pos, galley, color);
        if self.list && !dir { ui.painter().text(r.right_center() - vec2(16.0, 0.0), egui::Align2::RIGHT_CENTER, bytes(bytes_len), egui::FontId::proportional(12.5), MUTED); }
        let mods = ui.input(|i| i.modifiers);
        if resp.clicked() { out.push(Act::Select(path.clone(), mods)); }
        else if resp.secondary_clicked() && !self.sel.contains(&path) { out.push(Act::Select(path.clone(), Default::default())); }
        if !(mods.command || mods.shift) && if self.single { resp.clicked() } else { resp.double_clicked() } { out.push(Act::Open(path.clone())); }
        resp.context_menu(|ui| {
            ui.set_min_width(180.0);
            let mut a = None;
            let targets = self.targets(&path);
            let many = targets.len() > 1;
            if !many {
                if ui.button("Open").clicked() { a = Some(Act::Open(path.clone())); }
                if ui.button("Open with…").clicked() { a = Some(Act::Ask(Ask::With, path.clone(), String::new())); }
                ui.separator();
                if ui.button("Rename").clicked() { a = Some(Act::Ask(Ask::Rename, path.clone(), name.clone())); }
            }
            if targets.iter().all(|t| archive::stem(t).is_some() && t.is_file()) {
                let label = if many { format!("Extract {} archives here", targets.len()) } else { "Extract here".into() };
                if ui.button(label).clicked() { a = Some(Act::Extract(targets.clone(), here.clone())); }
                if ui.button("Extract to…").clicked() { a = Some(Act::Ask(Ask::Extract, path.clone(), String::new())); }
                ui.separator();
            }
            if ui.button("Move to…").clicked() { a = Some(Act::Ask(Ask::Move, path.clone(), String::new())); }
            if ui.button("Copy to…").clicked() { a = Some(Act::Ask(Ask::Copy, path.clone(), String::new())); }
            ui.menu_button("Compress to", |ui| {
                for suffix in [".zip", ".tar.gz", ".tar.xz", ".tar.zst"] {
                    if ui.button(suffix).clicked() { a = Some(Act::Compress(targets.clone(), suffix)); }
                }
            });
            ui.separator();
            if ui.button(if many { format!("Move {} items to trash", targets.len()) } else { "Move to trash".into() }).clicked() { a = Some(Act::Run("gio", trash(&targets))); }
            if let Some(a) = a { out.push(a); ui.close_menu(); }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let mut out = vec![];
        let now = ctx.input(|i| i.time);
        let modal_open = self.settings || self.dialog.is_some() || self.confirm.is_some();
        if modal_open && self.modal_t < 0.0 { self.modal_t = now; } else if !modal_open { self.modal_t = -1.0; }
        let since = self.modal_t;
        if self.nav_at < 0.0 { self.nav_at = now; }
        let fade = if anim(1.0) > 0.0 { (((now - self.nav_at) / 0.16) as f32).clamp(0.0, 1.0) } else { 1.0 };
        if fade < 1.0 { ctx.request_repaint(); }
        while let Ok((p, img)) = self.res.try_recv() {
            if let Some(img) = img { let t = ctx.load_texture(s(&p), img, Default::default()); self.thumbs.insert(p, Some(t)); }
        }
        while let Ok((verb, done)) = self.jobs.1.try_recv() {
            self.busy -= 1;
            match done { Ok(p) => self.made.push((verb, p)), Err(e) => self.job_error = Some(e) }
            if self.busy == 0 { self.finish_jobs(); }
        }
        if self.busy > 0 {
            if self.toast.is_none() { self.notify(self.working.into()); }
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if self.polled.elapsed().as_secs() >= 5 { self.drives = sys::drives(); self.usb = sys::usb(); self.polled = Instant::now(); }
        ctx.request_repaint_after(std::time::Duration::from_secs(5));
        let before = (self.hidden, self.list, self.zoom, self.sort, self.desc, self.folders_first);
        let here = self.path();

        let (back, up) = ctx.input(|i| (i.pointer.button_pressed(egui::PointerButton::Extra1) || (i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft)), i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp)));
        let forward = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra2) || (i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight)));
        let free = !self.settings && self.dialog.is_none() && self.confirm.is_none();
        if free && back || (free && !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Backspace))) { out.push(Act::Back); }
        if free && forward { out.push(Act::Forward); }
        if free && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::L)) { self.path_edit = Some(s(&here)); self.path_focus = true; }
        // Esc in the path box only closes the box, not the whole dialog.
        if self.pick.is_some() && self.path_edit.is_none() && free && !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) { std::process::exit(0); }
        if up { if let Some(p) = here.parent() { out.push(Act::Go(p.into())); } }
        if free && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::N)) {
            let k = if ctx.input(|i| i.modifiers.shift) { Ask::Folder } else { Ask::File };
            out.push(Act::Ask(k, here.clone(), String::new()));
        }
        if free && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::T)) { out.push(Act::NewTab); }
        if free && self.tabs.len() > 1 && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::W)) { out.push(Act::CloseTab(self.tab)); }
        // Ctrl + scroll wheel (or a trackpad pinch) resizes the view.
        if free { let z = ctx.input(|i| i.zoom_delta()); if z != 1.0 { self.zoom = (self.zoom * z).clamp(0.7, 2.0); } }
        if free && !ctx.wants_keyboard_input() {
            if let Some(p) = self.sel.first().cloned() {
                let (enter, del, f2) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Delete), i.key_pressed(egui::Key::F2)));
                if enter { out.push(Act::Open(p.clone())); }
                if del && self.pick.is_none() { out.push(Act::Run("gio", trash(&self.sel))); }
                if f2 && self.sel.len() == 1 { let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); out.push(Act::Ask(Ask::Rename, p, n)); }
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) && self.pick.as_ref().map_or(true, |k| k.multiple) { self.sel = self.visible(); }
        }
        let frame = |c: Color32, x: f32, y: f32| egui::Frame::none().fill(c).inner_margin(egui::Margin::symmetric(x, y));

        egui::SidePanel::left("side").exact_width(248.0).resizable(false).frame(frame(SIDE, 14.0, 14.0)).show(ctx, |ui| {
            egui::TopBottomPanel::bottom("foot").frame(frame(SIDE, 0.0, 0.0)).show_separator_line(false).show_inside(ui, |ui| {
                if row(ui, "settings", "Settings", self.settings).clicked() { self.settings = true; }
            });
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                let (lr, _) = ui.allocate_exact_size(vec2(196.0, 61.0), egui::Sense::hover());
                egui::Image::new(egui::include_image!("../assets/logo-sidebar.png")).paint_at(ui, snap(ui, lr));
                ui.add_space(16.0);
                let h = sys::home();
                for n in ["Home", "Documents", "Downloads", "Music", "Pictures", "Videos", "Trash"] {
                    let p = match n { "Home" => h.clone(), "Trash" => h.join(".local/share/Trash/files"), _ => h.join(n) };
                    if row(ui, &n.to_lowercase(), n, here == p).clicked() { out.push(Act::Go(p)); }
                }
                for (i, (n, p)) in self.shortcuts.iter().enumerate() {
                    let (r, x) = row_ex(ui, "pin", n, &here == p, true);
                    if x { out.push(Act::Unpin(i)); } else if r.clicked() { out.push(Act::Go(p.clone())); }
                    r.context_menu(|ui| if ui.button("Remove shortcut").clicked() { out.push(Act::Unpin(i)); ui.close_menu(); });
                }
                if row(ui, "plus", "Add New Shortcut", false).clicked() { out.push(Act::Ask(Ask::Shortcut, here.clone(), format!("{}/", s(&here).trim_end_matches('/')))); }
                ui.add_space(10.0); ui.separator(); ui.add_space(10.0);
                for d in &self.drives {
                    let f = d.used as f32 / d.size.max(1) as f32;
                    let card = frame(RAISED, 12.0, 10.0).rounding(12.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (dr, _) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover());
                            icon(ui, "drive", dr.center(), 18.0, blue());
                            ui.add(egui::Label::new(&d.name).truncate());
                        });
                        ui.add(egui::ProgressBar::new(f).desired_height(6.0).fill(blue()));
                        ui.label(RichText::new(format!("{} of {} used", bytes(d.used), bytes(d.size))).size(12.0).color(MUTED));
                    }).response.interact(egui::Sense::click()).on_hover_text(format!("{:.0}% used", f * 100.0));
                    if card.clicked() { out.push(Act::Go(d.mount.clone())); }
                    ui.add_space(6.0);
                }
                for u in &self.usb { row(ui, "usb", u, false); }
            });
        });

        egui::TopBottomPanel::top("bar").frame(frame(ctx.style().visuals.panel_fill, 16.0, 12.0)).show(ctx, |ui| {
            let (full, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), egui::Sense::hover());
            let left = egui::Rect::from_min_size(full.min, vec2(232.0, 36.0));
            let search = egui::Rect::from_min_max(egui::pos2(full.right() - (full.width() * 0.28).min(280.0), full.top()), full.max);
            let mid = egui::Rect::from_min_max(egui::pos2(left.right() + 8.0, full.top()), egui::pos2(search.left() - 12.0, full.bottom()));
            let lay = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(left).layout(lay), |ui| {
            let t = &self.tabs[self.tab];
            for (ic, can, a, tip) in [("left", !t.1.is_empty(), Act::Back, "Back (Alt+Left)"), ("right", !t.2.is_empty(), Act::Forward, "Forward (Alt+Right)")] {
                let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::click());
                if can && resp.hovered() { ui.painter().rect_filled(r, 8.0, RAISED); }
                icon(ui, ic, r.center(), 16.0, Color32::from_gray(if can { 220 } else { 80 }));
                if resp.on_hover_text(tip).clicked() && can { out.push(a); }
            }
            ui.menu_button("File", |ui| {
                let mut hit = false;
                if ui.button("New Tab").clicked() { out.push(Act::NewTab); hit = true; }
                if ui.button("New Window").clicked() { if let Ok(x) = std::env::current_exe() { let _ = Command::new(x).arg(&here).spawn(); } hit = true; }
                if ui.button("New File").clicked() { out.push(Act::Ask(Ask::File, here.clone(), String::new())); hit = true; }
                if ui.button("New Folder").clicked() { out.push(Act::Ask(Ask::Folder, here.clone(), String::new())); hit = true; }
                if ui.button("Reload Folder").clicked() { out.push(Act::Reload); hit = true; }
                if ui.button("Close Window").clicked() { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
                if hit { ui.close_menu(); }
            });
            ui.menu_button("View", |ui| {
                if ui.button("Zoom in").clicked() { self.zoom = (self.zoom + 0.15).min(2.0); }
                if ui.button("Zoom out").clicked() { self.zoom = (self.zoom - 0.15).max(0.7); }
                if ui.button("Reset zoom to default").clicked() { self.zoom = 1.0; }
                ui.separator();
                ui.radio_value(&mut self.list, false, "Grid view");
                ui.radio_value(&mut self.list, true, "List view");
                ui.checkbox(&mut self.hidden, "Show hidden directories");
            });
            ui.menu_button("Sort", |ui| {
                for (label, sort, desc) in [("Default sort (A to Z)", 0, false), ("Z to A", 0, true), ("Newest to oldest", 2, true), ("Oldest to newest", 2, false),
                    ("Largest to smallest", 1, true), ("Smallest to largest", 1, false), ("File type", 3, false)] {
                    if ui.radio((self.sort, self.desc) == (sort, desc), label).clicked() {
                        (self.sort, self.desc) = (sort, desc);
                        if (sort, desc) == (0, false) { self.folders_first = true; }
                        ui.close_menu();
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.folders_first, "Folders first");
            });
            });
            ui.painter().rect_filled(mid, 10.0, RAISED);
            if let Some(text) = &mut self.path_edit {
                let focus = std::mem::take(&mut self.path_focus);
                let mut close = false;
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(mid.shrink2(vec2(12.0, 2.0))).layout(lay), |ui| {
                    let mut edit = egui::TextEdit::singleline(text).id_salt("path").frame(false).desired_width(f32::INFINITY).show(ui);
                    if focus {
                        // Everything starts selected, so pasting replaces it.
                        edit.response.request_focus();
                        let (start, end) = (egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
                        edit.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(start, end)));
                        edit.state.store(ui.ctx(), edit.response.id);
                    } else if edit.response.lost_focus() {
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) { out.push(Act::Typed(text.clone())); } else { close = true; }
                    }
                });
                if close { self.path_edit = None; self.status.clear(); }
            } else {
                // Added before the folder names, so clicks on those still reach them.
                let empty = ui.interact(mid, egui::Id::new("path_empty"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::Text);
                if empty.clicked() { self.path_edit = Some(s(&here)); self.path_focus = true; }
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(mid.shrink2(vec2(10.0, 2.0))).layout(lay.with_main_align(egui::Align::Center).with_main_justify(false)), |ui| {
                    ui.set_clip_rect(mid);
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let mut parts: Vec<&Path> = here.ancestors().collect();
                    parts.reverse();
                    let keep = ((mid.width() / 120.0) as usize).max(1);
                    let skip = parts.len().saturating_sub(keep);
                    {
                        let (cr, cresp) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::click());
                        if cresp.hovered() { ui.painter().rect_filled(cr, 7.0, Color32::from_white_alpha(25)); }
                        icon(ui, "copy", cr.center(), 16.0, MUTED);
                        if cresp.on_hover_text("Copy path to clipboard").clicked() { ui.ctx().copy_text(s(&here)); }
                    }
                    ui.add_space(8.0);
                    for p in parts.into_iter().skip(skip) {
                        let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("/".into());
                        if ui.add(egui::Button::new(RichText::new(n).color(if p == here { Color32::WHITE } else { MUTED })).frame(false)).clicked() { out.push(Act::Go(p.into())); }
                        if p != here { ui.label(RichText::new("›").color(MUTED)); }
                    }
                });
            }
            ui.painter().rect_filled(search, 10.0, RAISED);
            icon(ui, "search", egui::pos2(search.left() + 18.0, search.center().y), 16.0, MUTED);
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(search.min + vec2(34.0, 0.0), search.max - vec2(8.0, 0.0))).layout(lay), |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search").frame(false).desired_width(f32::INFINITY));
            });
        });

        egui::TopBottomPanel::top("tabs").frame(frame(ctx.style().visuals.panel_fill, 16.0, 4.0)).show_separator_line(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let many = self.tabs.len() > 1;
                let w = ((ui.available_width() - 56.0) / self.tabs.len() as f32).clamp(120.0, 220.0);
                for (i, (p, ..)) in self.tabs.iter().enumerate() {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("/".into());
                    let (r, resp) = ui.allocate_exact_size(vec2(w, 36.0), egui::Sense::click());
                    let on = i == self.tab;
                    let x = egui::Rect::from_center_size(egui::pos2(r.right() - 20.0, r.center().y), vec2(22.0, 22.0));
                    let over_x = many && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| x.contains(p));
                    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), anim(0.12));
                    let o = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, anim(0.18));
                    if h.max(o) > 0.0 { ui.painter().rect_filled(r, 10.0, RAISED.gamma_multiply((h * 0.55).max(o))); }
                    icon(ui, "folder", egui::pos2(r.left() + 20.0, r.center().y), 18.0, Color32::WHITE);
                    let label = fit(ui, &name, egui::FontId::proportional(14.0), w - 76.0, 1);
                    ui.painter().text(egui::pos2(r.left() + 38.0, r.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), if on { Color32::WHITE } else { MUTED });
                    if o > 0.0 { ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(r.left() + 14.0, r.bottom() - 3.0), vec2(w - 28.0, 2.0)), 1.0, blue().gamma_multiply(o)); }
                    if many && (on || resp.hovered()) {
                        if over_x { ui.painter().rect_filled(x, 6.0, Color32::from_white_alpha(30)); }
                        icon(ui, "close", x.center(), 12.0, MUTED);
                    }
                    if resp.middle_clicked() && many { out.push(Act::CloseTab(i)); }
                    else if resp.clicked() { out.push(if over_x { Act::CloseTab(i) } else { Act::Switch(i) }); }
                }
                let (r, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), egui::Sense::click());
                if resp.hovered() { ui.painter().rect_filled(r, 10.0, RAISED); }
                icon(ui, "plus", r.center(), 18.0, Color32::from_gray(215));
                if resp.on_hover_text("New tab (Ctrl+T)").clicked() { out.push(Act::NewTab); }
            });
        });

        if let Some(b) = self.pick.as_mut().map(|p| p.bar(ctx, &self.sel)) {
            if b.cancel { std::process::exit(0); }
            if b.refilter { out.push(Act::Reload); }
            if b.accept { out.push(Act::Accept); }
        }

        egui::CentralPanel::default().frame(frame(ctx.style().visuals.panel_fill, 20.0, 10.0)).show(ctx, |ui| {
            ui.set_opacity(fade);
            let bg = ui.interact(ui.max_rect(), ui.id().with("empty"), egui::Sense::click());
            if bg.clicked() { out.push(Act::Deselect); }
            bg.context_menu(|ui| {
                ui.set_min_width(180.0);
                for (label, k) in [("New File", Ask::File), ("New Folder", Ask::Folder)] {
                    if ui.button(label).clicked() { out.push(Act::Ask(k, here.clone(), String::new())); ui.close_menu(); }
                }
                if ui.button("Reload Folder").clicked() { out.push(Act::Reload); ui.close_menu(); }
            });
            if !self.status.is_empty() { ui.colored_label(Color32::LIGHT_RED, &self.status); }
            if here.ends_with("Trash/files") && ui.button("Empty trash").clicked() { out.push(Act::Run("gio", vec!["trash".into(), "--empty".into()])); }
            let q = self.search.to_lowercase();
            let shown: Vec<usize> = (0..self.items.len()).filter(|&i| {
                let it = &self.items[i];
                (self.hidden || !it.name.starts_with('.')) && it.name.to_lowercase().contains(&q)
            }).collect();
            let go_top = std::mem::take(&mut self.scroll_top);
            if shown.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(120.0);
                    let (er, _) = ui.allocate_exact_size(vec2(72.0, 72.0), egui::Sense::hover());
                    icon(ui, "folder", er.center(), 72.0, Color32::from_gray(90));
                    ui.label(RichText::new(if q.is_empty() { "This folder is empty" } else { "No matches" }).color(MUTED));
                });
                return;
            }
            let z = self.zoom;
            let gap = if self.list { 4.0 } else { 14.0 };
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            let size = if self.list { vec2(ui.available_width() - 14.0, 44.0 * z) } else { vec2(128.0, 142.0) * z };
            let cols = if self.list { 1 } else { (((ui.available_width() - 14.0 + gap) / (size.x + gap)) as usize).max(1) };
            let mut kb_row = None;
            if free && !ctx.wants_keyboard_input() {
                let (l, r, u, d) = ctx.input(|i| if i.modifiers.alt || i.modifiers.command { (false, false, false, false) } else {
                    (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown)) });
                let step: isize = if l { -1 } else if r { 1 } else if u { -(cols as isize) } else if d { cols as isize } else { 0 };
                if step != 0 {
                    let cur = self.sel.last().and_then(|p| shown.iter().position(|&i| &self.items[i].path == p));
                    let next = cur.map_or(0, |c| (c as isize + step).clamp(0, shown.len() as isize - 1) as usize);
                    self.sel = vec![self.items[shown[next]].path.clone()];
                    kb_row = Some(next / cols);
                }
            }
            if go_top { kb_row = Some(0); }
            if self.reveal_frames > 0 {
                self.reveal_frames -= 1;
                kb_row = self.sel.first().and_then(|p| shown.iter().position(|&i| &self.items[i].path == p)).map(|n| n / cols);
                ctx.request_repaint();
            }
            egui::ScrollArea::vertical().id_salt(&here).auto_shrink(false).show_rows(ui, size.y, shown.len().div_ceil(cols), |ui, range| {
                if let Some(row) = kb_row {
                    let y = ui.min_rect().top() + (row as f32 - range.start as f32) * (size.y + gap);
                    ui.scroll_to_rect(egui::Rect::from_min_size(egui::pos2(ui.min_rect().left(), y), vec2(10.0, size.y)), None);
                }
                for line in range { ui.horizontal(|ui| for &i in shown.iter().skip(line * cols).take(cols) { self.entry(ui, i, size, &mut out); }); }
            });
        });

        if let Some((k, p, mut a, mut b)) = self.dialog.take() {
            let (mut ok, mut cancel) = (false, false);
            let (head, action) = match k { Ask::Rename => ("Rename", "Rename"), Ask::Move => ("Move to", "Move"), Ask::Copy => ("Copy to", "Copy"), Ask::Extract => ("Extract to", "Extract"), Ask::With => ("Open with", "Open"), Ask::Shortcut => ("Add New Shortcut", "Add shortcut"), Ask::Folder => ("New Folder", "Create"), Ask::File => ("New File", "Create") };
            let typed = match a.strip_prefix("~/") { Some(r) => s(&sys::home().join(r)), None => a.clone() };
            let target = here.join(&typed);
            let outside = modal(ctx, since, "dialog", |ui| {
                title(ui, head);
                if k == Ask::Shortcut { ui.label(RichText::new("Folder").color(MUTED)); }
                let first = field(ui, &mut a, match k { Ask::With => "Command, for example gimp", Ask::Move | Ask::Copy | Ask::Extract | Ask::Shortcut => "/path/to/folder", _ => "Name" });
                if ui.memory(|m| m.focused().is_none()) { first.request_focus(); }
                if matches!(k, Ask::Shortcut | Ask::Move | Ask::Copy | Ask::Extract) {
                    let (dir, start) = if typed.ends_with('/') { (Some(target.as_path()), String::new()) } else { (target.parent(), target.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()) };
                    let mut found: Vec<PathBuf> = dir.and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path())
                        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| { let n = n.to_string_lossy().to_lowercase(); n.starts_with(&start) && (!n.starts_with('.') || start.starts_with('.')) })).collect();
                    found.sort();
                    for f in found.iter().take(5) {
                        if row(ui, "folder", &f.file_name().unwrap_or_default().to_string_lossy(), false).clicked() { a = format!("{}/", f.display()); }
                    }
                }
                if k == Ask::Shortcut {
                    ui.label(RichText::new("Name").color(MUTED));
                    let folder = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    field(ui, &mut b, &folder);
                }
                let valid = !a.trim().is_empty() && (k != Ask::Shortcut || target.is_dir());
                if !valid && !a.is_empty() { ui.colored_label(Color32::LIGHT_RED, "That folder doesn't exist."); }
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    ok = primary(ui, action, valid) || (valid && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    cancel = ui.add(egui::Button::new("Cancel").min_size(vec2(90.0, 34.0))).clicked();
                });
            });
            if ok { self.submit(k, p, a, b); } else if !cancel && !outside { self.dialog = Some((k, p, a, b)); }
        }

        if let Some(i) = self.confirm {
            if i >= self.shortcuts.len() { self.confirm = None; } else {
                let name = self.shortcuts[i].0.clone();
                let (mut yes, mut no) = (false, false);
                let outside = modal(ctx, since, "confirm", |ui| {
                    title(ui, "Delete shortcut?");
                    ui.label(RichText::new(format!("'{name}' will be removed from the sidebar. The folder itself isn't touched.")).color(MUTED));
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        yes = ui.add(egui::Button::new(RichText::new("Yes").color(Color32::WHITE)).fill(Color32::from_rgb(0xb0, 0x3a, 0x48)).min_size(vec2(90.0, 34.0))).clicked();
                        no = ui.add(egui::Button::new("No").min_size(vec2(90.0, 34.0))).clicked();
                    });
                });
                if yes {
                    let (n, p) = self.shortcuts.remove(i);
                    self.save_config();
                    self.toast = Some(Toast { icon: "trash", body: format!("Deleted shortcut '{n}'"), undo: Some((i, n, p)), at: Instant::now() });
                    self.confirm = None;
                } else if no || outside { self.confirm = None; }
            }
        }

        let here = self.path();
        if let Some(u) = &mut self.update { u.show(ctx, &here); }

        if let Some(tt) = self.toast.clone() {
            let life = 8.0_f32;
            let el = tt.at.elapsed().as_secs_f32();
            if el >= life { self.toast = None; } else {
                ctx.request_repaint();
                let e = if anim(1.0) > 0.0 { let k = (el / 0.25).min(1.0); 1.0 - (1.0 - k).powi(3) } else { 1.0 };
                let fade = e.min(((life - el) / 0.3).min(1.0));
                let (mut undo, mut dismiss) = (false, false);
                egui::Area::new(egui::Id::new("toast")).order(egui::Order::Tooltip).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -24.0 + 20.0 * (1.0 - e)]).show(ctx, |ui| {
                    ui.set_opacity(fade);
                    let card = egui::Frame::none().fill(SIDE).stroke(egui::Stroke::new(1.0_f32, Color32::from_white_alpha(30))).rounding(14.0)
                        .inner_margin(egui::Margin { left: 14.0, right: 10.0, top: 10.0, bottom: 14.0 })
                        .shadow(egui::Shadow { offset: vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(120) }).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
                            ui.painter().circle_filled(ir.center(), 16.0, blue().gamma_multiply(0.2));
                            icon(ui, tt.icon, ir.center(), 16.0, blue());
                            ui.add_space(4.0);
                            ui.label(RichText::new(&tt.body).color(Color32::WHITE));
                            ui.add_space(8.0);
                            if tt.undo.is_some() { undo = ui.add(egui::Button::new(RichText::new("Undo?").color(Color32::WHITE)).fill(deep()).min_size(vec2(64.0, 30.0))).clicked(); }
                            let (xr, xresp) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::click());
                            if xresp.hovered() { ui.painter().rect_filled(xr, 7.0, Color32::from_white_alpha(25)); }
                            icon(ui, "close", xr.center(), 12.0, MUTED);
                            dismiss = xresp.clicked();
                        });
                    });
                    let r = card.response.rect;
                    let w = (r.width() - 28.0) * (1.0 - el / life);
                    ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(r.left() + 14.0, r.bottom() - 7.0), vec2(w.max(0.0), 2.0)), 1.0, blue().gamma_multiply(0.7));
                });
                if undo { if let Some((i, n, p)) = tt.undo { self.shortcuts.insert(i.min(self.shortcuts.len()), (n, p)); self.save_config(); } self.toast = None; }
                else if dismiss { self.toast = None; }
            }
        }

        if self.settings {
            let mut close = false;
            let outside = modal(ctx, since, "settings", |ui| {
                title(ui, "Settings");
                egui::ScrollArea::vertical().max_height((ctx.screen_rect().height() - 230.0).max(160.0)).show(ui, |ui| {
                    ui.label(RichText::new("APPEARANCE").size(11.5).color(MUTED));
                    if toggle(ui, &mut self.mac, "Mac Icon", "Use the glossy macOS-style app icon") { self.set_mac(ctx); self.save_config(); }
                    if toggle(ui, &mut self.animations, "Animations", "Fades, slides and hover effects") { ANIM.store(self.animations, Relaxed); self.save_config(); }
                    ui.horizontal(|ui| {
                        ui.label("Accent colour");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            for (i, (n, c)) in ACCENTS.iter().enumerate().rev() {
                                let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::click());
                                ui.painter().circle_filled(r.center(), if resp.hovered() { 10.5 } else { 9.0 }, Color32::from_rgb(c[0], c[1], c[2]));
                                if ACCENT_ID.load(Relaxed) == i { ui.painter().circle_stroke(r.center(), 12.5, egui::Stroke::new(2.0_f32, Color32::WHITE)); }
                                if resp.on_hover_text(*n).clicked() { ACCENT_ID.store(i, Relaxed); self.save_config(); }
                            }
                        });
                    });
                    ui.separator();
                    ui.label(RichText::new("FILES").size(11.5).color(MUTED));
                    toggle(ui, &mut self.hidden, "Show hidden directories", "Include names that start with a dot");
                    if toggle(ui, &mut self.previews, "Previews", "Show thumbnails for images and videos") { self.thumbs.clear(); self.save_config(); }
                    if toggle(ui, &mut self.single, "Single click to open", "Open files and folders with one click") { self.save_config(); }
                    ui.horizontal(|ui| {
                        ui.label("Sort by");
                        ui.selectable_value(&mut self.sort, 0, "Name");
                        ui.selectable_value(&mut self.sort, 1, "Size");
                        ui.selectable_value(&mut self.sort, 2, "Modified");
                        ui.selectable_value(&mut self.sort, 3, "Type");
                    });
                    toggle(ui, &mut self.folders_first, "Folders first", "Keep folders above files");
                    toggle(ui, &mut self.desc, "Reverse order", "Sort from Z to A, or biggest first");
                    ui.separator();
                    ui.label(RichText::new("VIEW").size(11.5).color(MUTED));
                    ui.horizontal(|ui| { ui.label("Layout"); ui.selectable_value(&mut self.list, false, "Grid"); ui.selectable_value(&mut self.list, true, "List"); });
                    ui.horizontal(|ui| { ui.label("Zoom"); ui.add(egui::Slider::new(&mut self.zoom, 0.7..=2.0).show_value(false)); ui.label(format!("{:.0}%", self.zoom * 100.0)); });
                });
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| close = primary(ui, "Done", true));
            });
            if close || outside { self.settings = false; }
        }
        let after = (self.hidden, self.list, self.zoom, self.sort, self.desc, self.folders_first);
        if before != after {
            self.save_config();
            if before.3 != after.3 || before.4 != after.4 || before.5 != after.5 { self.reload(); }
            if before.0 != after.0 || before.1 != after.1 { self.nav_at = -1.0; }
        }
        for a in out { self.act(a); }
    }
}

fn style(ctx: &egui::Context) {
        egui_extras::install_image_loaders(ctx);
        let mut v = egui::Visuals::dark();
        v.panel_fill = Color32::from_rgb(0x1c, 0x1d, 0x20);
        v.selection.bg_fill = Color32::from_rgb(0x2a, 0x57, 0x8a);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] { w.rounding = 8.0.into(); }
        v.window_rounding = 14.0.into();
        v.widgets.noninteractive.bg_stroke.color = RAISED;
        v.extreme_bg_color = SIDE;
        ctx.set_visuals(v);
        ctx.style_mut(|s| { s.spacing.button_padding = vec2(10.0, 6.0); s.spacing.item_spacing = vec2(8.0, 8.0); s.spacing.menu_margin = 8.0.into(); s.interaction.selectable_labels = false; });
        if let Ok(o) = Command::new("fc-match").args(["-f", "%{file}", "Inter"]).output() {
            if let Ok(bytes) = fs::read(String::from_utf8_lossy(&o.stdout).as_ref()) {
                let mut f = egui::FontDefinitions::default();
                f.font_data.insert("ui".into(), egui::FontData::from_owned(bytes));
                f.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "ui".into());
                ctx.set_fonts(f);
            }
        }
}

fn main() -> eframe::Result {
    for l in fs::read_to_string(config()).unwrap_or_default().lines() {
        if let Some(v) = l.strip_prefix("accent\t") { ACCENT_ID.store(v.parse::<usize>().unwrap_or(0).min(5), Relaxed); }
        if l == "anim\tfalse" { ANIM.store(false, Relaxed); }
    }
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if let Some(job @ ("--extract" | "--compress")) = first.as_deref().and_then(|a| a.to_str()) { archive::cli(job == "--extract", args); }
    if first.as_deref() == Some("--portal".as_ref()) {
        if let Err(e) = portal::serve() { eprintln!("phoenix-explorer portal: {e}"); std::process::exit(1); }
    }
    let pick = (first.as_deref() == Some("--pick".as_ref())).then(|| picker::Pick::from_args(&mut args));
    let play = first.as_deref() == Some("--play".as_ref());
    let view = if play || first.as_deref() == Some("--view".as_ref()) { args.next().and_then(|p| fs::canonicalize(p).ok()) } else { None };
    let reveal: Vec<PathBuf> = if first.as_deref() == Some("--select".as_ref()) { args.by_ref().map(PathBuf::from).collect() } else { vec![] };
    let start = pick.as_ref().map(|p| p.dir.clone()).or_else(|| reveal.first()?.parent().map(Into::into)).or(first.map(PathBuf::from)).and_then(|p| fs::canonicalize(p).ok()).unwrap_or_else(sys::home);
    let mac = fs::read_to_string(config()).unwrap_or_default().contains("mac\ttrue");
    let (app_id, title, size) = match &pick { Some(p) => ("phoenix-explorer-dialog", p.title.clone(), [960.0, 640.0]), None => ("phoenix-explorer", "Phoenix Explorer".into(), [1100.0, 720.0]) };
    let options = eframe::NativeOptions {
        // GNOME holds back frames for covered windows; with vsync the player would freeze there.
        vsync: !play,
        viewport: egui::ViewportBuilder::default().with_app_id(app_id).with_icon(icon_data(mac)).with_inner_size(size),
        ..Default::default()
    };
    eframe::run_native(&title, options, Box::new(|cc| {
        let ctx = &cc.egui_ctx;
        style(ctx);
        let app: Box<dyn eframe::App> = match view { Some(p) if play => Box::new(player::Player::new(ctx, p)?), Some(p) => Box::new(viewer::Viewer::new(ctx, p)), None => { let mut a = App::new(ctx, start); if pick.is_none() { a.update = Some(update::Update::check(ctx.clone())); } a.pick = pick; a.reveal(&reveal); a.reload(); Box::new(a) } };
        Ok(app)
    }))
}
