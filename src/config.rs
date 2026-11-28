use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const BASE_URL: &str = "https://kinerja.jabarprov.go.id";
pub const URL_LOGIN: &str = "https://smartasn.jabarprov.go.id/login";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Akun {
    pub nip: String,
    pub password: String,
    pub secret: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "tahun_default")]
    pub tahun: String,
    #[serde(default = "jeda_default")]
    pub jeda_dashboard: f64,
    #[serde(default)]
    pub akun: Vec<Akun>,
}

fn tahun_default() -> String {
    "2026".to_string()
}

fn jeda_default() -> f64 {
    2.0
}

impl Default for Config {
    fn default() -> Self {
        Self {
            tahun: tahun_default(),
            jeda_dashboard: jeda_default(),
            akun: Vec::new(),
        }
    }
}

/// Folder di samping executable, sama seperti BASE_DIR di versi Go.
pub fn base_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    base_dir().join("akun.json")
}

/// Berkas akun per pemilik bot Telegram: satu guru satu berkas, jadi kredensial
/// tidak tercampur dan /hapus tidak bisa menyentuh akun orang lain.
pub fn config_path_chat(chat_id: i64) -> PathBuf {
    base_dir().join(format!("akun-{chat_id}.json"))
}

pub fn lock_path() -> PathBuf {
    base_dir().join("reviewasn.lock")
}

pub fn control_path() -> PathBuf {
    base_dir().join("reviewasn.control")
}

/// Baca .env di samping exe. Variabel yang sudah ada di environment menang.
pub fn muat_env() {
    let Ok(data) = fs::read_to_string(base_dir().join(".env")) else {
        return;
    };
    for (k, v) in parse_env(&data) {
        if std::env::var_os(&k).is_none() {
            std::env::set_var(k, v);
        }
    }
}

/// Parse format KEY=VALUE; baris kosong dan awalan # diabaikan; kutip opsional.
fn parse_env(data: &str) -> Vec<(String, String)> {
    let mut hasil = Vec::new();
    for baris in data.lines() {
        let baris = baris.trim();
        if baris.is_empty() || baris.starts_with('#') {
            continue;
        }
        let Some((k, v)) = baris.split_once('=') else {
            continue;
        };
        let k = k.trim().to_string();
        if k.is_empty() {
            continue;
        }
        let mut v = v.trim().to_string();
        if v.len() >= 2 {
            let b = v.as_bytes();
            if (b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\'') {
                v = v[1..v.len() - 1].to_string();
            }
        }
        hasil.push((k, v));
    }
    hasil
}

pub fn baca_config() -> Config {
    baca_config_dari(config_path())
}

pub fn baca_config_chat(chat_id: i64) -> Config {
    baca_config_dari(config_path_chat(chat_id))
}

fn baca_config_dari(path: PathBuf) -> Config {
    let Ok(data) = fs::read_to_string(&path) else {
        return Config::default();
    };
    match serde_json::from_str::<Config>(&data) {
        Ok(mut cfg) => {
            if cfg.tahun.is_empty() {
                cfg.tahun = tahun_default();
            }
            if cfg.jeda_dashboard == 0.0 {
                cfg.jeda_dashboard = jeda_default();
            }
            cfg
        }
        Err(e) => {
            crate::ui::pf(&format!(
                "PERINGATAN: akun.json tidak terbaca ({e}). Mulai dari kosong.\n"
            ));
            Config::default()
        }
    }
}

pub fn simpan_config(cfg: &Config) {
    simpan_config_ke(config_path(), cfg)
}

pub fn simpan_config_chat(chat_id: i64, cfg: &Config) {
    simpan_config_ke(config_path_chat(chat_id), cfg)
}

fn simpan_config_ke(path: PathBuf, cfg: &Config) {
    let Ok(data) = serde_json::to_string_pretty(cfg) else {
        return;
    };
    let _ = fs::write(&path, data);
    // File berisi password & secret TOTP: jangan biarkan terbaca user lain.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
}

#[cfg(test)]
mod tests {
    use super::parse_env;

    #[test]
    fn env_dasar() {
        let data = "# komentar\nA=1\n\nB = \"dua\"\nC='tiga'\nrusak\n";
        let v = parse_env(data);
        assert_eq!(
            v,
            vec![
                ("A".to_string(), "1".to_string()),
                ("B".to_string(), "dua".to_string()),
                ("C".to_string(), "tiga".to_string()),
            ]
        );
    }
}
