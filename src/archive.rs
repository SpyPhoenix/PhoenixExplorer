//! Making and unpacking archives. Both run in their own process (`--compress`, `--extract`), so they finish even if the window closes.
use std::{ffi::OsString, fs, io::Write, os::unix::ffi::{OsStrExt, OsStringExt}, path::{Path, PathBuf}, process::{Command, Stdio}};

/// Everything bsdtar opens.
const ARCHIVES: [&str; 17] = [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tar.lz4", ".tar.lzma", ".tar.lz", ".tar", ".tgz", ".tbz2", ".txz", ".tzst", ".zip", ".7z", ".rar", ".iso", ".cpio"];
/// Single compressed files, with the tool for each.
const SINGLE: [(&str, &str); 4] = [(".gz", "gzip"), (".bz2", "bzip2"), (".xz", "xz"), (".zst", "zstd")];

fn text(e: std::io::Error) -> String { e.to_string() }

/// The file name without its archive ending, or None if it isn't an archive.
pub fn stem(p: &Path) -> Option<String> {
    let name = p.file_name()?.to_string_lossy();
    let low = name.to_ascii_lowercase();
    let end = ARCHIVES.iter().chain(SINGLE.iter().map(|(e, _)| e)).find(|e| low.ends_with(**e))?;
    let stem = &name[..name.len() - end.len()];
    (!matches!(stem, "" | "." | "..")).then(|| stem.to_string())
}

fn unpack(archive: &Path, into: &Path, stem: &str) -> Result<(), String> {
    let low = archive.to_string_lossy().to_ascii_lowercase();
    let single = SINGLE.iter().find(|(e, _)| low.ends_with(e) && !ARCHIVES.iter().any(|a| low.ends_with(a)));
    let out = match single {
        Some((_, tool)) => Command::new(tool).arg("-dc").arg("--").arg(archive).stdin(Stdio::null()).stdout(fs::File::create(into.join(stem)).map_err(text)?).output(),
        // setsid: with no terminal, bsdtar fails on a password-protected archive instead of waiting for input.
        None => Command::new("setsid").args(["-w", "bsdtar", "-xf"]).arg(archive).arg("-C").arg(into).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).output(),
    }.map_err(text)?;
    if out.status.success() { return Ok(()); }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(if why.contains("assphrase") || why.contains("ncrypted") { "That archive is password-protected, which Phoenix can't open yet.".into() } else { format!("Couldn't extract: {}", why.trim()) })
}

/// A name in `dir` that isn't taken: "photos", then "photos 2".
fn free(dir: &Path, name: &Path, folder: bool) -> PathBuf {
    let (mut to, mut n) = (dir.join(name), 2);
    while to.symlink_metadata().is_ok() {
        let (stem, ext) = match (folder, name.file_stem(), name.extension()) { (false, Some(s), Some(e)) => (s, Some(e)), _ => (name.as_os_str(), None) };
        let mut next = stem.to_os_string();
        next.push(format!(" {n}"));
        if let Some(e) = ext { next.push("."); next.push(e); }
        (to, n) = (dir.join(next), n + 1);
    }
    to
}

/// One top-level item is kept as it is; several are wrapped in a folder named after the archive.
fn settle(temp: &Path, into: &Path, stem: &str) -> Result<PathBuf, String> {
    let mut found = fs::read_dir(temp).map_err(text)?.flatten();
    let first = found.next().ok_or("That archive is empty.")?;
    let (from, name) = if found.next().is_none() { (first.path(), first.file_name()) } else { (temp.to_path_buf(), stem.into()) };
    let to = free(into, Path::new(&name), from.is_dir());
    fs::rename(from, &to).map_err(text)?;
    Ok(to)
}

fn run(archive: &Path, into: &Path) -> Result<PathBuf, String> {
    let stem = stem(archive).ok_or("That isn't an archive Phoenix can open.")?;
    fs::create_dir_all(into).map_err(text)?;
    // Unpack out of sight first: a failure leaves nothing half-done and loose files don't spill everywhere.
    let temp = into.join(format!(".phoenix-extract-{}", std::process::id()));
    fs::create_dir(&temp).map_err(text)?;
    let done = unpack(archive, &temp, &stem).and_then(|()| settle(&temp, into, &stem));
    let _ = fs::remove_dir_all(&temp);
    done
}

/// Packs items from one folder into an archive beside them; the ending picks the format.
fn compress(suffix: &str, files: &[PathBuf]) -> Result<PathBuf, String> {
    let folder = files.first().and_then(|f| f.parent()).ok_or("Nothing to compress.")?;
    let base = match files { [one] => one.file_name().ok_or("Nothing to compress.")?.to_os_string(), _ => "Archive".into() };
    // bsdtar reads a leading @ as "copy that archive in", so such names get ./ in front.
    let names = files.iter().filter_map(|f| f.file_name()).map(|n| if n.as_bytes().starts_with(b"@") { Path::new(".").join(n).into_os_string() } else { n.to_os_string() });
    let temp = folder.join(format!(".phoenix-compress-{}{suffix}", std::process::id()));
    let out = Command::new("bsdtar").args(["-a", "-cf"]).arg(&temp).arg("-C").arg(folder).arg("--").args(names).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).output().map_err(text);
    let done = out.and_then(|o| {
        if !o.status.success() { return Err(format!("Couldn't compress: {}", String::from_utf8_lossy(&o.stderr).trim())); }
        // "photos.zip", then "photos 2.zip".
        let (mut to, mut n) = (base.clone(), 2);
        to.push(suffix);
        while folder.join(&to).symlink_metadata().is_ok() {
            to = base.clone();
            to.push(format!(" {n}{suffix}"));
            n += 1;
        }
        let to = folder.join(to);
        fs::rename(&temp, &to).map_err(text)?;
        Ok(to)
    });
    let _ = fs::remove_file(&temp);
    done
}

/// `--extract <archive> <folder>` or `--compress <ending> <files…>`: prints the path it made.
pub fn cli(extracting: bool, mut args: impl Iterator<Item = OsString>) -> ! {
    let first = args.next().unwrap_or_default();
    let done = if extracting { run(Path::new(&first), &PathBuf::from(args.next().unwrap_or_default())) }
        else { compress(&first.to_string_lossy(), &args.map(PathBuf::from).collect::<Vec<_>>()) };
    match done {
        Ok(p) => { let _ = std::io::stdout().write_all(p.as_os_str().as_bytes()); std::process::exit(0) }
        Err(e) => { eprintln!("{e}"); std::process::exit(1) }
    }
}

/// Runs `cli` in a new process and returns what it made.
fn child(args: Vec<OsString>) -> Result<PathBuf, String> {
    let out = std::env::current_exe().and_then(|x| Command::new(x).args(args).output()).map_err(text)?;
    if out.status.success() { Ok(OsString::from_vec(out.stdout).into()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}
pub fn extract_in_child(archive: &Path, into: &Path) -> Result<PathBuf, String> { child(vec!["--extract".into(), archive.into(), into.into()]) }
pub fn compress_in_child(files: &[PathBuf], suffix: &str) -> Result<PathBuf, String> {
    child(["--compress".into(), suffix.into()].into_iter().chain(files.iter().map(OsString::from)).collect())
}
