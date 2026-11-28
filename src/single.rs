use fs2::FileExt;
use std::fs::{self, File, OpenOptions};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use crate::config::{control_path, lock_path};
use crate::ui::p;

static LOCK: OnceLock<File> = OnceLock::new();

/// Pastikan hanya satu instance yang berjalan. Instance lama diminta keluar
/// lewat file kontrol, lalu lock diambil alih.
pub fn pastikan_satu_instance() {
    let lock = lock_path();
    let control = control_path();

    // File kontrol basi dari proses sebelumnya tidak boleh mematikan proses ini.
    let _ = fs::remove_file(&control);

    let deadline = SystemTime::now() + Duration::from_secs(20);
    let mut sudah_sinyal = false;
    loop {
        if let Ok(f) = OpenOptions::new().create(true).read(true).write(true).open(&lock) {
            if f.try_lock_exclusive().is_ok() {
                let _ = LOCK.set(f);
                let _ = fs::remove_file(&control);
                return;
            }
        }

        if !sudah_sinyal {
            sinyal_keluar();
            sudah_sinyal = true;
        }
        if SystemTime::now() > deadline {
            p("ERROR: instance ReviewASN lain masih berjalan.");
            p("       Tutup jendela ReviewASN yang lama, lalu jalankan lagi.");
            std::process::exit(1);
        }
        p("Instance lain terdeteksi, memintanya keluar...");
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn sinyal_keluar() {
    let _ = fs::write(control_path(), "quit");
}

/// Task background: keluar bila instance baru menulis "quit".
pub fn pantau_kontrol() {
    if LOCK.get().is_none() {
        return;
    }
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let path = control_path();
            let Ok(st) = fs::metadata(&path) else {
                continue;
            };
            let basi = st
                .modified()
                .ok()
                .and_then(|m| SystemTime::now().duration_since(m).ok())
                .map(|d| d > Duration::from_secs(30))
                .unwrap_or(false);
            if basi {
                let _ = fs::remove_file(&path);
                continue;
            }
            if let Ok(data) = fs::read_to_string(&path) {
                if data.trim() == "quit" {
                    let _ = fs::remove_file(&path);
                    p("\nInstance baru diminta jalan — aplikasi ini keluar otomatis.");
                    std::process::exit(0);
                }
            }
        }
    });
}
