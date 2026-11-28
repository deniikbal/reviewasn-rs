use image::DynamicImage;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use crate::config::{baca_config, base_dir, simpan_config, Akun};
use crate::totp::{kode_totp, normalisasi_secret, sisa_detik};
use crate::ui::{p, pf, tanya};

const EKSTENSI: [&str; 5] = [".png", ".jpg", ".jpeg", ".bmp", ".webp"];

fn berekstensi(nama: &str) -> bool {
    let nama = nama.to_lowercase();
    EKSTENSI.iter().any(|e| nama.ends_with(e))
}

/// Cari QR otpauth:// di gambar. Kosong kalau tidak ada.
pub fn pindai_qr(img: &DynamicImage) -> String {
    let luma = img.to_luma8();
    let (w, h) = luma.dimensions();
    let mut prep = rqrr::PreparedImage::prepare_from_greyscale(w as usize, h as usize, |x, y| {
        luma.get_pixel(x as u32, y as u32)[0]
    });
    let grids = prep.detect_grids();
    for g in grids {
        if let Ok((_meta, content)) = g.decode() {
            if content.starts_with("otpauth://") || content.starts_with("otpauth-migration://") {
                return content;
            }
        }
    }
    String::new()
}

pub fn bytes_to_img(b: &[u8]) -> Option<DynamicImage> {
    image::load_from_memory(b).ok()
}

/// Scan satu file; kembalikan isi QR mentah (bukan secret).
pub fn scan_file(nama: &str) -> String {
    pf(&format!(
        "\n  Scan file: {}\n",
        PathBuf::from(nama)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    ));
    let data = match fs::read(nama) {
        Ok(d) => d,
        Err(e) => {
            pf(&format!("      Gagal baca file: {e}\n"));
            return String::new();
        }
    };
    let Some(img) = bytes_to_img(&data) else {
        p("      Format gambar tidak dikenali.");
        return String::new();
    };
    let q = pindai_qr(&img);
    if q.is_empty() {
        p("      QR otpauth tidak ditemukan di gambar ini.");
        p("      (Pastikan QR terlihat utuh & cukup besar)");
        return String::new();
    }
    let secret = normalisasi_secret(&q);
    pf(&format!("  QR DITEMUKAN! Isi: {:.60}...\n", q));
    if secret.is_empty() {
        p("      Secret tidak bisa dibaca dari QR ini.");
        return String::new();
    }
    pf(&format!("  Secret: {secret}\n"));
    pf(&format!("  Kode MFA sekarang: {}\n", kode_totp(&secret)));
    q
}

pub async fn tangkap_qr(args: &[String]) {
    // Sub-mode 1: file gambar eksplisit di argumen.
    if !args.is_empty() {
        for f in args {
            if berekstensi(f) {
                scan_file(f);
            }
        }
        return;
    }

    // Sub-mode 2: pantau folder "qr".
    let folder_qr = base_dir().join("qr");
    if let Err(e) = fs::create_dir_all(&folder_qr) {
        pf(&format!("Gagal buat folder qr: {e}\n"));
        return;
    }

    p("==============================================");
    p("  PEMINDAI QR MFA DARI FOLDER");
    p("==============================================");
    pf(&format!("  Folder dipantau : {}\n", folder_qr.display()));
    p("  Cara pakai     :");
    p("    1. Simpan screenshot/foto QR ke folder 'qr' di samping");
    p("       aplikasi (png/jpg/jpeg/bmp/webp).");
    p("    2. Program otomatis memindai & menampilkan kode 6 digit.");
    p("    3. Salin kode ke SMARTASN. Kode berganti tiap 30 detik.");
    p("    4. Tekan Ctrl+C untuk keluar.");
    p("==============================================");
    p("");

    let mut terproses: HashSet<String> = HashSet::new();
    let mut secret_aktif = String::new();

    loop {
        if let Ok(entri) = fs::read_dir(&folder_qr) {
            for e in entri.flatten() {
                let nama = e.file_name().to_string_lossy().to_string();
                if e.path().is_dir() || terproses.contains(&nama) || !berekstensi(&nama) {
                    continue;
                }
                terproses.insert(nama.clone());
                let q = scan_file(&e.path().to_string_lossy());
                let secret = normalisasi_secret(&q);
                if !secret.is_empty() {
                    secret_aktif = secret;
                    let mut cfg = baca_config();
                    simpan_qr_ke_config(&mut cfg, &secret_aktif);
                }
            }
        }

        if !secret_aktif.is_empty() {
            let kode = kode_totp(&secret_aktif);
            let sisa = sisa_detik();
            print!("\r  Kode MFA: {kode}   (berlaku {sisa:2}d lagi) ");
            let _ = std::io::stdout().flush();
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Pasangkan secret dengan akun: 1 akun -> langsung; selain itu tanya NIP.
fn simpan_qr_ke_config(cfg: &mut crate::config::Config, secret: &str) {
    if cfg.akun.len() == 1 {
        cfg.akun[0].secret = secret.to_string();
        simpan_config(cfg);
        pf(&format!(
            "  Secret diperbarui untuk akun {}.\n",
            cfg.akun[0].nip
        ));
        return;
    }
    let nip = tanya("  NIP untuk akun ini: ");
    if let Some(a) = cfg.akun.iter_mut().find(|a| a.nip == nip) {
        a.secret = secret.to_string();
        simpan_config(cfg);
        pf(&format!("  Secret akun {nip} diperbarui.\n"));
        return;
    }
    cfg.akun.push(Akun {
        nip: nip.clone(),
        password: String::new(),
        secret: secret.to_string(),
    });
    simpan_config(cfg);
    pf(&format!(
        "  Akun baru {nip} ditambahkan (password belum diisi, jalankan --akun untuk melengkapi).\n"
    ));
}
