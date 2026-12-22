//! The "Open" / "Save As" dialog mode.
use eframe::egui::{self, Color32};
use std::{ffi::OsString, io::Write, os::unix::ffi::OsStrExt, path::{Path, PathBuf}};

/// Label and rules; a rule is (0, glob) or (1, MIME type).
pub type Filter = (String, Vec<(u32, String)>);

pub struct Pick { pub mode: String, pub multiple: bool, pub title: String, label: String, pub name: String, pub dir: PathBuf, filters: Vec<Filter>, filter: usize, replace: Option<PathBuf> }
#[derive(Default)]
pub struct Bar { pub accept: bool, pub cancel: bool, pub refilter: bool }

impl Pick {
    pub fn from_args(mut a: impl Iterator<Item = OsString>) -> Self {
        let mut next = || a.next().unwrap_or_default();
        let text = |s: OsString| s.to_string_lossy().into_owned();
        let (mode, multiple, title, label, name, dir) = (text(next()), next() == "1", text(next()), text(next()), text(next()), PathBuf::from(next()));
        let filter = text(next()).parse().unwrap_or(0);
        let filters = a.map(|f| { let f = text(f); let mut l = f.split('\n');
            (l.next().unwrap_or_default().to_string(), l.filter_map(|r| r.split_once(':').map(|(k, p)| (k.parse().unwrap_or(0), p.to_string()))).collect()) }).collect();
        let title = if title.is_empty() { "Choose a file".into() } else { title };
        let label = if !label.is_empty() { label } else { match mode.as_str() { "save" => "Save", "folder" => "Select Folder", _ => "Open" }.into() };
        Pick { mode, multiple, title, label, name, dir, filters, filter, replace: None }
    }
    pub fn shows(&self, p: &Path, dir: bool) -> bool {
        if dir { return true; }
        if self.mode == "folder" { return false; }
        let Some((_, rules)) = self.filters.get(self.filter) else { return true };
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mime = mime_guess::from_path(p).first_or_octet_stream();
        let any_case = glob::MatchOptions { case_sensitive: false, ..Default::default() };
        rules.iter().any(|(k, r)| if *k == 0 { glob::Pattern::new(r).is_ok_and(|g| g.matches_with(&name, any_case)) }
            else { r == mime.essence_str() || r.strip_suffix("/*") == Some(mime.type_().as_str()) })
    }
    pub fn clicked(&mut self, p: &Path) {
        self.replace = None;
        if self.mode == "save" && !p.is_dir() { self.name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); }
    }
    /// Prints the result and quits, or returns the folder to step into.
    pub fn accept(&mut self, sel: &[PathBuf], here: &Path) -> Option<PathBuf> {
        let one_dir = sel.first().filter(|p| sel.len() == 1 && p.is_dir()).cloned();
        let paths: Vec<PathBuf> = match self.mode.as_str() {
            "folder" => { let dirs: Vec<PathBuf> = sel.iter().filter(|p| p.is_dir()).cloned().collect(); if dirs.is_empty() { vec![here.into()] } else { dirs } }
            "save" => {
                if self.name.trim().is_empty() { return one_dir; }
                let to = here.join(&self.name);
                if to.is_dir() { return Some(to); }
                if to.exists() && self.replace.as_ref() != Some(&to) { self.replace = Some(to); return None; }
                vec![to]
            }
            _ => { if one_dir.is_some() { return one_dir; } sel.iter().filter(|p| !p.is_dir()).cloned().collect() }
        };
        if paths.is_empty() { return None; }
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "{}\0", self.filter);
        for p in paths { let _ = out.write_all(p.as_os_str().as_bytes()); let _ = out.write_all(&[0]); }
        let _ = out.flush();
        std::process::exit(0)
    }
    pub fn bar(&mut self, ctx: &egui::Context, sel: &[PathBuf]) -> Bar {
        let mut b = Bar::default();
        egui::TopBottomPanel::bottom("pick").frame(egui::Frame::none().fill(crate::SIDE).inner_margin(14.0)).show(ctx, |ui| {
            if self.mode == "save" {
                let r = crate::field(ui, &mut self.name, "File name");
                if r.changed() { self.replace = None; }
                b.accept |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.add_space(4.0);
            }
            ui.horizontal(|ui| {
                if !self.filters.is_empty() {
                    let before = self.filter;
                    egui::ComboBox::from_id_salt("filter").width(220.0).selected_text(self.filters.get(before).map_or("", |f| &f.0))
                        .show_ui(ui, |ui| for (i, f) in self.filters.iter().enumerate() { ui.selectable_value(&mut self.filter, i, &f.0); });
                    b.refilter = before != self.filter;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ready = match self.mode.as_str() { "save" => !self.name.trim().is_empty(), "folder" => true, _ => !sel.is_empty() };
                    b.accept |= crate::primary(ui, if self.replace.is_some() { "Replace" } else { &self.label }, ready);
                    b.cancel = ui.button("Cancel").clicked();
                    if self.replace.is_some() { ui.colored_label(Color32::LIGHT_RED, "That file already exists."); }
                    else if sel.len() > 1 { ui.colored_label(crate::MUTED, format!("{} selected", sel.len())); }
                });
            });
        });
        b
    }
}

/// Click selects one, Ctrl toggles, Shift takes everything from the first pick to the clicked one.
pub fn select(sel: &mut Vec<PathBuf>, p: &Path, m: egui::Modifiers, order: &[PathBuf]) {
    let at = |x: &Path| order.iter().position(|o| o == x);
    if m.shift {
        if let Some((first, a, b)) = sel.first().and_then(|f| Some((f.clone(), at(f)?, at(p)?))) {
            *sel = order[a.min(b)..=a.max(b)].to_vec();
            sel.retain(|x| *x != first);
            sel.insert(0, first); // the first pick stays the anchor
            return;
        }
    }
    if m.command { if let Some(i) = sel.iter().position(|x| x == p) { sel.remove(i); } else { sel.push(p.into()); } }
    else { *sel = vec![p.into()]; }
}
