# ReviewASN (Rust)

Port Rust dari `reviewasn` versi Go + Rod. Alur dan logika sama:

1. Login SMARTASN (NIP + password + MFA/TOTP).
2. Buka aplikasi Kinerja lewat `framer/kinerja` → "Buka Aplikasi Sekarang",
   dengan fallback `window.open`, URL dashboard langsung, dan alur lama kartu dashboard.
3. Baca kartu "Belum Direview" di `review-perilaku`.
4. Klik semua tombol "Selalu" lalu "Simpan".

## Build

Butuh Google Chrome/Chromium terpasang. Letakkan `.env` dan `akun.json` di samping
binary (sama seperti versi Go). `--cek` memeriksa Chrome, config, dan jumlah akun.

**Windows (CLI + GUI):**

```sh
cargo build --release --features gui
```

Hasil: `target/release/reviewasn.exe` (CLI) dan `reviewasn-gui.exe` (GUI).
Tanpa `--features gui`, GUI tidak dibangun sehingga tidak butuh dependensi GUI.

**Linux / VPS (hanya CLI, tanpa dependensi GUI):**

```sh
cargo build --release --bin reviewasn
```

## Deploy di VPS (Linux)

Contoh untuk Debian/Ubuntu x86_64. Bot berjalan headless, jadi tidak perlu GUI
maupun desktop.

1. Pasang Chrome dan alat dasar:

   ```sh
   bash deploy/install-chrome.sh
   ```

2. Build CLI:

   ```sh
   cargo build --release --bin reviewasn
   ```

3. Buat user, folder, dan salin binary + config:

   ```sh
   sudo useradd --system --create-home --home-dir /opt/reviewasn \
       --shell /usr/sbin/nologin reviewasn 2>/dev/null || true
   sudo cp target/release/reviewasn /opt/reviewasn/
   sudo cp .env akun.json /opt/reviewasn/
   sudo chown -R reviewasn:reviewasn /opt/reviewasn
   sudo chmod 600 /opt/reviewasn/.env /opt/reviewasn/akun.json
   ```

   Isi `.env` dengan `TELEGRAM_TOKEN` dan `TG_IZIN` (lihat `.env.example`).
   Akun bisa didaftarkan lewat bot Telegram atau `./reviewasn --akun`.

4. Pasang service systemd:

   ```sh
   sudo cp deploy/reviewasn.service /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now reviewasn
   ```

5. Cek status dan log:

   ```sh
   systemctl status reviewasn
   journalctl -u reviewasn -f
   ```

Setelah aktif, buka bot di Telegram dan kirim `/start`. Hentikan dengan
`sudo systemctl stop reviewasn`, mulai lagi dengan `sudo systemctl start reviewasn`.

Catatan: Google Chrome hanya tersedia untuk x86_64. Di VPS ARM, pasang Chromium
dari distro (`sudo apt install chromium`) — aplikasi mendeteksi keduanya.


## Mode

| Perintah | Fungsi |
|---|---|
| `reviewasn` | Menu interaktif + jalankan review (browser terlihat) |
| `reviewasn-gui` | GUI desktop: daftar akun, jalankan review, log progres |
| `reviewasn --telegram` | Bot Telegram (headless) |
| `reviewasn --qr [file...]` | Pindai QR TOTP dari file / folder `qr/` |
| `reviewasn --cek` | Cek Chrome, config, akun |
| `reviewasn --cek-alur` | Login → buka Kinerja → baca daftar, tanpa menyimpan |
| `reviewasn --probe` | Buang struktur DOM dashboard ke `probe_*.json` |
| `reviewasn --akun` | Tambah/hapus akun |

Token bot: `--telegram --token <token>` atau `TELEGRAM_TOKEN` di `.env`.

## Perbedaan dari versi Go

- Browser memakai `chromiumoxide` (CDP langsung), bukan Rod. Chrome tidak
  diunduh otomatis; pasang Chrome/Chromium lebih dulu.
- `stabil()` menunggu sampai batas waktu (SPA Kinerja memang terus polling),
  bukan menunggu DOM benar-benar diam.
- Input password memakai `rpassword`, bukan `powershell`/`stty`.
- Format `akun.json`, `.env`, nama file lock/kontrol, dan semua pesan tetap sama.

## Test

```sh
cargo test
```

Test mencakup TOTP (RFC 6238), normalisasi secret (mentah, `otpauth://`,
`otpauth-migration://`), parser protobuf/varint, parser `.env`, dan helper alur.
Perilaku browser tidak diuji otomatis karena butuh login ke situs asli.
