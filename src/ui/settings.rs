//! Small persisted preferences (a key file in the user config dir; no
//! GSettings schema to install, so `cargo run` and Flatpak both just work).

use std::path::PathBuf;

use gtk::glib;

fn path() -> PathBuf {
    glib::user_config_dir().join("csview").join("settings.ini")
}

fn load() -> glib::KeyFile {
    let kf = glib::KeyFile::new();
    let _ = kf.load_from_file(path(), glib::KeyFileFlags::KEEP_COMMENTS);
    kf
}

pub fn wrap() -> bool {
    load().boolean("view", "wrap").unwrap_or(false)
}

pub fn set_wrap(on: bool) {
    let kf = load();
    kf.set_boolean("view", "wrap", on);
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = kf.save_to_file(&p) {
        eprintln!("csview: couldn't save settings to {}: {e}", p.display());
    }
}
