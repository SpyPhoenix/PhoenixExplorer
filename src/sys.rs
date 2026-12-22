use std::{fs, path::PathBuf, process::Command};

pub fn home() -> PathBuf { PathBuf::from(std::env::var("HOME").unwrap_or("/".into())) }

pub struct Drive { pub name: String, pub mount: PathBuf, pub size: u64, pub used: u64 }

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    line.split(&format!("{key}=\"")).nth(1).and_then(|s| s.split('"').next()).unwrap_or("")
}

pub fn drives() -> Vec<Drive> {
    let out = Command::new("lsblk").args(["-Pbo", "NAME,PKNAME,MOUNTPOINTS,FSSIZE,FSUSED,MODEL"]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.lines().filter_map(|l| {
        let all: Vec<&str> = field(l, " MOUNTPOINTS").split("\\x0a").collect();
        let mount = if all.contains(&"/") { "/" } else { all[0] };
        if !mount.starts_with('/') || mount.starts_with("/boot") { return None; }
        let parent = field(l, "PKNAME");
        let model = text.lines().find(|p| p.starts_with(&format!("NAME=\"{parent}\""))).map(|p| field(p, "MODEL")).unwrap_or("");
        Some(Drive {
            name: if model.is_empty() { mount.into() } else if mount == "/" { model.into() } else { format!("{model} ({})", mount.rsplit('/').next().unwrap_or("")) },
            mount: mount.into(),
            size: field(l, "FSSIZE").parse().unwrap_or(0),
            used: field(l, "FSUSED").parse().unwrap_or(0),
        })
    }).collect()
}

/// Only USB network adapters and phones: mice, keyboards and hubs stay out.
pub fn usb() -> Vec<String> {
    let all: Vec<_> = fs::read_dir("/sys/bus/usb/devices").into_iter().flatten().flatten().collect();
    let mut v: Vec<String> = all.iter().filter(|d| {
        let prefix = format!("{}:", d.file_name().to_string_lossy());
        all.iter().any(|i| i.file_name().to_string_lossy().starts_with(&prefix)
            && (i.path().join("net").exists() || fs::read_to_string(i.path().join("bInterfaceClass")).is_ok_and(|c| c.trim() == "06")))
    }).filter_map(|d| fs::read_to_string(d.path().join("product")).ok()).map(|s| s.trim().to_string()).collect();
    v.sort();
    v
}
