use crate::*;
use eframe::egui::{pos2, Align, Key, Pos2, Rect, Sense, Vec2};
use image::ImageDecoder;

type Loaded = (PathBuf, Result<(egui::ColorImage, Vec2), String>);

fn load(p: &Path, max: u32) -> Result<(egui::ColorImage, Vec2), String> {
    let read = || -> image::ImageResult<image::DynamicImage> {
        let mut dec = image::ImageReader::open(p)?.with_guessed_format()?.into_decoder()?;
        let turn = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut img = image::DynamicImage::from_decoder(dec)?;
        img.apply_orientation(turn);
        Ok(img)
    };
    let mut img = if is_svg(p) { svg_image(p, max.min(2048) as f32)? } else { read().map_err(|e| e.to_string())? };
    let real = vec2(img.width() as f32, img.height() as f32);
    if img.width().max(img.height()) > max { img = img.thumbnail(max, max); }
    let t = img.to_rgba8();
    Ok((egui::ColorImage::from_rgba_unmultiplied([t.width() as usize, t.height() as usize], &t), real))
}

pub struct Viewer {
    files: Vec<PathBuf>, at: usize,
    zoom: Option<f32>, shown: f32, pan: Vec2, turn: usize, follow: bool,
    tex: Option<(egui::TextureHandle, Vec2)>, error: String,
    req: mpsc::Sender<PathBuf>, res: mpsc::Receiver<Loaded>,
    thumbs: HashMap<PathBuf, Option<egui::TextureHandle>>,
    want: mpsc::Sender<PathBuf>, got: mpsc::Receiver<(PathBuf, Option<egui::ColorImage>)>,
}

impl Viewer {
    pub fn new(ctx: &egui::Context, path: PathBuf) -> Self {
        let mut files: Vec<PathBuf> = path.parent().and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| *p == path || (p.is_file() && kind(p) == "image" && !p.file_name().unwrap_or_default().to_string_lossy().starts_with('.'))).collect();
        files.sort_by_key(|p| s(p).to_lowercase());
        if files.is_empty() { files.push(path.clone()); }
        let at = files.iter().position(|p| *p == path).unwrap_or(0);
        let (req, rx) = mpsc::channel::<PathBuf>();
        let (tx, res) = mpsc::channel();
        let c = ctx.clone();
        let max = c.input(|i| i.max_texture_side).min(8192) as u32;
        std::thread::spawn(move || while let Ok(mut p) = rx.recv() {
            while let Ok(newer) = rx.try_recv() { p = newer; }
            let r = load(&p, max);
            let _ = tx.send((p, r));
            c.request_repaint();
        });
        let (want, wrx) = mpsc::channel::<PathBuf>();
        let (ttx, got) = mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || for p in wrx { let t = thumb(&p); let _ = ttx.send((p, t)); c.request_repaint(); });
        let mut v = Viewer { files, at, zoom: None, shown: 1.0, pan: Vec2::ZERO, turn: 0, follow: true, tex: None, error: String::new(), req, res, thumbs: HashMap::new(), want, got };
        v.show(ctx, at);
        v
    }
    fn show(&mut self, ctx: &egui::Context, at: usize) {
        self.at = at;
        (self.zoom, self.pan, self.turn, self.follow, self.tex) = (None, Vec2::ZERO, 0, true, None);
        self.error.clear();
        let p = self.files[at].clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(p.file_name().unwrap_or_default().to_string_lossy().into_owned()));
        let _ = self.req.send(p);
    }
    fn step(&mut self, ctx: &egui::Context, by: usize) { self.show(ctx, (self.at + by) % self.files.len()); }
    /// Zoom while keeping the point `from_centre` still.
    fn scale(&mut self, factor: f32, from_centre: Vec2) {
        let new = (self.shown * factor).clamp(0.02, 32.0);
        self.pan = (self.pan - from_centre) * (new / self.shown) + from_centre;
        (self.zoom, self.shown) = (Some(new), new);
    }
}

pub fn tool(ui: &mut egui::Ui, ic: &str, hint: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(r, 8.0, RAISED); }
    icon(ui, ic, r.center(), 18.0, Color32::from_gray(215));
    resp.on_hover_text(hint).clicked()
}

impl eframe::App for Viewer {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok((p, r)) = self.res.try_recv() {
            if p != self.files[self.at] { continue; }
            match r {
                Ok((img, real)) => self.tex = Some((ctx.load_texture("photo", img, Default::default()), real)),
                Err(e) => self.error = format!("Can't open this image: {e}"),
            }
        }
        while let Ok((p, img)) = self.got.try_recv() {
            if let Some(img) = img { let t = ctx.load_texture(s(&p), img, Default::default()); self.thumbs.insert(p, Some(t)); }
        }
        let last = self.files.len() - 1;
        let (next, prev, cw, ccw, fit, real, bigger, smaller, esc) = ctx.input(|i| (
            i.key_pressed(Key::ArrowRight), i.key_pressed(Key::ArrowLeft),
            i.key_pressed(Key::R) && !i.modifiers.shift, i.key_pressed(Key::R) && i.modifiers.shift,
            i.key_pressed(Key::Num0), i.key_pressed(Key::Num1),
            i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals), i.key_pressed(Key::Minus), i.key_pressed(Key::Escape)));
        if next { self.step(ctx, 1); }
        if prev { self.step(ctx, last); }
        if cw { self.turn = (self.turn + 1) % 4; self.zoom = None; self.pan = Vec2::ZERO; }
        if ccw { self.turn = (self.turn + 3) % 4; self.zoom = None; self.pan = Vec2::ZERO; }
        if fit { self.zoom = None; self.pan = Vec2::ZERO; }
        if real { self.zoom = Some(1.0); self.pan = Vec2::ZERO; }
        if bigger { self.scale(1.25, Vec2::ZERO); }
        if smaller { self.scale(0.8, Vec2::ZERO); }
        if esc { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
        let bar = egui::Frame::none().fill(SIDE).inner_margin(10.0);

        egui::TopBottomPanel::top("tools").frame(bar).show(ctx, |ui| ui.horizontal(|ui| {
            if tool(ui, "left", "Previous (Left)") { self.step(ctx, last); }
            if tool(ui, "right", "Next (Right)") { self.step(ctx, 1); }
            ui.label(RichText::new(format!("{} of {}", self.at + 1, self.files.len())).color(MUTED));
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, "fit", "Fit to window (0)") { self.zoom = None; self.pan = Vec2::ZERO; }
                if tool(ui, "plus", "Zoom in") { self.scale(1.25, Vec2::ZERO); }
                ui.label(format!("{:.0}%", self.shown * 100.0));
                if tool(ui, "minus", "Zoom out") { self.scale(0.8, Vec2::ZERO); }
                ui.separator();
                if tool(ui, "rotate-right", "Rotate right (R)") { self.turn = (self.turn + 1) % 4; self.zoom = None; self.pan = Vec2::ZERO; }
                if tool(ui, "rotate-left", "Rotate left (Shift+R)") { self.turn = (self.turn + 3) % 4; self.zoom = None; self.pan = Vec2::ZERO; }
                let name = self.files[self.at].file_name().unwrap_or_default().to_string_lossy().into_owned();
                ui.add(egui::Label::new(RichText::new(name).color(Color32::WHITE)).truncate());
            });
        }));

        egui::TopBottomPanel::bottom("strip").frame(bar).show(ctx, |ui| {
            ui.style_mut().always_scroll_the_only_direction = true;
            let follow = std::mem::take(&mut self.follow);
            let mut pick = None;
            egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| ui.horizontal(|ui| {
                for (n, p) in self.files.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::click());
                    if follow && n == self.at { resp.scroll_to_me(Some(Align::Center)); }
                    if !ui.is_rect_visible(r) { continue; }
                    ui.painter().rect_filled(r, 8.0, RAISED);
                    if !self.thumbs.contains_key(p) { self.thumbs.insert(p.clone(), None); let _ = self.want.send(p.clone()); }
                    match self.thumbs.get(p).and_then(|t| t.as_ref()) {
                        Some(t) => { let fitted = snap(ui, Rect::from_center_size(r.center(), t.size_vec2() * (64.0 / t.size_vec2().max_elem()))); egui::Image::new(t).paint_at(ui, fitted) }
                        None => icon(ui, "image", r.center(), 32.0, Color32::WHITE),
                    }
                    if n == self.at { ui.painter().rect_stroke(r, 8.0, egui::Stroke::new(2.0_f32, blue())); }
                    if resp.clicked() { pick = Some(n); }
                }
            }));
            if let Some(n) = pick { self.show(ctx, n); }
        });

        egui::CentralPanel::default().frame(egui::Frame::none().fill(Color32::from_rgb(0x0f, 0x10, 0x12))).show(ctx, |ui| {
            let (area, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
            let Some((tex, real_size)) = self.tex.clone() else {
                let msg = if self.error.is_empty() { "Loading…" } else { &self.error };
                ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(15.0), MUTED);
                return;
            };
            let size = if self.turn % 2 == 1 { vec2(real_size.y, real_size.x) } else { real_size };
            self.shown = self.zoom.unwrap_or_else(|| (area.width() / size.x).min(area.height() / size.y).min(1.0));
            if let Some(cursor) = resp.hover_pos() {
                let f = ctx.input(|i| (i.smooth_scroll_delta.y * 0.004).exp() * i.zoom_delta());
                if f != 1.0 { self.scale(f, cursor - area.center()); }
            }
            if resp.dragged() { self.pan += resp.drag_delta(); }
            if resp.double_clicked() { self.zoom = if self.zoom.is_some() { None } else { Some(1.0) }; self.pan = Vec2::ZERO; }
            let r = Rect::from_center_size(area.center() + self.pan, size * self.shown);
            let corners: [Pos2; 4] = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
            let uv = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];
            let mut mesh = egui::Mesh::with_texture(tex.id());
            for i in 0..4 { mesh.vertices.push(egui::epaint::Vertex { pos: corners[i], uv: uv[(i + 4 - self.turn) % 4], color: Color32::WHITE }); }
            mesh.indices = vec![0, 1, 2, 0, 2, 3];
            ui.painter_at(area).add(egui::Shape::mesh(mesh));
        });
    }
}
