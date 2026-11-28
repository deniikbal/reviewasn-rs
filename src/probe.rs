use anyhow::Result;
use chromiumoxide::browser::Browser;
use chromiumoxide::page::Page;
use std::time::Duration;
use tokio::time::sleep;

use crate::browser::{
    ambil_paths, buka_kinerja, halaman_hidup, login, luncurkan, screenshot_debug,
    url_halaman, url_open_tertangkap, JS_TANGKAP_OPEN,
};
use crate::config::{baca_config, base_dir};
use crate::ui::{p, pf};

const JS_PROBE: &str = r#"
() => {
	const norm = s => (s || "").replace(/\s+/g, " ").trim();
	const out = { url: location.href, judul: document.title, kandidat: [], layanan: "", nav: [] };

	document.querySelectorAll("a,button,[role='button'],div,span,li").forEach(el => {
		const t = norm(el.innerText);
		if (!t || t.length > 200) return;
		if (!/kinerja/i.test(t)) return;
		const r = el.getBoundingClientRect();
		if (r.width === 0 || r.height === 0) return;
		out.kandidat.push({
			tag: el.tagName,
			cls: (el.className || "").toString().slice(0, 140),
			href: el.getAttribute("href") || "",
			onclick: (el.getAttribute("onclick") || "").slice(0, 80),
			text: t.slice(0, 120),
			x: Math.round(r.x), y: Math.round(r.y),
			w: Math.round(r.width), h: Math.round(r.height)
		});
	});

	document.querySelectorAll("header a, nav a").forEach(a => {
		out.nav.push({ href: a.getAttribute("href") || "", text: norm(a.innerText).slice(0, 60) });
	});

	const semua = [...document.querySelectorAll("div,section")];
	const sec = semua.find(el => {
		const t = norm(el.innerText);
		return t.startsWith("Layanan Unggulan") && el.querySelectorAll("a,button").length > 0 && t.length < 2000;
	});
	if (sec) out.layanan = sec.outerHTML.slice(0, 12000);
	return out;
}
"#;

const JS_DETAIL: &str = r#"
() => {
	const norm = s => (s || "").replace(/\s+/g, " ").trim();
	const out = { url: location.href, tombol: [], input: [], dialog: [], teks: "" };
	document.querySelectorAll("button, a").forEach(el => {
		const r = el.getBoundingClientRect();
		if (r.width === 0 || r.height === 0) return;
		out.tombol.push({ tag: el.tagName, cls: (el.className||"").toString().slice(0,120),
			text: norm(el.innerText).slice(0,60), href: el.getAttribute("href")||"" });
	});
	document.querySelectorAll("input, select, [role='radio'], [role='option']").forEach(el => {
		out.input.push({ tag: el.tagName, type: el.getAttribute("type")||"", name: el.getAttribute("name")||"",
			value: el.value||"", text: norm(el.innerText).slice(0,40) });
	});
	document.querySelectorAll("[role='dialog'], [class*='fixed'][class*='inset-0']").forEach(el => {
		out.dialog.push(el.outerHTML.slice(0, 6000));
	});
	out.teks = norm(document.body.innerText).slice(0, 1500);
	return out;
}
"#;

fn tulis_file(nama: &str, data: &[u8]) {
    let path = base_dir().join(nama);
    let _ = std::fs::write(&path, data);
    pf(&format!("      -> {nama} ({} byte)\n", data.len()));
}

async fn tab_semua(browser: &Browser) -> Vec<String> {
    let mut urls = Vec::new();
    for p in browser.pages().await.unwrap_or_default() {
        urls.push(url_halaman(&p).await);
    }
    urls
}

async fn page_hidup(browser: &Browser) -> Result<Page> {
    let ps = browser.pages().await.unwrap_or_default();
    if let Some(p) = ps.last() {
        return Ok(p.clone());
    }
    Ok(browser.new_page("about:blank").await?)
}

async fn buang_probe(page: &Page, label: &str) {
    match page.evaluate(JS_PROBE).await {
        Ok(res) => {
            let data = res
                .into_value::<serde_json::Value>()
                .ok()
                .and_then(|v| serde_json::to_string_pretty(&v).ok())
                .unwrap_or_default();
            tulis_file(&format!("probe_{label}.json"), data.as_bytes());
        }
        Err(e) => pf(&format!("      probe {label} gagal: {e}\n")),
    }
}

async fn klik_teks(page: &Page, teks: &str) -> bool {
    let arg = serde_json::to_string(teks).unwrap_or_else(|_| "\"\"".to_string());
    let js = format!(
        r#"(t) => {{
	const norm = s => (s || "").replace(/\s+/g, " ").trim();
	const el = [...document.querySelectorAll("a,button,[role='button'],div")].find(e => {{
		const s = norm(e.innerText);
		return s === t && e.getBoundingClientRect().width > 0;
	}});
	if (!el) return false;
	el.click();
	return true;
}}({arg})"#
    );
    page.evaluate_expression(js)
        .await
        .ok()
        .and_then(|r| r.into_value::<bool>().ok())
        .unwrap_or(false)
}

pub async fn probe() -> Result<()> {
    let cfg = baca_config();
    let Some(akun) = cfg.akun.first().cloned() else {
        p("Tidak ada akun di akun.json");
        return Ok(());
    };

    let browser = luncurkan(true).await?;
    let page = browser.new_page("about:blank").await?;
    let _ = page
        .evaluate_on_new_document(JS_TANGKAP_OPEN)
        .await;

    p("=== PROBE: login ===");
    if let Err(e) = login(&page, &akun).await {
        pf(&format!("Login gagal: {e}\n"));
    }
    pf(&format!("      Tab setelah login: {:?}\n", tab_semua(&browser).await));

    let mut page = page_hidup(&browser).await?;
    sleep(Duration::from_secs(4)).await;
    buang_probe(&page, "1_dashboard").await;

    p("=== PROBE: klik teks persis 'Kinerja' ===");
    let ok = klik_teks(&page, "Kinerja").await;
    pf(&format!("      klik berhasil={ok}\n"));
    sleep(Duration::from_millis(2500)).await;
    pf(&format!("      Tab: {:?}\n", tab_semua(&browser).await));
    page = page_hidup(&browser).await?;
    buang_probe(&page, "2_setelah_klik_teks").await;

    p("=== PROBE: klik kartu 'Kinerja Kinerja Pegawai' ===");
    let ok = klik_teks(&page, "Kinerja Kinerja Pegawai").await;
    pf(&format!("      klik berhasil={ok}\n"));
    sleep(Duration::from_secs(3)).await;
    pf(&format!("      Tab: {:?}\n", tab_semua(&browser).await));
    page = page_hidup(&browser).await?;
    buang_probe(&page, "3_setelah_klik_kartu").await;

    pf(&format!(
        "      window.open tertangkap: {:?}\n",
        url_open_tertangkap(&page).await
    ));
    screenshot_debug(&page, "probe.png").await;

    if let Ok(res) = page.evaluate(JS_DETAIL).await {
        if let Ok(v) = res.into_value::<serde_json::Value>() {
            if let Ok(data) = serde_json::to_string_pretty(&v) {
                tulis_file("probe_5_modal.json", data.as_bytes());
            }
        }
    }

    p("=== PROBE: pilih tahun + Lanjutkan ===");
    let tahun = serde_json::to_string(&cfg.tahun).unwrap_or_else(|_| "\"\"".to_string());
    let js = format!(
        r#"(tahun) => {{
		const out = {{ radio: false, lanjut: false }};
		const r = document.querySelector("input[name='tahun'][value='" + tahun + "']");
		if (r) {{ r.click(); out.radio = r.checked; }}
		const btn = [...document.querySelectorAll("button")].find(b =>
			(b.innerText || "").includes("Lanjutkan") && b.getBoundingClientRect().width > 0);
		if (btn) {{ btn.click(); out.lanjut = true; }}
		return out;
	}}({tahun})"#
    );
    match page.evaluate_expression(js).await {
        Ok(res) => {
            let v = res.into_value::<serde_json::Value>().unwrap_or_default();
            pf(&format!(
                "      radio={} lanjut={}\n",
                v.get("radio").and_then(|x| x.as_bool()).unwrap_or(false),
                v.get("lanjut").and_then(|x| x.as_bool()).unwrap_or(false)
            ));
        }
        Err(e) => pf(&format!("      gagal: {e}\n")),
    }

    for i in 0..10 {
        sleep(Duration::from_secs(1)).await;
        let urls = tab_semua(&browser).await;
        pf(&format!("      t+{}s tab: {:?}\n", i + 1, urls));
        if urls.len() > 1 {
            break;
        }
    }
    pf(&format!(
        "      window.open tertangkap: {:?}\n",
        url_open_tertangkap(&page).await
    ));
    page = page_hidup(&browser).await?;
    screenshot_debug(&page, "probe_lanjut.png").await;
    buang_probe(&page, "6_setelah_lanjut").await;

    p("=== PROBE selesai ===");
    print!("Tekan Enter untuk menutup browser...");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    Ok(())
}

pub async fn cek_alur() -> Result<()> {
    let cfg = baca_config();
    let Some(akun) = cfg.akun.first().cloned() else {
        p("Tidak ada akun di akun.json");
        return Ok(());
    };

    let browser = luncurkan(true).await?;
    let page = browser.new_page("about:blank").await?;
    let _ = page
        .evaluate_on_new_document(JS_TANGKAP_OPEN)
        .await;

    if let Err(e) = login(&page, &akun).await {
        pf(&format!("GAGAL login: {e}\n"));
        return Ok(());
    }
    let page = halaman_hidup(&browser, &page).await?;

    let tab = match buka_kinerja(page, &browser, &cfg).await {
        Ok(t) => t,
        Err(e) => {
            pf(&format!("GAGAL buka Kinerja: {e}\n"));
            let page = page_hidup(&browser).await?;
            screenshot_debug(&page, "cek_gagal.png").await;
            return Ok(());
        }
    };

    let paths = ambil_paths(&tab).await;
    pf(&format!(
        "HASIL: {} kartu 'Belum Direview' terbaca.\n",
        paths.len()
    ));
    for (i, s) in paths.iter().enumerate() {
        if i >= 5 {
            pf(&format!("  ... dan {} lagi\n", paths.len() - 5));
            break;
        }
        pf(&format!("  - {s}\n"));
    }
    screenshot_debug(&tab, "cek_kinerja.png").await;
    Ok(())
}
