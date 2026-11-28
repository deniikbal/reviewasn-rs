#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::Duration;

use eframe::egui;
use reviewasn_rs::browser;
use reviewasn_rs::config::{self, baca_config, simpan_config, Akun, Config};
use reviewasn_rs::single;
use reviewasn_rs::totp::{kode_totp, normalisasi_secret};
use reviewasn_rs::ui;

const BATAS_LOG: usize = 120_000;

enum Peristiwa {
    Log(String),
    Selesai(Result<(), String>),
}

struct Aplikasi {
    cfg: Config,
    pilih: Vec<bool>,
    log: String,
    tx: Sender<Peristiwa>,
    rx: Receiver<Peristiwa>,
    rt: tokio::runtime::Runtime,
    berjalan: bool,
    nip: String,
    sandi: String,
    secret: String,
    pesan: String,
    konfirmasi_hapus: Option<String>,
}

impl Aplikasi {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        let tx_log = tx.clone();
        ui::set_logger(move |teks| {
            let _ = tx_log.send(Peristiwa::Log(teks.to_string()));
            ctx.request_repaint();
        });

        single::pastikan_satu_instance();
        let rt = tokio::runtime::Runtime::new().expect("gagal membuat runtime tokio");
        {
            let _masuk = rt.enter();
            single::pantau_kontrol();
        }

        let cfg = baca_config();
        let pilih = vec![true; cfg.akun.len()];
        Self {
            cfg,
            pilih,
            log: String::new(),
            tx,
            rx,
            rt,
            berjalan: false,
            nip: String::new(),
            sandi: String::new(),
            secret: String::new(),
            pesan: String::new(),
            konfirmasi_hapus: None,
        }
    }

    fn tambah_log(&mut self, teks: &str) {
        self.log.push_str(teks);
        if self.log.len() > BATAS_LOG {
            let buang = self.log.len() - BATAS_LOG + 20_000;
            let buang = (buang..)
                .find(|i| self.log.is_char_boundary(*i))
                .unwrap_or(self.log.len());
            self.log.drain(..buang);
        }
    }

    fn serap_peristiwa(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(Peristiwa::Log(teks)) => self.tambah_log(&teks),
                Ok(Peristiwa::Selesai(hasil)) => {
                    self.berjalan = false;
                    match hasil {
                        Ok(()) => self.tambah_log("\n== Review selesai ==\n"),
                        Err(e) => {
                            self.tambah_log(&format!("\nERROR: {e}\n"));
                            self.pesan = format!("Review gagal: {e}");
                        }
                    }
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    fn tambah_akun(&mut self) {
        let nip = self.nip.trim().to_string();
        let sandi = self.sandi.clone();
        let secret = normalisasi_secret(&self.secret);
        if nip.is_empty() || sandi.is_empty() || secret.is_empty() {
            self.pesan = "NIP, password, dan secret MFA wajib diisi (secret harus dikenali).".into();
            return;
        }
        if self.cfg.akun.iter().any(|a| a.nip == nip) {
            self.pesan = format!("NIP {nip} sudah terdaftar.");
            return;
        }
        self.cfg.akun.push(Akun {
            nip,
            password: sandi,
            secret,
        });
        self.pilih.push(true);
        simpan_config(&self.cfg);
        self.nip.clear();
        self.sandi.clear();
        self.secret.clear();
        self.pesan.clear();
    }

    fn hapus_akun(&mut self, nip: &str) {
        if let Some(i) = self.cfg.akun.iter().position(|a| a.nip == nip) {
            self.cfg.akun.remove(i);
            self.pilih.remove(i);
            simpan_config(&self.cfg);
            self.tambah_log(&format!("Akun {nip} dihapus.\n"));
        }
    }

    fn mulai(&mut self) {
        let daftar: Vec<Akun> = self
            .cfg
            .akun
            .iter()
            .enumerate()
            .filter(|(i, _)| self.pilih.get(*i).copied().unwrap_or(false))
            .map(|(_, a)| a.clone())
            .collect();
        if daftar.is_empty() {
            self.pesan = "Centang minimal satu akun di kiri.".into();
            return;
        }
        self.pesan.clear();
        self.log.clear();
        self.berjalan = true;
        self.tambah_log(&format!(
            "Menjalankan review untuk {} akun...\n",
            daftar.len()
        ));

        let cfg = self.cfg.clone();
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let hasil = browser::jalankan(&daftar, &cfg, false).await;
            let _ = tx.send(Peristiwa::Selesai(hasil.map_err(|e| format!("{e:#}"))));
        });
    }
}

impl eframe::App for Aplikasi {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.serap_peristiwa();
        if self.berjalan {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }

        egui::Panel::top("atas").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("ReviewASN");
                ui.add_space(12.0);
                if ui
                    .add_enabled(!self.berjalan, egui::Button::new("Jalankan Review"))
                    .clicked()
                {
                    self.mulai();
                }
                if self.berjalan {
                    ui.spinner();
                    ui.label("Berjalan...");
                }
            });
            if !self.pesan.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, self.pesan.as_str());
            }
            ui.add_space(6.0);
        });

        egui::Panel::left("akun")
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| {
                ui.heading("Akun");
                ui.add_space(4.0);
                if self.cfg.akun.is_empty() {
                    ui.label("Belum ada akun. Tambahkan di bawah.");
                }
                let mut minta_hapus = None;
                for i in 0..self.cfg.akun.len() {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.pilih[i], "");
                        ui.label(&self.cfg.akun[i].nip);
                        if ui.small_button("Hapus").clicked() {
                            minta_hapus = Some(self.cfg.akun[i].nip.clone());
                        }
                    });
                }
                if let Some(nip) = minta_hapus {
                    self.konfirmasi_hapus = Some(nip);
                }
                if let Some(nip) = self.konfirmasi_hapus.clone() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(format!("Hapus {nip}?"));
                        if ui.button("Ya").clicked() {
                            self.hapus_akun(&nip);
                            self.konfirmasi_hapus = None;
                        }
                        if ui.button("Batal").clicked() {
                            self.konfirmasi_hapus = None;
                        }
                    });
                }

                ui.separator();
                egui::CollapsingHeader::new("Tambah akun")
                    .default_open(self.cfg.akun.is_empty())
                    .show(ui, |ui| {
                        egui::Grid::new("form_akun")
                            .num_columns(2)
                            .spacing([8.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("NIP");
                                ui.text_edit_singleline(&mut self.nip);
                                ui.end_row();
                                ui.label("Password");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.sandi).password(true),
                                );
                                ui.end_row();
                                ui.label("Secret MFA");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.secret).password(true),
                                );
                                ui.end_row();
                            });
                        let secret = normalisasi_secret(&self.secret);
                        if !secret.is_empty() {
                            ui.label(format!("Kode MFA sekarang: {}", kode_totp(&secret)));
                        }
                        if ui.button("Simpan akun").clicked() {
                            self.tambah_akun();
                        }
                    });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Progres");
                if !self.log.is_empty() && ui.small_button("Bersihkan").clicked() {
                    self.log.clear();
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(
                        egui::RichText::new(self.log.as_str()).monospace(),
                    ));
                });
        });
    }
}

fn main() -> eframe::Result {
    config::muat_env();
    let opsi = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 620.0])
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ReviewASN",
        opsi,
        Box::new(|cc| Ok(Box::new(Aplikasi::new(cc)))),
    )
}
