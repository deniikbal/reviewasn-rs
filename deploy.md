# 🚀 Panduan Deploy ReviewASN di VPS (Linux x86_64)

> **Catatan:** Panduan ini untuk VPS **x86_64** (Intel/AMD 64-bit).  
> Jika VPS Anda **ARM** (Raspberry Pi, STB HG60P, dll.), lihat bagian **“Arsitektur ARM”** di akhir.

---

## 📋 Checklist Cepat

| ✅ | Langkah |
|----|---------|
| 1 | VPS x86_64, update & install build‑essential |
| 2 | Instal Chrome/Chromium |
| 3 | Pasang Rust toolchain (`rustup`) |
| 4 | Clone repo & **`cargo build --release --bin reviewasn`** |
| 5 | Buat & isi `.env` (token bot) |
| 6 | (Opsional) Daftar akun lewat bot → `akun.json` |
| 7 | Set permisi file (600) & owner ke user `reviewasn` |
| 8 | Copy `reviewasn.service` ke `/etc/systemd/system/` |
| 9 | `systemctl daemon-reload && enable + start` |
|10| Cek status & log, uji bot Telegram |

---

## 1️⃣ Persiapan Dasar VPS

Masuk ke VPS melalui SSH:

```bash
ssh user@your-vps-ip
```

Update sistem dan pasang tool‑tool dasar:

```bash
sudo apt update && sudo apt upgrade -y
sudo apt install -y build-essential git curl wget ca-certificates \
                    libssl-dev libzstd-dev pkg-config
```

---

## 2️⃣ Instalasi Google Chrome / Chromium

ReviewASN **wajib** punya Chrome/Chromium (headless) untuk otomatisasi browser.

### Opsi A – Chromium dari Repo Ubuntu (Rekomendasi: lebih ringan)

```bash
sudo apt install -y chromium-browser
chromium-browser --version   # cek versi
```

### Opsi B – Google Chrome Official (Lebih baru)

```bash
wget -q -O - https://dl.google.com/linux/linux_signing_key.pub | sudo apt-key add -
echo "deb [arch=amd64] http://dl.google.com/linux/chrome/deb/ stable main" | \
    sudo tee /etc/apt/sources.list.d/google-chrome.list
sudo apt update
sudo apt install -y google-chrome-stable
google-chrome --version      # cek versi
```

> **Tip:** Untuk VPS hemat sumber daya (1 GB RAM), gunakan **Chromium** (Opsi A).

---

## 3️⃣ Pasang Rust Toolchain

```bash
# 3.1  Pasang rustup (versi stabil)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"

# 3.2  Verifikasi
rustc --version   # contoh: rustc 1.78.0
cargo --version
```

---

## 4️⃣ Clone & Build ReviewASN

```bash
# 4.1  Clone repositori (ganti URL sesuai repo Anda)
git clone https://github.com/your-repo/reviewasn-rs.git
cd reviewasn-rs

# 4.2  Build binary CLI (headless, cocok untuk VPS)
cargo build --release --bin reviewasn

# Hasil binary: ./target/release/reviewasn
# Jangan gunakan --features gui di VPS (GUI hanya untuk Windows desktop)
```

> Build biasanya butuh **3‑5 menit** tergantung koneksi internet.

---

## 5️⃣ Siapkan File Konfigurasi

### 5.1  `.env` (Token Bot Telegram)

Buat file `.env` di direktori yang sama dengan binary (atau di `/opt/reviewasn/`):

```bash
cat > .env <<'EOF'
TELEGRAM_TOKEN=123456789:AAHfLxContohTokenDariBotFather
TG_IZIN=123456789          # ID Telegram yang boleh pakai bot (kosongkan untuk semua)
EOF
```

> **⚠️ Jangan commit** file `.env` ke repo publik.  
> Isi token yang Anda dapatkan dari **@BotFather**.

### 5.2  `akun.json` (Opsional)

File ini menyimpan daftar akun (NIP, password, secret TOTP).  
Jika belum ada, gunakan bot Telegram untuk mendaftar akun:

```bash
./reviewasn --telegram
# Kirim /start → ikuti alur pendaftaran NIP → password → QR TOTP
# Bot akan otomatis menambahkan akun ke akun.json
```

Setelah pendaftaran, **copy** file `akun.json` ke lokasi yang dipakai service (biasanya `/opt/reviewasn/`).

### 5.3  Perlindungan Hak Akses

```bash
chmod 600 .env akun.json
chown reviewasn:reviewasn .env akun.json   # atau gunakan user yang akan jalankan service
```

---

## 6️⃣ Setup Systemd Service (Auto‑start & Restart)

### 6.1  Salin script service

```bash
sudo cp deploy/reviewasn.service /etc/systemd/system/
```

### 6.2  Edit service (pastikan path benar)

```bash
sudo nano /etc/systemd/system/reviewasn.service
```

**Contoh isi `reviewasn.service`:**

```ini
[Unit]
Description=ReviewASN - Telegram Bot
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=reviewasn
Group=reviewasn
WorkingDirectory=/opt/reviewasn
ExecStart=/opt/reviewasn/reviewasn --telegram
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
```

> Sesuaikan `User`, `Group`, `WorkingDirectory`, dan `ExecStart` dengan lokasi binary & config Anda.

### 6.3  Reload & Aktifkan Service

```bash
sudo systemctl daemon-reload
sudo systemctl enable reviewasn.service      # jalankan pada boot
sudo systemctl start reviewasn.service
```

### 6.4  Cek Status & Log

```bash
sudo systemctl status reviewasn.service
journalctl -u reviewasn.service -f   # tail log secara realtime
```

---

## 7️⃣ Verifikasi Deploy

### 1. Cek status service

```bash
sudo systemctl status reviewasn.service
```

### 2. Test Bot Telegram

- Buka Telegram, kirim `/start` ke bot Anda.
- Ikuti alur pendaftaran akun (NIP → password → QR).
- Setelah akun terdaftar, gunakan perintah lain (`/cek`, `/mfa`, tombol “▶ Jalankan Review”).

### 3. Cek Log

```bash
journalctl -u reviewasn.service -f
```

- Jika muncul “Berjalan” atau “Selesai”, artinya service berjalan lancar.

---

## 8️⃣ (Opsional) Firewall & Port

Jika VPS memakai **ufw** atau **iptables**, pastikan port berikut terbuka:

```bash
# Telegram hanya butuh outbound HTTPS (443)
sudo ufw allow 443/tcp
# SSH (jika perlu)
sudo ufw allow 22/tcp
```

> **Catatan:** Tidak perlu membuka port inbound lain untuk Telegram.

---

## 🛠️ Tips Tambahan

| Tindakan | Cara |
|----------|------|
| **Backup config** | Simpan salinan `.env` & `akun.json` di tempat aman (Git private, cloud storage). |
| **Update kode** | `git pull` → `cargo build --release` → `systemctl restart reviewasn` |
| **Monitoring** | `systemctl status` atau `journalctl -u reviewasn -f` |
| **Log Rotasi** | Tambahkan `StandardOutput=append:/var/log/reviewasn.log` di service file, lalu rotasi dengan `logrotate`. |

---

## 🚨 Catatan Kritis

- **Chrome/Chromium HARUS ter-install** di VPS. Tanpa itu ReviewASN akan error “Chrome tidak ditemukan”.
- **Headless mode (CLI)** adalah cara paling stabil untuk VPS. GUI (`reviewasn-gui`) hanya untuk Windows desktop → **jangan** dipakai di VPS.
- **Jika VPS ARM** (Raspberry Pi, STB, dll.), Anda harus **cross‑compile**:
  ```bash
  # Contoh untuk ARMv7 (32-bit)
  rustup target add armv7-unknown-linux-gnueabihf
  cargo build --release --bin reviewasn --target armv7-unknown-linux-gnueabihf

  # Atau untuk ARM64 (aarch64)
  rustup target add aarch64-unknown-linux-gnu
  cargo build --release --bin reviewasn --target aarch64-unknown-linux-gnu
  ```

---

## 📄 File yang Dibutuhkan di VPS (Ringkasan)

```
/opt/reviewasn/
├── reviewasn                 # binary hasil build (chmod +x)
├── .env                      # TELEGRAM_TOKEN, TG_IZIN
├── akun.json                 # daftar akun (dibuat via bot)
└── reviewasn.service         # (di /etc/systemd/system/)
```

---

**Selesai!** 🎉  
Sekarang ReviewASN berjalan sebagai service di VPS, siap menerima perintah dari Telegram.

Jika ada bagian yang masih belum jelas atau ingin contoh file `reviewasn.service` yang sudah diedit untuk path spesifik Anda, beri tahu saya. Happy deploying! 🚀