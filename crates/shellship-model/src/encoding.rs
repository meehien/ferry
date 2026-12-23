//! Per-server file-name encodings, converted with the C library's iconv (as
//! GLib's g_convert does), so every charset the system knows works. Windows
//! has none: there it is `encoding_rs`.

use std::sync::Arc;

use shellship_core::codec::{Codec, NameCodec};

pub const CHARSETS: &[(&str, &str)] = &[
    ("", "Unicode (UTF-8, the default)"),
    ("ISO-8859-1", "Western (ISO-8859-1)"),
    ("WINDOWS-1252", "Western (Windows-1252)"),
    ("ISO-8859-15", "Western (ISO-8859-15)"),
    ("WINDOWS-1250", "Central European (Windows-1250)"),
    ("ISO-8859-2", "Central European (ISO-8859-2)"),
    ("WINDOWS-1251", "Cyrillic (Windows-1251)"),
    ("KOI8-R", "Cyrillic (KOI8-R)"),
    ("WINDOWS-1253", "Greek (Windows-1253)"),
    ("WINDOWS-1254", "Turkish (Windows-1254)"),
    ("SHIFT_JIS", "Japanese (Shift_JIS)"),
    ("EUC-JP", "Japanese (EUC-JP)"),
    ("GB18030", "Chinese, Simplified (GB18030)"),
    ("BIG5", "Chinese, Traditional (Big5)"),
    ("EUC-KR", "Korean (EUC-KR)"),
];

/// Convert all of `input` from one charset to another; None if a character
/// cannot be converted or the input ends mid-character (as g_convert fails).
#[cfg(not(target_os = "linux"))]
pub fn convert(input: &[u8], to: &str, from: &str) -> Option<Vec<u8>> {
    let latin = |name: &str| name.eq_ignore_ascii_case("ISO-8859-1");
    // The one of web browsers is another one.
    let text: String = if latin(from) {
        input.iter().map(|b| char::from(*b)).collect()
    } else {
        encoding_rs::Encoding::for_label(from.as_bytes())?.decode_without_bom_handling_and_without_replacement(input)?.into_owned()
    };
    if latin(to) {
        return text.chars().map(|c| u8::try_from(c).ok()).collect();
    }
    let (out, _, failed) = encoding_rs::Encoding::for_label(to.as_bytes())?.encode(&text);
    (!failed).then(|| out.into_owned())
}

/// Convert all of `input` from one charset to another; None if a character
/// cannot be converted or the input ends mid-character (as g_convert fails).
#[cfg(target_os = "linux")]
pub fn convert(input: &[u8], to: &str, from: &str) -> Option<Vec<u8>> {
    use std::ffi::CString;
    let (to, from) = (CString::new(to).ok()?, CString::new(from).ok()?);
    // SAFETY: iconv_open with valid C strings; the handle is closed below.
    let cd = unsafe { libc::iconv_open(to.as_ptr(), from.as_ptr()) };
    if cd as isize == -1 {
        return None;
    }
    let mut out = vec![0u8; input.len() * 4 + 16];
    let mut inbuf = input.as_ptr() as *mut libc::c_char;
    let mut inleft = input.len();
    let mut outbuf = out.as_mut_ptr() as *mut libc::c_char;
    let mut outleft = out.len();
    let ok = loop {
        // SAFETY: the pointers and counts describe `input` and `out`, which outlive the call.
        let r = unsafe { libc::iconv(cd, &mut inbuf, &mut inleft, &mut outbuf, &mut outleft) };
        if r != usize::MAX {
            // Flush any shift state.
            let r = unsafe { libc::iconv(cd, std::ptr::null_mut(), std::ptr::null_mut(), &mut outbuf, &mut outleft) };
            break r != usize::MAX;
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::E2BIG) {
            let used = out.len() - outleft;
            out.resize(out.len() * 2, 0);
            outbuf = unsafe { out.as_mut_ptr().add(used) } as *mut libc::c_char;
            outleft = out.len() - used;
            continue;
        }
        break false;
    };
    unsafe { libc::iconv_close(cd) };
    ok.then(|| {
        out.truncate(out.len() - outleft);
        out
    })
}

struct Charset(String);

impl Codec for Charset {
    fn decode(&self, raw: &[u8]) -> String {
        match convert(raw, "UTF-8", &self.0) {
            Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            None => String::from_utf8_lossy(raw).into_owned(),
        }
    }
    fn encode(&self, text: &str) -> Vec<u8> {
        convert(text.as_bytes(), &self.0, "UTF-8").unwrap_or_else(|| text.as_bytes().to_vec())
    }
}

/// The codec configured for a server, if it does not use UTF-8.
pub fn codec_for(server_label: &str) -> Option<NameCodec> {
    let charset = Some(crate::sites::value(server_label, "encoding")).filter(|c| !c.is_empty())?;
    Some(NameCodec(Arc::new(Charset(charset))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let c = Charset("ISO-8859-1".into());
        assert_eq!(c.decode(b"caf\xe9"), "café");
        assert_eq!(c.encode("über"), b"\xfcber");
        let j = Charset("SHIFT_JIS".into());
        assert_eq!(j.decode(&j.encode("日本語.txt")), "日本語.txt");
        // Not convertible: kept as UTF-8, as before.
        assert_eq!(c.encode("日"), "日".as_bytes());
        assert_eq!(convert(b"\xff", "UTF-8", "UTF-8"), None);
        let long = "é".repeat(5000);
        assert_eq!(c.decode(&c.encode(&long)), long);
    }
}
