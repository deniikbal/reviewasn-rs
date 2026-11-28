use std::io::{self, Write};

use chromiumoxide::browser::BrowserConfig;

use reviewasn_rs::config::{self, baca_config, base_dir, config_path, simpan_config, Akun, Config};
use reviewasn_rs::totp::{kode_totp, normalisasi_secret};
use reviewasn_rs::ui::{p, pf, tanya, tanya_rahasia};
use reviewasn_rs::{browser, probe, qr, single, telegram};

fn baca_baris() -> String {
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
    line.trim().to_string()
}

fn wizard_akun(cfg: &mut Config) {
    p("\n--- Tambah akun ---");
    let nip = tanya("NIP                : ");
    if cfg.akun.iter().any(|a| a.nip == nip) {
        p("  NIP ini sudah terdaftar.");
        return;
    }
    let sandi = tanya_rahasia("Password SMARTASN  : ");

    let secret = loop {
        let mentah = tanya_rahasia("Secret MFA         : ");
        let secret = normalisasi_secret(&mentah);
        if !secret.is_empty() {
            break secret;
        }
        p("  Secret tidak dikenali. Contoh: JBSWY3DPEHPK3PXP,");
        p("  otpauth://totp/...?secret=XXX, atau hasil ekspor");
        p("  otpauth-migration://offline?data=...");
    };

    pf(&format!("\n  Kode MFA sekarang  : {}\n", kode_totp(&secret)));
    print!("  Cocok dengan authenticator? (Y/n) ");
    let _ = io::stdout().flush();
    let jawab = baca_baris();
    if jawab.eq_ignore_ascii_case("n") {
        p("  Akun TIDAK disimpan. Ulangi dan cek secret-nya.");
        return;
    }
    cfg.akun.push(Akun {
        nip: nip.clone(),
        password: sandi,
        secret,
    });
    simpan_config(cfg);
    pf(&format!("  Akun {nip} tersimpan.\n"));
}

fn pastikan_ada_akun(mut cfg: Config) -> Config {
    while cfg.akun.is_empty() {
        p("Belum ada akun tersimpan. Kita buat dulu.");
        wizard_akun(&mut cfg);
        if cfg.akun.is_empty() {
            p("Masih belum ada akun. Coba lagi.");
        }
    }
    cfg
}

fn pilih_akun(cfg: &Config) -> Vec<Akun> {
    pf(&format!("\nAkun tersimpan: {}\n", cfg.akun.len()));
    for (i, a) in cfg.akun.iter().enumerate() {
        pf(&format!("  {}. {}\n", i + 1, a.nip));
    }
    print!("  0. Semua berurutan\nPilihan (nomor): ");
    let _ = io::stdout().flush();
    let pil = baca_baris();
    let Ok(nomor) = pil.parse::<usize>() else {
        p("  Pilihan tidak ada.");
        return Vec::new();
    };
    if nomor > cfg.akun.len() {
        p("  Pilihan tidak ada.");
        return Vec::new();
    }
    if nomor == 0 {
        return cfg.akun.clone();
    }
    vec![cfg.akun[nomor - 1].clone()]
}

fn kelola_akun() {
    let mut cfg = baca_config();
    loop {
        pf(&format!("\nAkun tersimpan: {}\n", cfg.akun.len()));
        for (i, a) in cfg.akun.iter().enumerate() {
            pf(&format!("  {}. {}\n", i + 1, a.nip));
        }
        p("  t. Tambah akun    h. Hapus akun    q. Keluar");
        print!("Pilihan: ");
        let _ = io::stdout().flush();
        match baca_baris().to_lowercase().as_str() {
            "q" => return,
            "t" => wizard_akun(&mut cfg),
            "h" => {
                print!("Nomor akun yang dihapus: ");
                let _ = io::stdout().flush();
                let nomor = baca_baris().parse::<usize>().unwrap_or(0);
                if nomor < 1 || nomor > cfg.akun.len() {
                    p("  Nomor tidak ada.");
                    continue;
                }
                let hapus = cfg.akun.remove(nomor - 1);
                simpan_config(&cfg);
                pf(&format!("  {} dihapus.\n", hapus.nip));
            }
            _ => p("  Pilihan tidak dikenal."),
        }
    }
}

fn cek_mandiri() {
    p("==============================================");
    p("  PEMERIKSAAN APLIKASI");
    p("==============================================");
    pf(&format!("  Folder aplikasi : {}\n", base_dir().display()));
    if config_path().exists() {
        p("  File config     : ada");
    } else {
        p("  File config     : belum ada (akan dibuat saat pertama jalan)");
    }

    print!("  Chrome/Chromium : ");
    let _ = io::stdout().flush();
    match BrowserConfig::builder().build() {
        Ok(_) => p("OK (terdeteksi)"),
        Err(e) => pf(&format!(
            "TIDAK ADA <-- pasang Google Chrome/Chromium ({e})\n"
        )),
    }

    let cfg = baca_config();
    pf(&format!("  Akun tersimpan  : {}\n", cfg.akun.len()));
    p("==============================================");
}

fn cari_token(args: &[String]) -> Option<String> {
    args.iter()
        .position(|a| a == "--token")
        .and_then(|i| args.get(i + 1))
        .cloned()
}

#[tokio::main]
async fn main() {
    config::muat_env();
    single::pastikan_satu_instance();
    single::pantau_kontrol();

    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        match args[1].as_str() {
            "--telegram" => {
                let token = cari_token(&args)
                    .or_else(|| std::env::var("TELEGRAM_TOKEN").ok())
                    .unwrap_or_default();
                let _ = telegram::telegram_main(&token).await;
                return;
            }
            "--qr" => {
                qr::tangkap_qr(&args[2..]).await;
                return;
            }
            "--cek" => {
                cek_mandiri();
                return;
            }
            "--akun" => {
                kelola_akun();
                return;
            }
            "--probe" => {
                let _ = probe::probe().await;
                return;
            }
            "--cek-alur" => {
                let _ = probe::cek_alur().await;
                return;
            }
            _ => {}
        }
    }

    let cfg = pastikan_ada_akun(baca_config());
    let daftar = pilih_akun(&cfg);
    if daftar.is_empty() {
        return;
    }
    if let Err(e) = browser::jalankan(&daftar, &cfg, false).await {
        pf(&format!("ERROR: {e}\n"));
    }
}
