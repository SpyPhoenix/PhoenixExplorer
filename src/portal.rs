//! XDG file chooser portal: apps ask over D-Bus, Phoenix opens in picker mode and returns the paths.
use std::{collections::HashMap, ffi::OsString, os::unix::ffi::{OsStrExt, OsStringExt}, path::{Path, PathBuf}};
use zbus::zvariant::{ObjectPath, OwnedValue, Value};
use crate::picker::Filter;

type Options = HashMap<String, OwnedValue>;
type Reply = (u32, HashMap<String, Value<'static>>);

fn get<T: TryFrom<OwnedValue>>(o: &Options, k: &str) -> Option<T> { o.get(k)?.try_clone().ok()?.try_into().ok() }
/// Paths arrive as NUL-terminated byte strings.
fn path(mut b: Vec<u8>) -> PathBuf { while b.last() == Some(&0) { b.pop(); } OsString::from_vec(b).into() }
fn uri(p: &Path) -> String {
    p.as_os_str().as_bytes().iter().fold("file://".into(), |mut s: String, &b| {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { s.push(b as char) } else { s += &format!("%{b:02X}") }
        s
    })
}

async fn ask(mode: &str, title: &str, o: &Options) -> Reply {
    let file = get::<Vec<u8>>(o, "current_file").map(path);
    let dir = get::<Vec<u8>>(o, "current_folder").map(path).or_else(|| file.as_ref()?.parent().map(Into::into))
        .unwrap_or_else(|| if mode == "save" { crate::sys::home().join("Downloads") } else { crate::sys::home() });
    let name: String = get(o, "current_name").or_else(|| Some(file.as_ref()?.file_name()?.to_string_lossy().into_owned())).unwrap_or_default();
    let mut filters: Vec<Filter> = get(o, "filters").unwrap_or_default();
    let current = get::<Filter>(o, "current_filter").map_or(0, |c| filters.iter().position(|f| *f == c).unwrap_or_else(|| { filters.push(c); filters.len() - 1 }));
    let Ok(exe) = std::env::current_exe() else { return (2, HashMap::new()) };
    let mut cmd = async_process::Command::new(exe);
    cmd.args(["--pick", mode, if get(o, "multiple").unwrap_or(false) { "1" } else { "0" }, title]);
    cmd.arg(get::<String>(o, "accept_label").unwrap_or_default().replace('_', "")).arg(name).arg(dir).arg(current.to_string());
    for (label, rules) in &filters { cmd.arg(rules.iter().fold(label.clone(), |s, (k, p)| format!("{s}\n{k}:{p}"))); }
    let Ok(out) = cmd.output().await else { return (2, HashMap::new()) };
    // Output: filter index, then one path per NUL-terminated field. Nothing means cancelled.
    let mut parts = out.stdout.split(|b| *b == 0).filter(|p| !p.is_empty());
    let index = parts.next().and_then(|p| std::str::from_utf8(p).ok()?.parse::<usize>().ok());
    let paths: Vec<PathBuf> = parts.map(|p| path(p.to_vec())).collect();
    if paths.is_empty() { return (1, HashMap::new()); }
    let uris: Vec<String> = match get::<Vec<Vec<u8>>>(o, "files") {
        Some(names) => names.into_iter().map(|n| uri(&paths[0].join(path(n)))).collect(),
        None => paths.iter().map(|p| uri(p)).collect(),
    };
    let mut res = HashMap::from([("uris".to_string(), Value::from(uris))]);
    if let Some(f) = index.and_then(|i| filters.get(i)) { res.insert("current_filter".into(), Value::from(f.clone())); }
    (0, res)
}

struct Chooser;
#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Chooser {
    async fn open_file(&self, _handle: ObjectPath<'_>, _app: &str, _parent: &str, title: &str, options: Options) -> Reply {
        ask(if get(&options, "directory").unwrap_or(false) { "folder" } else { "open" }, title, &options).await
    }
    async fn save_file(&self, _handle: ObjectPath<'_>, _app: &str, _parent: &str, title: &str, options: Options) -> Reply { ask("save", title, &options).await }
    async fn save_files(&self, _handle: ObjectPath<'_>, _app: &str, _parent: &str, title: &str, options: Options) -> Reply { ask("folder", title, &options).await }
}

/// What browsers and other apps call for "Show in Folder".
struct FileManager;
fn local(uris: Vec<String>) -> impl Iterator<Item = PathBuf> {
    uris.into_iter().filter_map(|u| if u.starts_with('/') { Some(u.into()) } else { gstreamer::glib::filename_from_uri(&u).ok().map(|x| x.0) })
}
fn window(args: impl IntoIterator<Item = OsString>) {
    if let Ok(exe) = std::env::current_exe() { let _ = async_process::Command::new(exe).args(args).spawn(); }
}
/// One window per folder, with its files selected.
fn reveal(uris: Vec<String>) {
    let mut folders: HashMap<PathBuf, Vec<OsString>> = HashMap::new();
    for p in local(uris) { if let Some(dir) = p.parent() { folders.entry(dir.into()).or_default().push(p.into()); } }
    for files in folders.into_values() { window(std::iter::once("--select".into()).chain(files)); }
}
#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    async fn show_folders(&self, uris: Vec<String>, _startup_id: &str) { for p in local(uris) { window([p.into()]); } }
    async fn show_items(&self, uris: Vec<String>, _startup_id: &str) { reveal(uris) }
    async fn show_item_properties(&self, uris: Vec<String>, _startup_id: &str) { reveal(uris) }
}

pub fn serve() -> zbus::Result<()> {
    use zbus::fdo::RequestNameFlags as Flag;
    let connection = zbus::blocking::connection::Builder::session()?
        .serve_at("/org/freedesktop/portal/desktop", Chooser)?
        .serve_at("/org/freedesktop/FileManager1", FileManager)?
        .build()?;
    // A second copy of the service stops here.
    connection.request_name_with_flags("org.freedesktop.impl.portal.desktop.phoenix", Flag::DoNotQueue.into())?;
    // Queued if GNOME Files has it, so it passes to Phoenix when Files quits. Never handed back.
    connection.request_name_with_flags("org.freedesktop.FileManager1", Flag::ReplaceExisting.into())?;
    loop { std::thread::park(); }
}
