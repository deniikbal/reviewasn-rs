use base32::Alphabet;
use base64::Engine;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

/// Terima secret mentah base32, otpauth://totp/..., atau
/// otpauth-migration://offline?data=... (ekspor Google Authenticator).
pub fn normalisasi_secret(teks: &str) -> String {
    let t = teks.trim();
    if t.is_empty() {
        return String::new();
    }
    let low = t.to_lowercase();

    if low.starts_with("otpauth-migration://") {
        let Ok(u) = Url::parse(t) else {
            return String::new();
        };
        let data = u
            .query_pairs()
            .find(|(k, _)| k == "data")
            .map(|(_, v)| v.to_string())
            .unwrap_or_default();
        let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(data) else {
            return String::new();
        };
        let outer = parse_proto(&raw);
        let Some(inner_list) = outer.get(&1).filter(|v| !v.is_empty()) else {
            return String::new();
        };
        let inner = parse_proto(&inner_list[0]);
        let Some(keys) = inner.get(&1).filter(|v| !v.is_empty()) else {
            return String::new();
        };
        return base32::encode(Alphabet::Rfc4648 { padding: false }, &keys[0]);
    }

    let mut t = t.to_string();
    if low.starts_with("otpauth://") {
        let Ok(u) = Url::parse(t.as_str()) else {
            return String::new();
        };
        t = u
            .query_pairs()
            .find(|(k, _)| k == "secret")
            .map(|(_, v)| v.to_string())
            .unwrap_or_default();
    }

    let t: String = t
        .chars()
        .filter(|c| *c != ' ' && *c != '-')
        .collect::<String>()
        .to_uppercase();
    let t = t.trim_end_matches('=').to_string();
    if base32_decode(&t).is_none() {
        return String::new();
    }
    t
}

fn base32_decode(teks: &str) -> Option<Vec<u8>> {
    let pad = (8 - teks.len() % 8) % 8;
    let padded = format!("{}{}", teks, "=".repeat(pad));
    base32::decode(Alphabet::Rfc4648 { padding: true }, &padded)
}

/// Parse satu varint. Mengembalikan (nilai, posisi baru) atau None kalau data habis.
pub fn parse_varint(data: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let mut hasil = 0u64;
    let mut shift = 0u32;
    loop {
        let b = *data.get(pos)?;
        pos += 1;
        hasil |= u64::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    Some((hasil, pos))
}

/// field number -> daftar nilai (varint sebagai 8 byte little-endian, bytes apa adanya).
pub fn parse_proto(data: &[u8]) -> HashMap<u64, Vec<Vec<u8>>> {
    let mut fields: HashMap<u64, Vec<Vec<u8>>> = HashMap::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let Some((tag, p2)) = parse_varint(data, pos) else {
            break;
        };
        pos = p2;
        let field = tag >> 3;
        let wtype = tag & 7;
        match wtype {
            0 => {
                let Some((val, p3)) = parse_varint(data, pos) else {
                    break;
                };
                pos = p3;
                fields.entry(field).or_default().push(val.to_le_bytes().to_vec());
            }
            2 => {
                let Some((ln, p3)) = parse_varint(data, pos) else {
                    break;
                };
                pos = p3;
                let ln = ln as usize;
                if pos + ln > data.len() {
                    break;
                }
                fields
                    .entry(field)
                    .or_default()
                    .push(data[pos..pos + ln].to_vec());
                pos += ln;
            }
            _ => break,
        }
    }
    fields
}

/// RFC 6238, SHA-1, 6 digit, 30 detik.
pub fn kode_totp(secret: &str) -> String {
    kode_totp_pada(secret, unix_sekarang())
}

pub fn kode_totp_pada(secret: &str, unix: u64) -> String {
    let Some(key) = base32_decode(secret) else {
        return String::new();
    };
    let counter = unix / 30;
    let mut mac = match Hmac::<Sha1>::new_from_slice(&key) {
        Ok(m) => m,
        Err(_) => return String::new(),
    };
    mac.update(&counter.to_be_bytes());
    let sum = mac.finalize().into_bytes();
    let off = (sum[sum.len() - 1] & 0x0F) as usize;
    let code = (u32::from_be_bytes([sum[off], sum[off + 1], sum[off + 2], sum[off + 3]])
        & 0x7FFF_FFFF)
        % 1_000_000;
    format!("{code:06}")
}

pub fn sisa_detik() -> u64 {
    30 - unix_sekarang() % 30
}

fn unix_sekarang() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totp_rfc6238() {
        // RFC 6238, secret ASCII "12345678901234567890", 6 digit.
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        assert_eq!(kode_totp_pada(secret, 59), "287082");
        assert_eq!(kode_totp_pada(secret, 1111111109), "081804");
    }

    #[test]
    fn secret_mentah_dinormalisasi() {
        assert_eq!(normalisasi_secret("jbswy3dp ehpk3pxp"), "JBSWY3DPEHPK3PXP");
        assert_eq!(
            normalisasi_secret("otpauth://totp/ASN?secret=JBSWY3DPEHPK3PXP&issuer=x"),
            "JBSWY3DPEHPK3PXP"
        );
        assert_eq!(normalisasi_secret("bukan-secret!"), "");
    }

    #[test]
    fn secret_migrasi_google_authenticator() {
        let secret = b"JBSWY3DPEHPK3PXP";
        // OtpParameters { secret = 1: bytes }
        let mut inner = vec![0x0A, secret.len() as u8];
        inner.extend_from_slice(secret);
        // MigrationPayload { otp_parameters = 1: bytes }
        let mut outer = vec![0x0A, inner.len() as u8];
        outer.extend_from_slice(&inner);
        let data = base64::engine::general_purpose::STANDARD.encode(&outer);
        let uri = format!("otpauth-migration://offline?data={data}");
        // Sama seperti versi Go: padding "=" dibuang.
        assert_eq!(normalisasi_secret(&uri), "JJBFGV2ZGNCFARKIKBFTGUCYKA");
    }

    #[test]
    fn varint_dan_proto() {
        // field 1, wire type 2, panjang 2, isi "hi"
        let data = [0x0A, 0x02, b'h', b'i'];
        let f = parse_proto(&data);
        assert_eq!(f.get(&1).unwrap()[0], b"hi");
        // varint 300
        assert_eq!(parse_varint(&[0xAC, 0x02], 0), Some((300, 2)));
        assert_eq!(parse_varint(&[0x80], 0), None);
    }
}
