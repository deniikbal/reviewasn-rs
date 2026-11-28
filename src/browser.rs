use anyhow::{anyhow, Result};
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotFormat;
use chromiumoxide::element::Element;
use chromiumoxide::page::{Page, ScreenshotParams};
use futures::StreamExt;
use std::time::Duration;
use tokio::time::{sleep, Instant};

use crate::config::{Akun, Config, BASE_URL, URL_LOGIN};
use crate::totp::{kode_totp, sisa_detik};
use crate::ui::{p, pf};

// =============================================
//   JS yang dipakai alur (sama dengan versi Go)
// =============================================

pub(crate) const JS_TANGKAP_OPEN: &str = r#"
() => {
	if (window.__asnTangkapOpen) return;
	window.__asnTangkapOpen = true;
	const asli = window.open;
	window.open = function(u) {
		if (u) { try { window.__asnUrlOpen = String(u); } catch(e) {} }
		return asli.apply(this, arguments);
	};
}
"#;

const JS_KLIK_KARTU: &str = r#"
(target) => {
	const norm = s => (s || "").replace(/\s+/g, " ").trim();
	const kandidat = [...document.querySelectorAll("button,a,[role='button'],div")].filter(e => {
		const t = norm(e.innerText);
		if (!t) return false;
		const r = e.getBoundingClientRect();
		if (r.width === 0 || r.height === 0) return false;
		if (e.closest("header,nav")) return false;
		if (target === "Kinerja Pegawai") return t.includes("Kinerja Pegawai");
		return t.startsWith("Kinerja") && t.length <= 40;
	});
	if (!kandidat.length) return null;
	kandidat.sort((a, b) => {
		const ra = a.getBoundingClientRect(), rb = b.getBoundingClientRect();
		return ra.width * ra.height - rb.width * rb.height;
	});
	const el = kandidat[0];
	el.scrollIntoView({ block: "center" });
	el.click();
	return norm(el.innerText).slice(0, 60);
}
"#;

const JS_KARTU: &str = r#"
() => {
	const hasil = { total: 0, belum: [] };
	document.querySelectorAll("a[href*='review-perilaku/']").forEach(a => {
		hasil.total++;
		let el = a, teks = "";
		while (el && el !== document.body) {
			const t = (el.innerText || "").trim();
			if (t.includes("Belum Direview") || t.includes("Sudah Direview")) {
				teks = t;
				break;
			}
			el = el.parentElement;
		}
		if (teks.includes("Belum Direview") && !teks.includes("Sudah Direview")) {
			hasil.belum.push(a.getAttribute("href"));
		}
	});
	return hasil;
}
"#;

const JS_KARTU_LAMA: &str = r#"
() => {
	const hasil = [];
	document.querySelectorAll("div").forEach(d => {
		const t = (d.innerText || "").trim();
		if (!t.includes("Belum Direview")) return;
		d.querySelectorAll("a[href*='review-perilaku/']").forEach(a => {
			const h = a.getAttribute("href");
			if (h) hasil.push(h);
		});
	});
	return hasil;
}
"#;

const JS_KLIK_MENU_REVIEW: &str = r#"
() => {
	const links = document.querySelectorAll("a[href*='review-perilaku']");
	for (const a of links) {
		if (!a.getAttribute("href").endsWith("/review-perilaku")) continue;
		a.click();
		return true;
	}
	return false;
}
"#;

const JS_PUSH_STATE: &str = r#"
() => { history.pushState({}, "", "/kinerjajabar/review-perilaku");
		dispatchEvent(new PopStateEvent("popstate")); }
"#;

const JS_KLIK_SELALU: &str = r#"
() => {
	const btns = document.querySelectorAll('.hidden.md\\:flex button:last-child');
	btns.forEach(b => b.click());
	return btns.length;
}
"#;

// =============================================
//   BROWSER
// =============================================

pub async fn luncurkan(headless: bool) -> Result<Browser> {
    // Sisa proses Chrome/profil dari percobaan sebelumnya memegang SingletonLock di
    // /tmp/chromiumoxide-runner sehingga launch berikutnya langsung mati dengan
    // "Failed to create ... SingletonLock: File exists". Bersihkan dulu.
    let _ = std::process::Command::new("pkill")
        .args(["-f", "user-data-dir=/tmp/chromiumoxide-runner"])
        .status();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let _ = std::fs::remove_dir_all("/tmp/chromiumoxide-runner");
    let mut builder = BrowserConfig::builder()
        .arg("--disable-popup-blocking")
        .arg("--lang=id-ID")
        .incognito();
    // Di VPS ini deteksi otomatis menemukan /snap/bin/chromium (pembungkus snap)
    // yang gagal saat dijalankan non-root: "cannot run daemon ... state.lock".
    // CHROME_PATH memaksa biner/wrapper yang benar.
    if let Ok(p) = std::env::var("CHROME_PATH") {
        if !p.trim().is_empty() {
            builder = builder.chrome_executable(p.trim());
        }
    }
    if headless {
        builder = builder.no_sandbox();
    } else {
        builder = builder.with_head();
    }
    let cfg = builder
        .build()
        .map_err(|e| anyhow!("gagal menyiapkan Chrome: {e}"))?;
    let (browser, mut handler) = Browser::launch(cfg).await.map_err(|e| {
        anyhow!("gagal menjalankan Chrome: {e}. Pastikan Google Chrome/Chromium terpasang.")
    })?;
    tokio::spawn(async move {
        while let Some(h) = handler.next().await {
            if h.is_err() {
                break;
            }
        }
    });
    Ok(browser)
}

pub async fn url_halaman(page: &Page) -> String {
    page.url().await.ok().flatten().unwrap_or_default()
}

/// Pengganti rod WaitStable: SPA terus polling, jadi tunggu sampai batas waktu.
pub async fn stabil(batas: Duration) {
    sleep(batas).await;
}

pub async fn tunggu_elemen(page: &Page, selector: &str, batas: Duration) -> Result<Element> {
    let deadline = Instant::now() + batas;
    loop {
        match page.find_element(selector).await {
            Ok(el) => return Ok(el),
            Err(e) => {
                if Instant::now() >= deadline {
                    return Err(e.into());
                }
                sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn terlihat(el: &Element) -> bool {
    el.bounding_box()
        .await
        .map(|b| b.width > 0.0 && b.height > 0.0)
        .unwrap_or(false)
}

/// Bersihkan input lalu ketik per karakter supaya event Vue terpicu.
pub async fn isi(page: &Page, selector: &str, nilai: &str, batas: Duration) -> Result<()> {
    let el = tunggu_elemen(page, selector, batas).await?;
    let _ = el.click().await;
    let _ = el.call_js_fn("function() { this.select(); }", false).await;
    el.type_str(nilai).await?;
    Ok(())
}

/// Isi kolom dengan cara yang tahan terhadap framework yang mengabaikan ketukan
/// terlalu cepat: satu karakter per ketukan, lalu verifikasi nilainya lewat JS.
pub async fn isi_kuat(page: &Page, selector: &str, nilai: &str, batas: Duration) -> Result<String> {
    let el = tunggu_elemen(page, selector, batas).await?;
    let _ = el.click().await;
    let _ = el
        .call_js_fn("function() { this.select(); this.value = ''; }", false)
        .await;
    for ch in nilai.chars() {
        el.type_str(&ch.to_string()).await?;
        stabil(Duration::from_millis(40)).await;
    }
    let js = format!(
        "function() {{
            const el = this;
            if ((el.value || '') !== '{nilai}') {{
                el.value = '{nilai}';
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
            }}
            return el.value;
        }}"
    );
    Ok(el
        .call_js_fn(js.as_str(), false)
        .await
        .map(|r| format!("{r:?}"))
        .unwrap_or_default())
}

pub async fn aktif(page: &Page, selector: &str, batas: Duration) -> Result<()> {
    let el = tunggu_elemen(page, selector, batas).await?;
    if !terlihat(&el).await {
        return Err(anyhow!("elemen tidak terlihat: {selector}"));
    }
    el.click().await?;
    Ok(())
}

async fn submit(page: &Page, batas: Duration) -> Result<()> {
    if aktif(page, "button[type='submit']", batas).await.is_ok() {
        return Ok(());
    }
    page.evaluate(
        "() => { const f = document.querySelector('form'); if (f) f.requestSubmit(); }",
    )
    .await
    .map_err(|e| anyhow!("submit gagal: {e}"))?;
    Ok(())
}

pub async fn screenshot_debug(page: &Page, nama: &str) {
    let params = ScreenshotParams::builder()
        .format(CaptureScreenshotFormat::Png)
        .build();
    if let Ok(img) = page.screenshot(params).await {
        let path = crate::config::base_dir().join(nama);
        if std::fs::write(&path, img).is_ok() {
            pf(&format!("      Screenshot disimpan: {nama}\n"));
        }
    }
}

pub async fn halaman_hidup(browser: &Browser, page: &Page) -> Result<Page> {
    if !url_halaman(page).await.is_empty() {
        return Ok(page.clone());
    }
    let ps = browser.pages().await.unwrap_or_default();
    for p in ps.iter().rev() {
        let u = url_halaman(p).await;
        if !u.is_empty() && u != "about:blank" {
            return Ok(p.clone());
        }
    }
    if let Some(p) = ps.last() {
        return Ok(p.clone());
    }
    Ok(browser.new_page("about:blank").await?)
}

// =============================================
//   LOGIN
// =============================================

pub async fn login(page: &Page, akun: &Akun) -> Result<()> {
    pf(&format!("[1/5] Buka {URL_LOGIN}\n"));
    page.goto(URL_LOGIN)
        .await
        .map_err(|e| anyhow!("buka halaman login: {e}"))?;
    stabil(Duration::from_millis(500)).await;

    p("      Isi form login...");
    let v_nip = isi_kuat(
        page,
        "input[name='nip'], input[type='text']",
        &akun.nip,
        Duration::from_secs(30),
    )
    .await
    .map_err(|e| anyhow!("input NIP: {e}"))?;
    let v_pw = isi_kuat(
        page,
        "input[type='password']",
        &akun.password,
        Duration::from_secs(30),
    )
    .await
    .map_err(|e| anyhow!("input password: {e}"))?;
    pf(&format!(
        "      Nilai kolom: NIP={} | password={} karakter\n",
        if v_nip.contains(&akun.nip) { "terisi" } else { "TIDAK terisi" },
        akun.password.chars().count()
    ));
    let _ = v_pw;
    submit(page, Duration::from_secs(10)).await?;
    stabil(Duration::from_secs(1)).await;
    let teks_login = page
        .evaluate("() => (document.body.innerText || '').replace(/\\s+/g, ' ').slice(0, 400)")
        .await
        .ok()
        .and_then(|r| r.into_value::<String>().ok())
        .unwrap_or_default();
    pf(&format!("      Setelah submit login: url={} teks={teks_login}\n", url_halaman(page).await));

    p("[2/5] Masukkan kode MFA...");
    for _ in 0..15 {
        if url_halaman(page).await.contains("kinerja") {
            p("      Tidak butuh MFA, langsung masuk.");
            return Ok(());
        }
        if tunggu_elemen(
            page,
            "input[inputmode='numeric'], input[autocomplete='one-time-code']",
            Duration::from_secs(2),
        )
        .await
        .is_ok()
        {
            break;
        }
        stabil(Duration::from_millis(500)).await;
    }

    let otp_input = match tunggu_elemen(
        page,
        "input[inputmode='numeric'], input[autocomplete='one-time-code'], input[maxlength='6']",
        Duration::from_secs(15),
    )
    .await
    {
        Ok(e) => e,
        Err(e) => {
            // Tanpa konteks ini, "halaman MFA tidak muncul" tidak bisa dibedakan
            // antara password ditolak, halaman masih memuat, atau selector berubah.
            let url = url_halaman(page).await;
            let teks = page
                .evaluate("() => (document.body.innerText || '').replace(/\\s+/g, ' ').slice(0, 240)")
                .await
                .ok()
                .and_then(|r| r.into_value::<String>().ok())
                .unwrap_or_default();
            return Err(anyhow!("halaman MFA tidak muncul: {e} | url={url} | teks={teks}"));
        }
    };

    let sisa = sisa_detik();
    if sisa < 8 {
        pf(&format!(
            "      Tunggu {}d supaya kode MFA tidak basi (window 30 detik)...\n",
            sisa + 1
        ));
        sleep(Duration::from_secs(sisa + 1)).await;
    }
    let otp = kode_totp(&akun.secret);
    pf(&format!("      Kode MFA: {otp}\n"));

    // Form OTP di SMARTASN memakai handler per-ketukan; type_str sekaligus sering
    // hanya terekam sebagian sehingga server menolak kode ("MFA salah" berulang).
    let _ = otp_input.click().await;
    let _ = otp_input
        .call_js_fn("function() { this.select(); this.value = ''; }", false)
        .await;
    for ch in otp.chars() {
        otp_input.type_str(&ch.to_string()).await?;
        stabil(Duration::from_millis(80)).await;
    }
    // Pastikan nilai benar-benar masuk walau framework mengabaikan event keyboard.
    let js = format!(
        "function() {{
            const el = this;
            if (!el.value || el.value.replace(/\\D/g, '') !== '{otp}') {{
                el.value = '{otp}';
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
            }}
            return el.value;
        }}"
    );
    let terisi = otp_input
        .call_js_fn(js.as_str(), false)
        .await
        .ok()
        .map(|r| format!("{r:?}"))
        .unwrap_or_default();
    pf(&format!("      Isi kolom OTP: {:?}\n", terisi));

    stabil(Duration::from_millis(300)).await;
    submit(page, Duration::from_secs(10)).await?;

    stabil(Duration::from_secs(2)).await;
    let url_akhir = url_halaman(page).await;
    let teks_akhir = page
        .evaluate("() => (document.body.innerText || '').replace(/\\s+/g, ' ').slice(0, 200)")
        .await
        .ok()
        .and_then(|r| r.into_value::<String>().ok())
        .unwrap_or_default();
    pf(&format!("      Setelah MFA: url={url_akhir} teks={teks_akhir}\n"));
    Ok(())
}

// =============================================
//   BUKA KINERJA
// =============================================

pub fn di_kinerja(u: &str) -> bool {
    u.contains("kinerja.jabarprov.go.id") && !u.contains("smartasn")
}

pub async fn cari_tab_kinerja(browser: &Browser, batas: Duration) -> Option<Page> {
    let deadline = Instant::now() + batas;
    loop {
        for p in browser.pages().await.unwrap_or_default() {
            if di_kinerja(&url_halaman(&p).await) {
                return Some(p);
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
        sleep(Duration::from_millis(300)).await;
    }
}

async fn klik_buka_aplikasi(page: &Page, batas: Duration) -> bool {
    let deadline = Instant::now() + batas;
    loop {
        if let Ok(els) = page.find_elements("button, a").await {
            for el in els {
                let txt = el.inner_text().await.ok().flatten().unwrap_or_default();
                let cocok = txt.contains("Buka Aplikasi Sekarang") || txt.contains("Buka Aplikasi");
                if cocok && terlihat(&el).await {
                    if el.click().await.is_ok() {
                        return true;
                    }
                    if el
                        .call_js_fn("function() { this.click(); }", false)
                        .await
                        .is_ok()
                    {
                        return true;
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(300)).await;
    }
}

pub async fn url_open_tertangkap(page: &Page) -> String {
    page.evaluate("() => window.__asnUrlOpen || \"\"")
        .await
        .ok()
        .and_then(|r| r.into_value::<String>().ok())
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn layak_dibuka(u: &str, url_sekarang: &str) -> bool {
    !u.is_empty()
        && (u.starts_with("http://") || u.starts_with("https://"))
        && u.contains("kinerja")
        && !di_kinerja(url_sekarang)
}

async fn buka_url_di_tab(browser: &Browser, rawurl: &str) {
    if url::Url::parse(rawurl).is_err() {
        return;
    }
    if browser.new_page(rawurl).await.is_ok() {
        stabil(Duration::from_secs(2)).await;
    }
}

async fn klik_card_kinerja(page: &Page) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        for target in ["Kinerja Pegawai", "Kinerja"] {
            let arg = serde_json::to_string(target).unwrap_or_else(|_| "\"\"".to_string());
            let js = format!("({JS_KLIK_KARTU})({arg})");
            if let Ok(res) = page.evaluate_expression(js).await {
                if let Ok(Some(txt)) = res.into_value::<Option<String>>() {
                    pf(&format!("      Kartu diklik: {txt:?}\n"));
                    return true;
                }
            }
        }
        sleep(Duration::from_millis(500)).await;
    }
    false
}

async fn pilih_tahun(page: &Page, tahun: &str) -> bool {
    if tunggu_elemen(page, "input[name='tahun']", Duration::from_secs(12))
        .await
        .is_err()
    {
        return false;
    }
    stabil(Duration::from_millis(500)).await;

    let arg = serde_json::to_string(tahun).unwrap_or_else(|_| "\"\"".to_string());
    let js = format!(
        r#"(tahun) => {{
		const r = document.querySelector("input[name='tahun'][value='" + tahun + "']");
		if (!r) return false;
		if (!r.checked) r.click();
		return r.checked;
	}}"#
    );
    let ok = page
        .evaluate_expression(format!("({js})({arg})"))
        .await
        .ok()
        .and_then(|r| r.into_value::<bool>().ok())
        .unwrap_or(false);
    if !ok {
        pf(&format!(
            "      Tahun {tahun} tidak ada di modal, pakai pilihan default.\n"
        ));
    }
    sleep(Duration::from_millis(300)).await;

    let js = r#"
() => {
	const btn = [...document.querySelectorAll("button")].find(b => {
		const t = (b.innerText || "").trim();
		const r = b.getBoundingClientRect();
		return r.width > 0 && r.height > 0 && t.includes("Lanjutkan");
	});
	if (!btn) return false;
	btn.click();
	return true;
}
"#;
    page.evaluate(js)
        .await
        .ok()
        .and_then(|r| r.into_value::<bool>().ok())
        .unwrap_or(false)
}

pub async fn buka_kinerja(page: Page, browser: &Browser, cfg: &Config) -> Result<Page> {
    let mulai = Instant::now();
    p("[3/5] Masuk dashboard SSO, buka Kinerja...");
    let page = halaman_hidup(browser, &page).await?;
    let url = url_halaman(&page).await;

    if url.contains("framer/kinerja") {
        p("      Halaman framer terdeteksi, klik 'Buka Aplikasi Sekarang'...");
        if klik_buka_aplikasi(&page, Duration::from_secs(20)).await {
            if let Some(tab) = cari_tab_kinerja(browser, Duration::from_secs(30)).await {
                stabil(Duration::from_secs(3)).await;
                pf(&format!(
                    "[4/5] Masuk ke aplikasi Kinerja ({:.1}s): {}\n",
                    mulai.elapsed().as_secs_f64(),
                    url_halaman(&tab).await
                ));
                return Ok(tab);
            }
        }
        let u = url_open_tertangkap(&page).await;
        if layak_dibuka(&u, &url_halaman(&page).await) {
            pf(&format!("      Buka URL hasil window.open: {:.80}\n", u));
            buka_url_di_tab(browser, &u).await;
            if let Some(tab) = cari_tab_kinerja(browser, Duration::from_secs(25)).await {
                stabil(Duration::from_secs(3)).await;
                pf(&format!(
                    "[4/5] Masuk ke aplikasi Kinerja ({:.1}s): {}\n",
                    mulai.elapsed().as_secs_f64(),
                    url_halaman(&tab).await
                ));
                return Ok(tab);
            }
        }
        p("      Tab tidak muncul, buka langsung URL Kinerja...");
        buka_url_di_tab(browser, &format!("{BASE_URL}/kinerjajabar/dashboard")).await;
        if let Some(tab) = cari_tab_kinerja(browser, Duration::from_secs(25)).await {
            stabil(Duration::from_secs(3)).await;
            pf(&format!(
                "[4/5] Masuk ke aplikasi Kinerja ({:.1}s): {}\n",
                mulai.elapsed().as_secs_f64(),
                url_halaman(&tab).await
            ));
            return Ok(tab);
        }
        screenshot_debug(&page, "debug.png").await;
        return Err(anyhow!("halaman framer ada tapi tab Kinerja tidak muncul"));
    }

    // Alur lama: dashboard SSO dengan card Kinerja.
    if !klik_card_kinerja(&page).await {
        page.goto(BASE_URL)
            .await
            .map_err(|e| anyhow!("buka dashboard Kinerja: {e}"))?;
        stabil(Duration::from_secs(2)).await;
    }

    sleep(Duration::from_secs_f64(cfg.jeda_dashboard)).await;
    pilih_tahun(&page, &cfg.tahun).await;

    let mut tab = cari_tab_kinerja(browser, Duration::from_secs(20)).await;
    if tab.is_none() {
        tab = cari_tab_kinerja(browser, Duration::from_secs(2)).await;
    }
    if tab.is_none() {
        p("      Klik 'Buka Aplikasi Sekarang'...");
        if klik_buka_aplikasi(&page, Duration::from_secs(8)).await {
            tab = cari_tab_kinerja(browser, Duration::from_secs(15)).await;
        }
    }
    if tab.is_none() {
        let u = url_open_tertangkap(&page).await;
        if layak_dibuka(&u, &url_halaman(&page).await) {
            pf(&format!(
                "      Pop-up tetap gagal; buka URL hasil window.open: {:.80}\n",
                u
            ));
            buka_url_di_tab(browser, &u).await;
            tab = cari_tab_kinerja(browser, Duration::from_secs(25)).await;
        }
    }

    if let Some(tab) = tab {
        stabil(Duration::from_secs(2)).await;
        pf(&format!(
            "[4/5] Masuk ke aplikasi Kinerja ({:.1}s): {}\n",
            mulai.elapsed().as_secs_f64(),
            url_halaman(&tab).await
        ));
        return Ok(tab);
    }

    screenshot_debug(&page, "debug.png").await;
    let mut urls = Vec::new();
    for p in browser.pages().await.unwrap_or_default() {
        urls.push(url_halaman(&p).await);
    }
    Err(anyhow!(
        "tidak sampai ke aplikasi Kinerja. Tab yang ada: {urls:?}"
    ))
}

// =============================================
//   AMBIL & ISI REVIEW
// =============================================

async fn tutup_dialog_berita(page: &Page) {
    if let Ok(els) = page
        .find_elements("h1[id^='headlessui-dialog-title'] svg")
        .await
    {
        for el in els {
            if terlihat(&el).await && el.click().await.is_ok() {
                p("      Dialog 'Berita' ditutup.");
                stabil(Duration::from_secs(1)).await;
                return;
            }
        }
    }
    if tunggu_elemen(
        page,
        "h1[id^='headlessui-dialog-title']",
        Duration::from_millis(1500),
    )
    .await
    .is_ok()
    {
        if let Ok(body) = page.find_element("body").await {
            let _ = body.press_key("Escape").await;
        }
        stabil(Duration::from_millis(500)).await;
    }
}

#[derive(Default, serde::Deserialize)]
struct HasilKartu {
    #[serde(default)]
    total: i64,
    #[serde(default)]
    belum: Vec<String>,
}

async fn eval_kartu(page: &Page) -> HasilKartu {
    match page.evaluate(JS_KARTU).await {
        Ok(res) => res
            .into_value::<serde_json::Value>()
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default(),
        Err(_) => HasilKartu::default(),
    }
}

pub async fn ambil_paths(page: &Page) -> Vec<String> {
    let mulai = Instant::now();
    p("[5/5] Buka halaman review perilaku...");
    tutup_dialog_berita(page).await;

    for _ in 0..3 {
        if url_halaman(page).await.contains("review-perilaku") {
            break;
        }
        let klik = page
            .evaluate(JS_KLIK_MENU_REVIEW)
            .await
            .ok()
            .and_then(|r| r.into_value::<bool>().ok())
            .unwrap_or(false);
        if klik {
            p("      Klik menu 'Review Perilaku'...");
        } else {
            let _ = page.evaluate(JS_PUSH_STATE).await;
            p("      Pindah route via history API...");
        }
        stabil(Duration::from_secs(5)).await;
        if url_halaman(page).await.contains("review-perilaku") {
            break;
        }
        pf(&format!(
            "      Masih di {}, ulangi...\n",
            url_halaman(page).await
        ));
        sleep(Duration::from_secs(2)).await;
    }

    if tunggu_elemen(
        page,
        "a[href*='review-perilaku/']",
        Duration::from_secs(20),
    )
    .await
    .is_err()
    {
        screenshot_debug(page, "debug.png").await;
        p("      Card tidak muncul. Screenshot: debug.png");
        return Vec::new();
    }

    sleep(Duration::from_millis(600)).await;
    let mut hasil = eval_kartu(page).await;
    if hasil.total > 0 && hasil.belum.is_empty() {
        sleep(Duration::from_millis(1500)).await;
        hasil = eval_kartu(page).await;
    }

    let mut paths: Vec<String> = hasil.belum.into_iter().filter(|s| !s.is_empty()).collect();
    if hasil.total == 0 {
        if let Ok(res) = page.evaluate(JS_KARTU_LAMA).await {
            if let Ok(v) = res.into_value::<Vec<String>>() {
                paths.extend(v.into_iter().filter(|s| !s.is_empty()));
            }
        }
    } else {
        pf(&format!(
            "      {} kartu ditemukan, {} belum direview ({:.1}s)\n",
            hasil.total,
            paths.len(),
            mulai.elapsed().as_secs_f64()
        ));
    }

    let mut lihat = std::collections::HashSet::new();
    paths.retain(|p| lihat.insert(p.clone()));
    paths
}

pub async fn isi_review(page: &Page, path: &str) -> bool {
    let u = if path.starts_with('/') {
        format!("{BASE_URL}{path}")
    } else {
        path.to_string()
    };
    let _ = page.goto(&u).await;

    if tunggu_elemen(page, ".hidden.md\\:flex", Duration::from_secs(15))
        .await
        .is_err()
    {
        p("  SKIP: Form tidak muncul");
        return false;
    }

    let jumlah = match page.evaluate(JS_KLIK_SELALU).await {
        Ok(res) => res.into_value::<i64>().unwrap_or(0),
        Err(_) => {
            p("  SKIP: Tombol tidak ditemukan");
            return false;
        }
    };
    if jumlah == 0 {
        p("  SKIP: Tombol tidak ditemukan");
        return false;
    }
    pf(&format!("  {jumlah} aspek diklik sekaligus\n"));

    let mut simpan = None;
    if let Ok(els) = page.find_elements("button").await {
        for el in els {
            let txt = el.inner_text().await.ok().flatten().unwrap_or_default();
            if txt.trim() == "Simpan" {
                simpan = Some(el);
                break;
            }
        }
    }
    let Some(simpan) = simpan else {
        p("  SKIP: Tombol Simpan tidak ditemukan");
        return false;
    };
    let _ = simpan.scroll_into_view().await;
    if simpan.click().await.is_err() {
        p("  SKIP: gagal klik Simpan");
        return false;
    }
    stabil(Duration::from_secs(10)).await;
    p("  Tersimpan!\n");
    true
}

// =============================================
//   SATU AKUN / SEMUA AKUN
// =============================================

pub async fn satu_akun(page: Page, browser: &Browser, akun: &Akun, cfg: &Config) -> Result<()> {
    let mut page = page;
    let mut terakhir = None;
    for percobaan in 0..3 {
        match login(&page, akun).await {
            Ok(()) => {
                terakhir = None;
                break;
            }
            Err(e) => {
                if percobaan == 2 {
                    return Err(e);
                }
                pf(&format!("      Login gagal, ulangi ({e})\n"));
                let _ = browser.clear_cookies().await;
                sleep(Duration::from_secs(3)).await;
                terakhir = Some(e);
            }
        }
    }
    if let Some(e) = terakhir {
        return Err(e);
    }

    page = halaman_hidup(browser, &page).await?;
    page = buka_kinerja(page, browser, cfg).await?;
    let paths = ambil_paths(&page).await;

    if paths.is_empty() {
        p("Tidak ada rekan yang perlu direview.");
        return Ok(());
    }

    pf(&format!("\nTotal rekan belum direview: {}\n\n", paths.len()));
    let mut berhasil = 0usize;
    for (i, path) in paths.iter().enumerate() {
        pf(&format!("[{}/{}] {}\n", i + 1, paths.len(), path));
        if isi_review(&page, path).await {
            berhasil += 1;
        }
        sleep(Duration::from_secs(1)).await;
    }
    pf(&format!(
        "Selesai! {}/{} review berhasil disubmit.\n",
        berhasil,
        paths.len()
    ));
    Ok(())
}

pub async fn jalankan(daftar: &[Akun], cfg: &Config, headless: bool) -> Result<()> {
    let browser = luncurkan(headless).await?;
    let _ = browser.clear_cookies().await;

    for (i, akun) in daftar.iter().enumerate() {
        pf(&format!(
            "\n==============================================\n"
        ));
        pf(&format!(
            "AKUN {}/{}: {} | tahun {}\n",
            i + 1,
            daftar.len(),
            akun.nip,
            cfg.tahun
        ));
        pf(&format!(
            "==============================================\n"
        ));

        let halaman = browser.pages().await.unwrap_or_default();
        let page = if let Some(first) = halaman.first() {
            let first = first.clone();
            for tab_lama in halaman.iter().skip(1) {
                let _ = tab_lama.clone().close().await;
            }
            let _ = first.goto("about:blank").await;
            first
        } else {
            browser.new_page("about:blank").await?
        };

        let _ = page.evaluate_on_new_document(JS_TANGKAP_OPEN).await;

        if let Err(e) = satu_akun(page, &browser, akun, cfg).await {
            pf(&format!(
                "ERROR akun {} ({}): {e}\n",
                i + 1,
                akun.nip
            ));
            let tab_err = browser.pages().await.ok().and_then(|ps| ps.into_iter().last());
            if let Some(tab) = &tab_err {
                let nama = if headless {
                    format!("debug_{}.png", akun.nip)
                } else {
                    format!("debug{}.png", i + 1)
                };
                screenshot_debug(tab, &nama).await;
                pf(&format!("URL saat error: {}\n", url_halaman(tab).await));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{di_kinerja, layak_dibuka};

    #[test]
    fn deteksi_tab_kinerja() {
        assert!(di_kinerja("https://kinerja.jabarprov.go.id/kinerjajabar/dashboard"));
        assert!(!di_kinerja("https://smartasn.jabarprov.go.id/framer/kinerja"));
        assert!(!di_kinerja("https://kinerja.jabarprov.go.id.smartasn.example/"));
    }

    #[test]
    fn url_hasil_window_open() {
        assert!(layak_dibuka(
            "https://kinerja.jabarprov.go.id/x",
            "https://smartasn.jabarprov.go.id/"
        ));
        assert!(!layak_dibuka("javascript:void(0)", "https://smartasn.jabarprov.go.id/"));
        assert!(!layak_dibuka(
            "https://kinerja.jabarprov.go.id/x",
            "https://kinerja.jabarprov.go.id/y"
        ));
    }
}
