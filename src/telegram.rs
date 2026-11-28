use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use teloxide::prelude::*;
use teloxide::types::{
    CallbackQuery, ChatId, InlineKeyboardButton, InlineKeyboardMarkup, Message, UpdateKind,
};

use crate::config::{baca_config, simpan_config, Akun};
use crate::qr::{bytes_to_img, pindai_qr};
use crate::totp::{kode_totp, normalisasi_secret};
use crate::ui::{hanya_angka, p, pf};

#[derive(Default, Clone)]
struct Sesi {
    step: String, // "", "nip", "pass", "qr"
    nip: String,
    pass: String,
}

struct RunState {
    jalan: bool,
    info: String,
}

type SesiMap = Arc<Mutex<HashMap<i64, Sesi>>>;
type RunStateRef = Arc<Mutex<RunState>>;

fn ambil_sesi(map: &SesiMap, id: i64) -> Sesi {
    map.lock().unwrap().get(&id).cloned().unwrap_or_default()
}

fn simpan_sesi(map: &SesiMap, id: i64, s: Sesi) {
    map.lock().unwrap().insert(id, s);
}

fn tg_sedang_jalan(state: &RunStateRef) -> bool {
    state.lock().unwrap().jalan
}

fn tg_set_run(state: &RunStateRef, jalan: bool, info: &str) {
    let mut s = state.lock().unwrap();
    s.jalan = jalan;
    s.info = info.to_string();
}

fn run_info_status(state: &RunStateRef) -> String {
    let s = state.lock().unwrap();
    if s.info.is_empty() {
        "berjalan".to_string()
    } else {
        s.info.clone()
    }
}

fn boleh(id: i64) -> bool {
    let izin = std::env::var("TG_IZIN").unwrap_or_default();
    if izin.is_empty() {
        return true;
    }
    izin.split(',')
        .any(|s| s.trim() == id.to_string().as_str())
}

fn galat_konflik(err: &str) -> bool {
    let s = err.to_lowercase();
    s.contains("conflict") || s.contains("409") || s.contains("terminated by other getupdates")
}

pub async fn telegram_main(token: &str) -> anyhow::Result<()> {
    if token.is_empty() {
        p("Token bot belum ada. Pakai: --token <token> atau env TELEGRAM_TOKEN");
        p("Buat bot via @BotFather di Telegram.");
        return Ok(());
    }

    let bot = Bot::new(token);

    // Progres browser juga dikirim ke Telegram, bukan hanya ke stdout: tanpa ini
    // pengguna hanya melihat "Menjalankan review..." lalu diam sampai selesai/gagal.
    // Tujuan = chat di TG_IZIN; kalau kosong, progres tetap hanya ke log.
    {
        let tujuan: Vec<i64> = std::env::var("TG_IZIN")
            .unwrap_or_default()
            .split(',')
            .filter_map(|s| s.trim().parse::<i64>().ok())
            .collect();
        if !tujuan.is_empty() {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            crate::ui::set_logger(move |teks| {
                let _ = tx.send(teks.to_string());
            });
            let bot_log = bot.clone();
            tokio::spawn(async move {
                while let Some(t) = rx.recv().await {
                    let baris = t.trim_end();
                    if baris.is_empty() {
                        continue;
                    }
                    for c in &tujuan {
                        if let Err(e) = bot_log.send_message(ChatId(*c), baris).await {
                            eprintln!("[galat log telegram] {e:?}");
                        }
                    }
                }
            });
        }
    }

    let me = match bot.get_me().await {
        Ok(m) => m,
        Err(e) => {
            pf(&format!("Gagal konek Telegram: {e}\n"));
            return Ok(());
        }
    };
    pf(&format!(
        "Bot Telegram aktif sebagai @{}\n",
        me.user.username.as_deref().unwrap_or("")
    ));

    if !tunggu_telegram_bebas(&bot).await {
        p("PERINGATAN: token bot masih dipakai proses lain.");
        p("            Bot tetap dicoba, tapi tutup dulu ReviewASN lain agar jalan.");
    }

    let sesi: SesiMap = Arc::new(Mutex::new(HashMap::new()));
    let state: RunStateRef = Arc::new(Mutex::new(RunState {
        jalan: false,
        info: String::new(),
    }));

    let mut offset = 0i32;
    loop {
        let ups = match bot
            .get_updates()
            // Ambil pendek: klien reqwest bawaan teloxide punya batas 17 detik,
            // jadi long-poll 60 detik selalu berakhir "TimedOut".
            .offset(offset)
            .timeout(10)
            .limit(100)
            .await
        {
            Ok(u) => u,
            Err(e) => {
                let teks = e.to_string();
                if galat_konflik(&teks) {
                    p("Telegram: instance lain memakai token bot ini, tunggu 10 detik...");
                    tokio::time::sleep(Duration::from_secs(10)).await;
                } else {
                    pf(&format!("Telegram: {teks} (coba lagi 3 detik)\n"));
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
                continue;
            }
        };

        for up in ups {
            if up.id.0 as i32 >= offset {
                offset = up.id.0 as i32 + 1;
            }
            // Jejak diagnostik: apa yang benar-benar diterima bot dari Telegram.
            match &up.kind {
                UpdateKind::Message(m) => pf(&format!(
                    "[pesan] chat={} teks={:?}\n",
                    m.chat.id.0,
                    m.text().unwrap_or("")
                )),
                UpdateKind::CallbackQuery(cq) => pf(&format!(
                    "[tombol] chat={:?} data={:?}\n",
                    cq.message.as_ref().map(|m| m.chat().id.0),
                    cq.data
                )),
                other => pf(&format!("[lain] {:?}\n", other)),
            }
            match up.kind {
                UpdateKind::Message(msg) => {
                    if !boleh(msg.chat.id.0) {
                        continue;
                    }
                    if msg.photo().is_some() {
                        proses_foto(&bot, &msg, &sesi).await;
                        continue;
                    }
                    proses_pesan(&bot, &msg, &sesi, &state).await;
                }
                UpdateKind::CallbackQuery(cq) => {
                    let chat = cq.message.as_ref().map(|m| m.chat().id.0);
                    if let Some(chat) = chat {
                        if !boleh(chat) {
                            continue;
                        }
                    }
                    proses_tombol(&bot, &cq, &state).await;
                }
                _ => {}
            }
        }
    }
}

async fn tunggu_telegram_bebas(bot: &Bot) -> bool {
    let batas = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        match bot.get_updates().offset(-1).timeout(0).limit(1).await {
            Ok(_) => return true,
            Err(e) => {
                if !galat_konflik(&e.to_string()) {
                    pf(&format!("Telegram: {e}\n"));
                    return false;
                }
            }
        }
        if std::time::Instant::now() > batas {
            return false;
        }
        p("Telegram: token masih dipakai instance lain, menunggu...");
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

fn perintah(m: &Message) -> (String, String) {
    let teks = m.text().unwrap_or("").trim();
    if !teks.starts_with('/') {
        return (String::new(), String::new());
    }
    let mut bagian = teks.splitn(2, char::is_whitespace);
    let cmd = bagian.next().unwrap_or("").trim_start_matches('/');
    let cmd = cmd.split('@').next().unwrap_or("").to_lowercase();
    let arg = bagian.next().unwrap_or("").trim().to_string();
    (cmd, arg)
}

async fn proses_pesan(
    bot: &Bot,
    m: &Message,
    sesi: &SesiMap,
    state: &RunStateRef,
) {
    let id = m.chat.id.0;
    let mut s = ambil_sesi(sesi, id);
    proses_pesan_inner(bot, m, &mut s, state).await;
    simpan_sesi(sesi, id, s);
}

async fn proses_pesan_inner(bot: &Bot, m: &Message, s: &mut Sesi, state: &RunStateRef) {
    let id = m.chat.id.0;
    let (cmd, arg) = perintah(m);

    match cmd.as_str() {
        "start" => {
            if tg_sedang_jalan(state) {
                balas(bot, id, "⏳ Review sedang berjalan. Tunggu sampai selesai.").await;
                return;
            }
            s.step.clear();
            let cfg = baca_config();
            if !arg.is_empty() {
                for a in &cfg.akun {
                    if a.nip == arg && !a.secret.is_empty() {
                        balas_tombol(
                            bot,
                            id,
                            format!(
                                "✅ Akun {} sudah terdaftar.\nKode MFA sekarang: {}\n\nTinggal jalankan review — tidak perlu input ulang.",
                                arg,
                                kode_totp(&a.secret)
                            ),
                        )
                        .await;
                        return;
                    }
                }
                s.nip = arg.clone();
                s.step = "pass".to_string();
                balas(
                    bot,
                    id,
                    format!("NIP baru terdeteksi. Kirim password SMARTASN untuk {arg}:"),
                )
                .await;
                return;
            }
            if !cfg.akun.is_empty() {
                let mut daftar = String::new();
                for a in &cfg.akun {
                    daftar.push_str("• ");
                    daftar.push_str(&a.nip);
                    daftar.push('\n');
                }
                balas_tombol(
                    bot,
                    id,
                    format!(
                        "👋 Selamat datang kembali! Akun tersimpan:\n{daftar}\nTinggal klik ▶ Jalankan Review — tidak perlu input NIP/password/QR lagi.\n(Untuk daftar ulang akun, kirim NIP-nya langsung)"
                    ),
                )
                .await;
                return;
            }
            s.step = "nip".to_string();
            balas(
                bot,
                id,
                "Halo! 👋 Saya bot ReviewASN.\n\nKirim NIP kamu untuk mulai pendaftaran.\n(Langkah: NIP → password → foto QR TOTP)",
            )
            .await;
            return;
        }
        "status" => {
            if tg_sedang_jalan(state) {
                balas(bot, id, format!("⏳ Sedang berjalan: {}", run_info_status(state))).await;
            } else {
                balas(bot, id, "💤 Idle. Gunakan tombol Jalankan.").await;
            }
            return;
        }
        "batal" => {
            s.step.clear();
            balas(bot, id, "Pendaftaran dibatalkan.").await;
            return;
        }
        "hapus" => {
            let cfg = baca_config();
            let nip = arg.trim().to_string();
            let mut baru_dihapus = false;
            let mut akun_baru = Vec::new();
            for a in &cfg.akun {
                let hapus = (!nip.is_empty() && a.nip == nip)
                    || (nip.is_empty() && cfg.akun.len() == 1);
                if hapus {
                    baru_dihapus = true;
                    continue;
                }
                akun_baru.push(a.clone());
            }
            if baru_dihapus {
                let mut cfg = cfg;
                cfg.akun = akun_baru;
                simpan_config(&cfg);
                balas(
                    bot,
                    id,
                    format!("🗑 Akun {nip} dihapus. Kirim NIP baru untuk daftar ulang."),
                )
                .await;
            } else {
                balas(bot, id, "NIP tidak ditemukan. Pakai: /hapus <NIP>").await;
            }
            return;
        }
        "akun" => {
            let cfg = baca_config();
            if cfg.akun.is_empty() {
                balas(bot, id, "Belum ada akun tersimpan. Ketik /start.").await;
                return;
            }
            let mut daftar = String::from("📋 Akun tersimpan:\n");
            for a in &cfg.akun {
                daftar.push_str("• ");
                daftar.push_str(&a.nip);
                if a.secret.is_empty() {
                    daftar.push_str(" ⚠️ (secret kosong)");
                } else {
                    daftar.push_str(" ✅ (siap)");
                }
                daftar.push('\n');
            }
            balas(
                bot,
                id,
                daftar + "\nDaftar ulang: kirim NIP-nya langsung.\nHapus: /hapus <NIP>",
            )
            .await;
            return;
        }
        _ => {}
    }

    // Alur pendaftaran.
    match s.step.as_str() {
        "nip" => {
            let nip = m.text().unwrap_or("").trim().to_string();
            if nip.len() < 8 {
                balas(bot, id, "NIP sepertinya salah, coba lagi:").await;
                return;
            }
            let cfg = baca_config();
            for a in &cfg.akun {
                if a.nip == nip && !a.secret.is_empty() {
                    s.step.clear();
                    balas_tombol(
                        bot,
                        id,
                        format!(
                            "✅ Akun {} sudah terdaftar.\nKode MFA sekarang: {}\n\nTinggal klik ▶ Jalankan Review.",
                            nip,
                            kode_totp(&a.secret)
                        ),
                    )
                    .await;
                    return;
                }
            }
            s.nip = nip;
            s.step = "pass".to_string();
            balas(bot, id, "NIP ✓\nSekarang kirim password SMARTASN:").await;
        }
        "pass" => {
            s.pass = m.text().unwrap_or("").to_string();
            s.step = "qr".to_string();
            balas(
                bot,
                id,
                "Password ✓\nTerakhir: kirim FOTO QR TOTP-nya.\n(Dari authenticator: Transfer akun → Ekspor → screenshot)",
            )
            .await;
        }
        "" => {
            let teks = m.text().unwrap_or("").trim().to_string();
            let cfg = baca_config();
            for a in &cfg.akun {
                if a.nip == teks && !a.secret.is_empty() {
                    balas_tombol(
                        bot,
                        id,
                        format!(
                            "✅ Akun {} sudah terdaftar.\nKode MFA sekarang: {}\n\nTinggal klik ▶ Jalankan Review.",
                            teks,
                            kode_totp(&a.secret)
                        ),
                    )
                    .await;
                    return;
                }
            }
            if teks.len() >= 8 && hanya_angka(&teks) {
                // Ulangi alur "nip" tanpa rekursi.
                s.step = "nip".to_string();
                s.nip = teks.clone();
                s.step = "pass".to_string();
                balas(bot, id, "NIP ✓\nSekarang kirim password SMARTASN:").await;
                return;
            }
            balas(bot, id, "Ketik /start untuk mulai.").await;
        }
        _ => {}
    }
}

async fn proses_foto(bot: &Bot, m: &Message, sesi: &SesiMap) {
    let id = m.chat.id.0;
    let s = ambil_sesi(sesi, id);
    if s.step != "qr" {
        balas(bot, id, "Ketik /start dulu untuk mulai pendaftaran.").await;
        return;
    }

    let Some(photo) = m.photo() else {
        return;
    };
    let Some(largest) = photo.last() else {
        return;
    };
    let file = match bot.get_file(largest.file.id.clone()).await {
        Ok(f) => f,
        Err(e) => {
            balas(bot, id, format!("Gagal ambil foto: {e}")).await;
            return;
        }
    };
    let url = format!(
        "https://api.telegram.org/file/bot{}/{}",
        bot.token(),
        file.path
    );
    let data = match reqwest::get(&url).await {
        Ok(r) => match r.bytes().await {
            Ok(b) => b,
            Err(e) => {
                balas(bot, id, format!("Gagal unduh foto: {e}")).await;
                return;
            }
        },
        Err(e) => {
            balas(bot, id, format!("Gagal unduh foto: {e}")).await;
            return;
        }
    };
    let q = bytes_to_img(&data)
        .map(|img| pindai_qr(&img))
        .unwrap_or_default();
    let secret = if q.is_empty() {
        String::new()
    } else {
        normalisasi_secret(&q)
    };
    if secret.is_empty() {
        balas(
            bot,
            id,
            "❌ QR tidak terbaca. Pastikan QR utuh & cukup besar.\nKirim ulang fotonya, atau /batal.",
        )
        .await;
        return;
    }

    let mut cfg = baca_config();
    let mut ada = false;
    for a in cfg.akun.iter_mut() {
        if a.nip == s.nip {
            a.password = s.pass.clone();
            a.secret = secret.clone();
            ada = true;
        }
    }
    if !ada {
        cfg.akun.push(Akun {
            nip: s.nip.clone(),
            password: s.pass.clone(),
            secret: secret.clone(),
        });
    }
    simpan_config(&cfg);

    let nip = s.nip.clone();
    let mut s = s;
    s.step.clear();
    simpan_sesi(sesi, id, s);
    let kode = kode_totp(&secret);
    balas_tombol(
        bot,
        id,
        format!(
            "✅ Akun {nip} tersimpan!\nSecret: {secret}\nKode MFA sekarang: {kode}\n\nSiap dijalankan."
        ),
    )
    .await;
}

async fn proses_tombol(bot: &Bot, cq: &CallbackQuery, state: &RunStateRef) {
    let Some(chat) = cq.message.as_ref().map(|m| m.chat().id.0) else {
        return;
    };
    match cq.data.as_deref().unwrap_or("") {
        "run" => {
            pf(&format!("[run] masuk chat={chat} sedang_jalan={}\n", tg_sedang_jalan(state)));
            if tg_sedang_jalan(state) {
                pf("[run] ditolak: sedang berjalan\n");
                balas(bot, chat, "⏳ Sedang berjalan.").await;
                return;
            }
            let cfg = baca_config();
            pf(&format!("[run] akun terbaca={}\n", cfg.akun.len()));
            if cfg.akun.is_empty() {
                balas(bot, chat, "Belum ada akun. Ketik /start.").await;
                return;
            }
            tg_set_run(state, true, "Telegram");
            balas(
                bot,
                chat,
                format!("▶ Menjalankan review untuk {} akun...", cfg.akun.len()),
            )
            .await;
            pf("[run] balasan pembuka sudah dikirim\n");

            let state2 = Arc::clone(state);
            let bot2 = bot.clone();
            tokio::spawn(async move {
                // Galat browser HARUS sampai ke pengguna; dulu ditelan `let _ =`
                // sehingga tombol Review tampak tidak bereaksi sama sekali.
                match crate::browser::jalankan(&cfg.akun, &cfg, true).await {
                    Ok(()) => balas(&bot2, chat, "✅ Review selesai.").await,
                    Err(e) => {
                        pf(&format!("[run] GAGAL: {e:?}\n"));
                        balas(&bot2, chat, format!("❌ Review gagal: {e}")).await;
                    }
                }
                tg_set_run(&state2, false, "Selesai.");
            });
        }
        "mfa" => {
            let cfg = baca_config();
            let mut msg = String::from("🔑 Kode MFA:\n");
            for a in &cfg.akun {
                if a.secret.is_empty() {
                    continue;
                }
                let sisa = crate::totp::sisa_detik();
                msg.push_str(&format!(
                    "\n{}: {} ({}d lagi)",
                    a.nip,
                    kode_totp(&a.secret),
                    sisa
                ));
            }
            balas(bot, chat, msg).await;
        }
        "status" => {
            if tg_sedang_jalan(state) {
                balas(
                    bot,
                    chat,
                    format!("⏳ Sedang berjalan: {}", run_info_status(state)),
                )
                .await;
            } else {
                balas(bot, chat, "💤 Idle.").await;
            }
        }
        _ => {}
    }
}

async fn balas(bot: &Bot, chat: i64, teks: impl Into<String>) {
    // Jangan telan galat: tanpa ini kegagalan kirim tidak terlihat sama sekali.
    if let Err(e) = bot.send_message(ChatId(chat), teks.into()).await {
        pf(&format!("[galat balas] chat={chat} err={e:?}\n"));
    }
}

async fn balas_tombol(bot: &Bot, chat: i64, teks: impl Into<String>) {
    let markup = InlineKeyboardMarkup::new(vec![
        vec![InlineKeyboardButton::callback("▶ Jalankan Review", "run")],
        vec![
            InlineKeyboardButton::callback("🔑 Kode MFA", "mfa"),
            InlineKeyboardButton::callback("📋 Status", "status"),
        ],
    ]);
    let _ = bot
        .send_message(ChatId(chat), teks.into())
        .reply_markup(markup)
        .await;
}

#[cfg(test)]
mod tests {
    use super::galat_konflik;

    #[test]
    fn deteksi_konflik() {
        assert!(galat_konflik("Conflict: terminated by other getUpdates request"));
        assert!(galat_konflik("request failed with status 409"));
        assert!(!galat_konflik("network timeout"));
    }
}
