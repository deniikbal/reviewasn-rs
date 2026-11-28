use std::io::{self, Write};
use std::sync::OnceLock;

type Logger = Box<dyn Fn(&str) + Send + Sync>;

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Ganti tujuan teks progres (dipakai GUI). Hanya sekali per proses.
pub fn set_logger(f: impl Fn(&str) + Send + Sync + 'static) {
    let _ = LOGGER.set(Box::new(f));
}

pub fn p(teks: &str) {
    match LOGGER.get() {
        Some(f) => f(&format!("{teks}\n")),
        None => println!("{teks}"),
    }
}

pub fn pf(teks: &str) {
    match LOGGER.get() {
        Some(f) => f(teks),
        None => {
            print!("{teks}");
            let _ = io::stdout().flush();
        }
    }
}

/// Baca satu baris; ulangi sampai tidak kosong. EOF = batal.
pub fn tanya(teks: &str) -> String {
    loop {
        print!("{teks}");
        let _ = io::stdout().flush();
        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_err() || line.is_empty() {
            p("\nDibatalkan.");
            std::process::exit(1);
        }
        let nilai = line.trim().to_string();
        if !nilai.is_empty() {
            return nilai;
        }
        p("  Tidak boleh kosong.");
    }
}

/// Input tanpa echo (password / secret).
pub fn tanya_rahasia(teks: &str) -> String {
    print!("{teks}");
    let _ = io::stdout().flush();
    match rpassword::read_password() {
        Ok(v) => {
            p("");
            v.trim().to_string()
        }
        Err(_) => tanya(""),
    }
}

pub fn hanya_angka(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::hanya_angka;

    #[test]
    fn angka_saja() {
        assert!(hanya_angka("198711"));
        assert!(!hanya_angka("1987a"));
        assert!(!hanya_angka(""));
    }
}
