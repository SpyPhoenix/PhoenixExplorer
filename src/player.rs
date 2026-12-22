use crate::*;
use eframe::egui::{Key, Rect, Sense};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use std::sync::{mpsc, Mutex};

type Shared = Arc<Mutex<Option<egui::ColorImage>>>;

fn grab(sample: gst::Sample, out: &Shared, ctx: &egui::Context) -> Result<gst::FlowSuccess, gst::FlowError> {
    let info = sample.caps().and_then(|c| c.structure(0)).ok_or(gst::FlowError::Error)?;
    let w = info.get::<i32>("width").map_err(|_| gst::FlowError::Error)? as usize;
    let h = info.get::<i32>("height").map_err(|_| gst::FlowError::Error)? as usize;
    let map = sample.buffer().and_then(|b| b.map_readable().ok()).ok_or(gst::FlowError::Error)?;
    if map.len() >= w * h * 4 {
        *out.lock().unwrap() = Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &map[..w * h * 4]));
        ctx.request_repaint();
    }
    Ok(gst::FlowSuccess::Ok)
}

fn clock(t: f64) -> String {
    let t = t as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

pub struct Player {
    play: gst::Element, messages: mpsc::Receiver<gst::Message>, repeat: Arc<Mutex<(bool, f64)>>, files: Vec<PathBuf>, at: usize,
    frame: Shared, tex: Option<egui::TextureHandle>,
    title: String, artist: String, album: String, cover: Option<egui::ColorImage>, cover_tex: Option<egui::TextureHandle>, scrub: bool,
    playing: bool, looping: bool, muted: bool, speed: f64, volume: f64, pos: f64, dur: f64, error: String,
}

impl Player {
    pub fn new(ctx: &egui::Context, path: PathBuf) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        gst::init()?;
        let frame: Shared = Default::default();
        let caps: gst::Caps = "video/x-raw,format=RGBA,width=[1,1920],height=[1,1920],pixel-aspect-ratio=1/1".parse()?;
        let sink = gst_app::AppSink::builder().caps(&caps).max_buffers(2).drop(true).build();
        let (a, ac, b, bc) = (frame.clone(), ctx.clone(), frame.clone(), ctx.clone());
        sink.set_callbacks(gst_app::AppSinkCallbacks::builder()
            .new_sample(move |s| grab(s.pull_sample().map_err(|_| gst::FlowError::Eos)?, &a, &ac))
            .new_preroll(move |s| grab(s.pull_preroll().map_err(|_| gst::FlowError::Eos)?, &b, &bc))
            .build());
        let play = gst::ElementFactory::make("playbin").build()?;
        play.set_property("video-sink", &sink);
        // Keep voices at normal pitch when the speed changes, and respect phone rotation.
        if let Ok(f) = gst::ElementFactory::make("scaletempo").build() { play.set_property("audio-filter", &f); }
        if let Ok(f) = gst::ElementFactory::make("videoflip").build() { f.set_property_from_str("video-direction", "auto"); play.set_property("video-filter", &f); }
        // Messages are read on their own thread so looping works while the window isn't being redrawn.
        let repeat = Arc::new(Mutex::new((false, 1.0)));
        let (tx, messages) = mpsc::channel();
        let bus = play.bus().ok_or("no message bus")?;
        let (weak, again, c) = (play.downgrade(), repeat.clone(), ctx.clone());
        std::thread::spawn(move || for msg in bus.iter_timed(gst::ClockTime::NONE) {
            if let (gst::MessageView::Eos(_), Some(play)) = (msg.view(), weak.upgrade()) {
                let (looping, speed) = *again.lock().unwrap();
                if looping { let _ = play.seek(speed, gst::SeekFlags::FLUSH, gst::SeekType::Set, Some(gst::ClockTime::ZERO), gst::SeekType::None, gst::ClockTime::NONE); continue; }
                let _ = play.set_state(gst::State::Paused);
            }
            if tx.send(msg).is_err() { break; }
            c.request_repaint();
        });
        let mut files: Vec<PathBuf> = path.parent().and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| *p == path || (matches!(kind(p), "video" | "audio") && !p.file_name().unwrap_or_default().to_string_lossy().starts_with('.'))).collect();
        files.sort_by_key(|p| s(p).to_lowercase());
        if files.is_empty() { files.push(path.clone()); }
        let at = files.iter().position(|p| *p == path).unwrap_or(0);
        let mut me = Player { play, messages, repeat, files, at, frame, tex: None, title: String::new(), artist: String::new(), album: String::new(), cover: None, cover_tex: None, scrub: false, playing: true, looping: false, muted: false, speed: 1.0, volume: 0.8, pos: 0.0, dur: 0.0, error: String::new() };
        me.load(ctx, at);
        Ok(me)
    }
    fn load(&mut self, ctx: &egui::Context, at: usize) {
        let _ = self.play.set_state(gst::State::Null);
        (self.at, self.pos, self.dur, self.tex, self.playing) = (at, 0.0, 0.0, None, true);
        *self.frame.lock().unwrap() = None;
        self.error.clear();
        (self.title, self.artist, self.album, self.cover, self.cover_tex) = Default::default();
        let p = &self.files[at];
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(p.file_name().unwrap_or_default().to_string_lossy().into_owned()));
        let uri = |p: &Path| gst::glib::filename_to_uri(p, None).ok().map(|u| u.to_string());
        self.play.set_property("uri", uri(p));
        let srt = p.with_extension("srt");
        self.play.set_property("suburi", if kind(p) == "video" && srt.exists() { uri(&srt) } else { None });
        self.play.set_property("volume", self.volume);
        let _ = self.play.set_state(gst::State::Playing);
    }
    fn step(&mut self, ctx: &egui::Context, by: usize) { self.load(ctx, (self.at + by) % self.files.len()); }
    fn seek(&mut self, to: f64, exact: bool) {
        let to = to.clamp(0.0, self.dur.max(0.0));
        let flags = gst::SeekFlags::FLUSH | if exact { gst::SeekFlags::ACCURATE } else { gst::SeekFlags::KEY_UNIT };
        let at = gst::ClockTime::from_nseconds((to * 1e9) as u64);
        if self.play.seek(self.speed, flags, gst::SeekType::Set, Some(at), gst::SeekType::None, gst::ClockTime::NONE).is_ok() { self.pos = to; }
    }
    fn toggle_play(&mut self) {
        self.playing = !self.playing;
        if self.playing && self.dur > 0.0 && self.pos > self.dur - 0.3 { self.seek(0.0, true); }
        let _ = self.play.set_state(if self.playing { gst::State::Playing } else { gst::State::Paused });
    }
    fn sound(&mut self) { self.play.set_property("volume", self.volume); self.play.set_property("mute", self.muted); }
}

impl Drop for Player { fn drop(&mut self) { let _ = self.play.set_state(gst::State::Null); } }

const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

fn scrim(ui: &egui::Ui, r: Rect, top: u8, bottom: u8) {
    let mut m = egui::Mesh::default();
    let c = Color32::from_black_alpha;
    for (p, a) in [(r.left_top(), top), (r.right_top(), top), (r.right_bottom(), bottom), (r.left_bottom(), bottom)] { m.colored_vertex(p, c(a)); }
    m.add_triangle(0, 1, 2); m.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(m));
}

/// Thin bar that grows on hover and shows a tooltip. Returns (picked fraction, released, dragging).
fn scrubber(ui: &mut egui::Ui, width: f32, frac: f32, tip: impl Fn(f32) -> String) -> (Option<f32>, bool, bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.dragged(), 0.12);
    let th = 4.0 + 3.0 * t;
    let track = Rect::from_center_size(r.center(), vec2(r.width(), th));
    let edge = egui::pos2(track.left() + track.width() * frac.clamp(0.0, 1.0), track.center().y);
    let at = |x: f32| ((x - r.left()) / r.width()).clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(track, th / 2.0, Color32::from_white_alpha(55));
    p.rect_filled(Rect::from_min_max(track.min, egui::pos2(edge.x, track.max.y)), th / 2.0, blue());
    p.circle_filled(edge, 6.5 * t, Color32::WHITE);
    if let Some(h) = resp.hover_pos() {
        let g = p.layout_no_wrap(tip(at(h.x)), egui::FontId::proportional(12.5), Color32::WHITE);
        let bg = Rect::from_center_size(egui::pos2(h.x.clamp(r.left() + 26.0, r.right() - 26.0), r.top() - 12.0), g.size() + vec2(14.0, 8.0));
        p.rect_filled(bg, 6.0, SIDE);
        p.galley(bg.center() - g.size() / 2.0, g, Color32::WHITE);
    }
    let x = ui.input(|i| i.pointer.latest_pos()).map(|p| at(p.x));
    let pick = if resp.clicked() || resp.dragged() || resp.drag_stopped() { x } else { None };
    (pick, resp.clicked() || resp.drag_stopped(), resp.dragged())
}

fn button(ui: &mut egui::Ui, ic: &str, hint: &str, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(r, 10.0, Color32::from_white_alpha(28)); }
    icon(ui, ic, r.center(), 19.0, if on { blue() } else { Color32::WHITE });
    resp.on_hover_text(hint).clicked()
}

impl eframe::App for Player {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(img) = self.frame.lock().unwrap().take() {
            match &mut self.tex { Some(t) => t.set(img, Default::default()), None => self.tex = Some(ctx.load_texture("video", img, Default::default())) }
        }
        if let Some(img) = self.cover.take() { self.cover_tex = Some(ctx.load_texture("cover", img, Default::default())); }
        while let Ok(msg) = self.messages.try_recv() {
            match msg.view() {
                gst::MessageView::Eos(_) => { self.pos = self.dur; self.playing = false; }
                gst::MessageView::Error(e) => self.error = e.error().to_string(),
                gst::MessageView::Tag(t) => {
                    let tags = t.tags();
                    if let Some(v) = tags.get::<gst::tags::Title>() { self.title = v.get().to_string(); }
                    if let Some(v) = tags.get::<gst::tags::Artist>() { self.artist = v.get().to_string(); }
                    if let Some(v) = tags.get::<gst::tags::Album>() { self.album = v.get().to_string(); }
                    if let Some(v) = tags.get::<gst::tags::Image>() {
                        let sample = v.get();
                        if let Some(img) = sample.buffer().and_then(|b| b.map_readable().ok()).and_then(|m| image::load_from_memory(&m).ok()) {
                            let t = img.thumbnail(600, 600).to_rgba8();
                            self.cover = Some(egui::ColorImage::from_rgba_unmultiplied([t.width() as usize, t.height() as usize], &t));
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(d) = self.play.query_duration::<gst::ClockTime>() { self.dur = d.nseconds() as f64 / 1e9; }
        if self.playing && !self.scrub { if let Some(p) = self.play.query_position::<gst::ClockTime>() { self.pos = p.nseconds() as f64 / 1e9; } }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));

        let last = self.files.len() - 1;
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let (space, left, right, up, down, m, f, l, esc) = ctx.input(|i| (i.key_pressed(Key::Space), i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight),
            i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::M), i.key_pressed(Key::F), i.key_pressed(Key::L), i.key_pressed(Key::Escape)));
        let mut fullscreen = f;
        if space { self.toggle_play(); }
        if left { self.seek(self.pos - 5.0, true); }
        if right { self.seek(self.pos + 5.0, true); }
        if up || down { self.volume = (self.volume + if up { 0.05 } else { -0.05 }).clamp(0.0, 1.0); self.sound(); }
        if m { self.muted = !self.muted; self.sound(); }
        if l { self.looping = !self.looping; }
        if esc { ctx.send_viewport_cmd(if full { egui::ViewportCommand::Fullscreen(false) } else { egui::ViewportCommand::Close }); }

        let audio = self.tex.is_none() && kind(&self.files[self.at]) == "audio";
        let moving = ctx.input(|i| i.pointer.time_since_last_movement() < 2.5 || i.pointer.any_down());
        let show = audio || !self.playing || self.scrub || moving || ctx.memory(|m| m.any_popup_open());
        let vis = ctx.animate_bool_with_time(egui::Id::new("vis"), show, 0.2);
        let name = self.files[self.at].file_name().unwrap_or_default().to_string_lossy().into_owned();

        egui::CentralPanel::default().frame(egui::Frame::none().fill(if audio { SIDE } else { Color32::BLACK })).show(ctx, |ui| {
            let (area, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click());
            if !show && resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::None); }
            if let Some(t) = &self.tex {
                let size = t.size_vec2();
                egui::Image::new(t).paint_at(ui, Rect::from_center_size(area.center(), size * (area.width() / size.x).min(area.height() / size.y)));
            } else if audio {
                let side = (area.height() - 300.0).clamp(120.0, 300.0);
                let tile = Rect::from_center_size(area.center() - vec2(0.0, 50.0), vec2(side, side));
                match &self.cover_tex {
                    Some(c) => egui::Image::new(c).rounding(24.0).paint_at(ui, Rect::from_center_size(tile.center(), c.size_vec2() * (side / c.size_vec2().max_elem()))),
                    None => { ui.painter().rect_filled(tile, 24.0, Color32::from_rgb(0x1f, 0x3b, 0x5e)); icon(ui, "audio", tile.center(), side * 0.4, Color32::WHITE); }
                }
                let title = if self.title.is_empty() { Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { self.title.clone() };
                let sub = [self.artist.as_str(), self.album.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("  ·  ");
                ui.painter().text(tile.center_bottom() + vec2(0.0, 36.0), egui::Align2::CENTER_CENTER, title, egui::FontId::proportional(24.0), Color32::WHITE);
                ui.painter().text(tile.center_bottom() + vec2(0.0, 68.0), egui::Align2::CENTER_CENTER, sub, egui::FontId::proportional(15.0), MUTED);
            }
            if !self.error.is_empty() { ui.painter().text(area.center_bottom() - vec2(0.0, 120.0), egui::Align2::CENTER_BOTTOM, &self.error, egui::FontId::proportional(14.0), Color32::LIGHT_RED); }
            if resp.double_clicked() { fullscreen = true; }
            if resp.clicked() { self.toggle_play(); }
            if !audio && !self.playing && !self.scrub && self.tex.is_some() {
                ui.painter().circle_filled(area.center(), 44.0, Color32::from_black_alpha(150));
                icon(ui, "play", area.center() + vec2(3.0, 0.0), 40.0, Color32::WHITE);
            }
            if vis > 0.01 {
                if !audio {
                    scrim(ui, Rect::from_min_size(area.min, vec2(area.width(), 90.0)), (150.0 * vis) as u8, 0);
                    scrim(ui, Rect::from_min_max(egui::pos2(area.left(), area.bottom() - 180.0), area.max), 0, (210.0 * vis) as u8);
                    let tint = Color32::from_white_alpha((255.0 * vis) as u8);
                    ui.painter().text(area.left_top() + vec2(24.0, 24.0), egui::Align2::LEFT_TOP, &name, egui::FontId::proportional(16.0), tint);
                    ui.painter().text(area.right_top() + vec2(-24.0, 24.0), egui::Align2::RIGHT_TOP, format!("{} of {}", self.at + 1, self.files.len()), egui::FontId::proportional(13.0), tint.gamma_multiply(0.7));
                }
                let c = Rect::from_min_max(egui::pos2(area.left() + 24.0, area.bottom() - 104.0), egui::pos2(area.right() - 24.0, area.bottom() - 14.0));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(c), |ui| {
                    ui.set_opacity(vis);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let dur = self.dur.max(0.1);
                    let (pick, done, drag) = scrubber(ui, ui.available_width(), (self.pos / dur) as f32, |f| clock(f as f64 * dur));
                    self.scrub = drag;
                    if let Some(fr) = pick { self.seek(fr as f64 * dur, done); }
                    ui.horizontal(|ui| {
                        if button(ui, "prev", "Previous file", false) { self.step(ctx, last); }
                        let (r, p) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
                        ui.painter().circle_filled(r.center(), 22.0, if p.hovered() { blue() } else { deep() });
                        icon(ui, if self.playing { "pause" } else { "play" }, r.center() + if self.playing { vec2(0.0, 0.0) } else { vec2(1.5, 0.0) }, 20.0, Color32::WHITE);
                        if p.on_hover_text("Play or pause (Space)").clicked() { self.toggle_play(); }
                        if button(ui, "next", "Next file", false) { self.step(ctx, 1); }
                        if button(ui, "rewind", "Back 10 seconds", false) { self.seek(self.pos - 10.0, true); }
                        if button(ui, "forward", "Forward 10 seconds", false) { self.seek(self.pos + 10.0, true); }
                        ui.label(RichText::new(format!("{} / {}", clock(self.pos), clock(self.dur))).color(Color32::from_gray(225)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if button(ui, "fit", "Fullscreen (F)", false) { fullscreen = true; }
                            if button(ui, "loop", "Loop (L)", self.looping) { self.looping = !self.looping; }
                            let sp = ui.add(egui::Button::new(RichText::new(format!("{}×", self.speed)).color(Color32::WHITE)).fill(Color32::from_white_alpha(28)).min_size(vec2(54.0, 30.0)));
                            let id = ui.make_persistent_id("speed");
                            if sp.clicked() { ui.memory_mut(|m| m.toggle_popup(id)); }
                            let mut new = None;
                            egui::popup_above_or_below_widget(ui, id, &sp, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                                ui.set_min_width(72.0);
                                for v in SPEEDS { if ui.selectable_label(self.speed == v, format!("{v}×")).clicked() { new = Some(v); } }
                            });
                            if let Some(v) = new { self.speed = v; self.seek(self.pos, true); }
                            let (pick, _, _) = scrubber(ui, 90.0, if self.muted { 0.0 } else { self.volume as f32 }, |f| format!("{:.0}%", f * 100.0));
                            if let Some(v) = pick { self.volume = v as f64; self.muted = false; self.sound(); }
                            if button(ui, if self.muted || self.volume == 0.0 { "mute" } else { "volume" }, "Mute (M)", false) { self.muted = !self.muted; self.sound(); }
                        });
                    });
                });
            }
        });
        if fullscreen { ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full)); }
        *self.repeat.lock().unwrap() = (self.looping, self.speed);
        // Stop a focused button from also reacting to the shortcuts.
        ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
    }
}
