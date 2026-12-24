//! Signes de danger lisibles dans un fichier, sans antivirus ni réseau.
//!
//! Le contenu est hostile : tout est lu avec des bornes, rien n'est décompressé.

use sha2::{Digest, Sha256};

/// Programmes, scripts et raccourcis : les ouvrir peut lancer du code.
const PROGRAMS: &[&str] = &[
    "exe", "msi", "msix", "bat", "cmd", "com", "scr", "pif", "cpl", "hta", "js", "jse", "vbs", "vbe", "wsf", "wsh", "ps1", "reg", "jar", "sh", "bash", "run",
    "appimage", "desktop", "lnk", "url", "scf", "py", "pl", "rb", "deb", "rpm", "flatpakref", "flatpak", "snap", "apk", "dmg", "pkg", "command", "app", "chm",
];
const DISKS: &[&str] = &["iso", "img", "vhd", "vhdx", "udf"];
const ARCHIVES: &[&str] = &["zip", "rar", "7z", "gz", "tgz", "bz2", "xz", "cab", "ace", "arj"];
/// Extensions rassurantes, celles qu'un piège met en avant.
const DOCUMENTS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "txt", "csv", "jpg", "jpeg", "png", "gif", "webp", "mp3", "mp4", "avi", "zip",
];

pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn extension(name: &str) -> String {
    name.trim_end().rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// Vrai pour un fichier qu'Epistola n'ouvre jamais lui-même.
pub fn is_program(name: &str) -> bool {
    let ext = extension(name);
    PROGRAMS.contains(&ext.as_str()) || ["html", "htm", "svg"].contains(&ext.as_str())
}

/// Raisons de se méfier, en phrases courtes. Vide : rien de visible, ce qui ne prouve rien.
pub fn inspect(name: &str, data: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let ext = extension(name);
    let is = |list: &[&str]| list.contains(&ext.as_str());
    let inner = name.rsplit_once('.').map(|(stem, _)| extension(stem)).unwrap_or_default();

    if is(PROGRAMS) && DOCUMENTS.contains(&inner.as_str()) {
        out.push(format!("Double extension trompeuse : c'est un fichier .{ext}, pas un .{inner}"));
    } else if is(PROGRAMS) {
        out.push("Programme, script ou raccourci".into());
    } else if is(DISKS) {
        out.push("Image disque, souvent utilisée pour cacher un programme".into());
    }

    let real = real_type(data);
    if let Some(program) = real.filter(|r| r.program) {
        if !is(PROGRAMS) {
            out.push(format!("Le contenu est {}, malgré l'extension « .{ext} »", program.name));
        }
    } else if let Some(r) = real.filter(|r| !r.extensions.contains(&ext.as_str())) {
        // Seules les extensions au format bien connu permettent de parler de tromperie.
        let known = ["pdf", "jpg", "jpeg", "png", "gif", "webp", "docx", "xlsx", "pptx", "doc", "xls", "ppt", "zip", "rar", "7z"];
        let both_images = r.image && ["jpg", "jpeg", "png", "gif", "webp"].contains(&ext.as_str());
        if known.contains(&ext.as_str()) && !both_images {
            out.push(format!("Le contenu est {}, malgré l'extension « .{ext} »", r.name));
        }
    }

    if data.starts_with(b"PK") {
        let entries = zip_entries(data);
        if entries.iter().any(|e| e.encrypted) {
            out.push("Archive chiffrée : l'antivirus ne peut pas voir ce qu'elle contient".into());
        }
        if entries.iter().any(|e| e.name.to_ascii_lowercase().ends_with("vbaproject.bin")) {
            out.push("Document Office avec des macros".into());
        }
        // Les formats Office et JAR sont aussi des ZIP, avec leurs propres fichiers internes.
        if is(ARCHIVES) && entries.iter().any(|e| PROGRAMS.contains(&extension(&e.name).as_str())) {
            out.push("L'archive contient un programme ou un script".into());
        }
        let packed: u64 = entries.iter().map(|e| e.packed).sum();
        let full: u64 = entries.iter().map(|e| e.full).sum();
        if full > 1 << 30 && full / packed.max(1) > 100 {
            out.push("Archive anormalement compressée, qui peut saturer le disque".into());
        }
    } else if encrypted_archive(data) {
        out.push("Archive chiffrée : l'antivirus ne peut pas voir ce qu'elle contient".into());
    } else if data.starts_with(OLE) {
        // Les noms internes d'un document OLE sont en UTF-16.
        let has = |name: &str| contains(data, &name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        if has("_VBA_PROJECT") {
            out.push("Document Office avec des macros".into());
        }
        if has("EncryptedPackage") {
            out.push("Document chiffré : l'antivirus ne peut pas voir ce qu'il contient".into());
        }
    } else if contains(&data[..data.len().min(1024)], b"%PDF-") {
        if [&b"/JavaScript"[..], b"/JS ", b"/JS("].iter().any(|k| contains(data, k)) {
            out.push("PDF contenant du JavaScript".into());
        }
        if contains(data, b"/Launch") {
            out.push("PDF qui demande à lancer un programme".into());
        }
    }
    out
}

#[derive(Clone, Copy)]
struct Real {
    name: &'static str,
    extensions: &'static [&'static str],
    program: bool,
    image: bool,
}

const OLE: &[u8] = &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

/// Type d'après les premiers octets, quand ils sont sans ambiguïté.
fn real_type(d: &[u8]) -> Option<Real> {
    let real = |name, extensions, program, image| Some(Real { name, extensions, program, image });
    match d {
        // « MZ » seul peut commencer un texte : l'en-tête PE le confirme.
        [b'M', b'Z', ..] if pe(d) => real("un programme Windows", &[], true, false),
        [0x7f, b'E', b'L', b'F', ..] => real("un programme Linux", &[], true, false),
        [0xcf, 0xfa, 0xed, 0xfe, ..] | [0xca, 0xfe, 0xba, 0xbe, ..] => real("un programme", &[], true, false),
        [b'#', b'!', b'/', ..] => real("un script", &[], true, false),
        [0x4c, 0, 0, 0, 0x01, 0x14, 0x02, 0, ..] => real("un raccourci Windows", &[], true, false),
        [b'%', b'P', b'D', b'F', b'-', ..] => real("un PDF", &["pdf", "ai"], false, false),
        [0x89, b'P', b'N', b'G', ..] => real("une image", &["png"], false, true),
        [0xff, 0xd8, 0xff, ..] => real("une image", &["jpg", "jpeg", "jfif"], false, true),
        [b'G', b'I', b'F', b'8', ..] => real("une image", &["gif"], false, true),
        [b'P', b'K', 3, 4, ..] => real("une archive ZIP", &["zip", "docx", "xlsx", "pptx", "docm", "xlsm", "pptm", "odt", "ods", "odp", "epub", "jar", "apk"], false, false),
        [b'R', b'a', b'r', b'!', ..] => real("une archive RAR", &["rar", "cbr"], false, false),
        [b'7', b'z', 0xbc, 0xaf, ..] => real("une archive 7z", &["7z"], false, false),
        // Un .docx protégé par mot de passe est un conteneur OLE.
        _ if d.starts_with(OLE) => real("un document Office ancien", &["doc", "xls", "ppt", "msg", "msi", "docx", "xlsx", "pptx"], false, false),
        _ => None,
    }
}

fn pe(d: &[u8]) -> bool {
    let at = le32(d, 0x3c).unwrap_or(0) as usize;
    d.get(at..).is_some_and(|h| h.starts_with(b"PE\0\0"))
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|w| w == needle)
}

fn le16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

struct Entry {
    name: String,
    encrypted: bool,
    packed: u64,
    full: u64,
}

/// Sommaire d'un ZIP, lu à la fin du fichier.
fn zip_entries(d: &[u8]) -> Vec<Entry> {
    let read = || -> Option<Vec<Entry>> {
        let from = d.len().saturating_sub(66_000);
        let end = from + d[from..].windows(4).rposition(|w| w == b"PK\x05\x06")?;
        let mut at = le32(d, end + 16)? as usize;
        let mut out = Vec::new();
        while out.len() < 20_000 && d.get(at..)?.starts_with(b"PK\x01\x02") {
            let (name, extra, comment) = (le16(d, at + 28)? as usize, le16(d, at + 30)? as usize, le16(d, at + 32)? as usize);
            out.push(Entry {
                name: String::from_utf8_lossy(d.get(at + 46..at + 46 + name)?).into_owned(),
                encrypted: le16(d, at + 8)? & 1 == 1,
                packed: le32(d, at + 20)?.into(),
                full: le32(d, at + 24)?.into(),
            });
            at += 46 + name + extra + comment;
        }
        Some(out)
    };
    read().unwrap_or_default()
}

fn encrypted_archive(d: &[u8]) -> bool {
    if d.starts_with(b"7z\xbc\xaf\x27\x1c") {
        // Identifiant de la méthode AES-256, présent dans l'en-tête final.
        return contains(&d[d.len().saturating_sub(4096)..], &[0x06, 0xf1, 0x07, 0x01]);
    }
    if d.starts_with(b"Rar!\x1a\x07\x01\x00") {
        return rar5_encrypted(d).unwrap_or(false);
    }
    if d.starts_with(b"Rar!\x1a\x07\x00") {
        // RAR 4 : en-têtes chiffrés, ou premier fichier chiffré.
        let first = 7 + le16(d, 12).unwrap_or(0) as usize;
        return le16(d, 10).is_some_and(|f| f & 0x80 != 0) || (d.get(first + 2) == Some(&0x74) && le16(d, first + 3).is_some_and(|f| f & 4 != 0));
    }
    false
}

fn rar5_encrypted(d: &[u8]) -> Option<bool> {
    let number = |at: &mut usize| -> Option<u64> {
        let mut n = 0u64;
        for shift in (0..63).step_by(7) {
            let b = *d.get(*at)?;
            *at += 1;
            n |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(n);
            }
        }
        None
    };
    let mut block = 8usize;
    for _ in 0..200 {
        let mut at = block.checked_add(4)?;
        let size = number(&mut at)? as usize;
        let next = at.checked_add(size)?;
        let kind = number(&mut at)?;
        let flags = number(&mut at)?;
        let extra = if flags & 1 != 0 { number(&mut at)? as usize } else { 0 };
        let packed = if flags & 2 != 0 { number(&mut at)? as usize } else { 0 };
        match kind {
            4 => return Some(true),
            5 => return Some(false),
            // Les données annexes d'un fichier commencent par taille puis type ; 1 : chiffrement.
            2 if extra > 0 => {
                let mut e = next.checked_sub(extra)?;
                while e < next {
                    let len = number(&mut e)? as usize;
                    let after = e.checked_add(len)?;
                    if number(&mut e)? == 1 {
                        return Some(true);
                    }
                    e = after;
                }
            }
            _ => {}
        }
        block = next.checked_add(packed)?;
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ZIP minimal : seul le sommaire compte ici.
    fn zip(entries: &[(&str, bool, u32)]) -> Vec<u8> {
        let mut out = b"PK\x03\x04".to_vec();
        let start = out.len() as u32;
        for (name, encrypted, full) in entries {
            let mut h = vec![0u8; 46];
            h[..4].copy_from_slice(b"PK\x01\x02");
            h[8] = u8::from(*encrypted);
            h[20..24].copy_from_slice(&10u32.to_le_bytes());
            h[24..28].copy_from_slice(&full.to_le_bytes());
            h[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend(h);
            out.extend(name.as_bytes());
        }
        let mut end = vec![0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[16..20].copy_from_slice(&start.to_le_bytes());
        out.extend(end);
        out
    }

    fn windows_program() -> Vec<u8> {
        let mut d = vec![0u8; 0x80];
        d[..2].copy_from_slice(b"MZ");
        d[0x3c] = 0x40;
        d[0x40..0x44].copy_from_slice(b"PE\0\0");
        d
    }

    #[test]
    fn traps_are_named() {
        let first = |name: &str, d: &[u8]| inspect(name, d).first().cloned().unwrap_or_default();
        assert!(first("facture.pdf.exe", &windows_program()).starts_with("Double extension"));
        assert!(first("photo.jpg", &windows_program()).contains("programme Windows"));
        assert!(first("photo.jpg", b"#!/bin/sh\nrm").contains("script"));
        assert!(first("facture.pdf", &zip(&[("a.txt", false, 1)])).contains("archive ZIP"));
        assert!(first("a.zip", &zip(&[("a.txt", true, 1)])).contains("chiffrée"));
        assert!(first("a.zip", &zip(&[("dossier/a.js", false, 1)])).contains("contient un programme"));
        assert!(first("a.zip", &zip(&[("a", false, u32::MAX)])).contains("anormalement"));
        assert!(first("a.docx", &zip(&[("word/vbaProject.bin", false, 1)])).contains("macros"));
        assert!(first("a.pdf", b"%PDF-1.4 <</OpenAction <</S/JavaScript/JS(x)>>>>").contains("JavaScript"));
        assert!(first("a.iso", b"").contains("disque"));
    }

    #[test]
    fn ordinary_files_raise_nothing() {
        for (name, d) in [
            ("a.pdf", &b"%PDF-1.7 texte"[..]), ("a.jpg", &[0xff, 0xd8, 0xff, 0xe0]), ("a.png", &[0xff, 0xd8, 0xff, 0xe0]), ("notes.txt", b"MZ bonjour"),
            ("sans-extension", b"abc"), ("a.pdf", b""), ("v1.2.pdf", b"%PDF-1.7"),
        ] {
            assert!(inspect(name, d).is_empty(), "{name} : {:?}", inspect(name, d));
        }
        assert!(inspect("a.docx", &zip(&[("word/document.xml", false, 1)])).is_empty());
        assert!(inspect("a.zip", &zip(&[("photo.jpg", false, 1)])).is_empty());
    }

    #[test]
    fn damaged_archives_do_not_panic() {
        let whole = zip(&[("a.txt", true, 1), ("b.txt", false, 1)]);
        for n in 0..whole.len() {
            inspect("a.zip", &whole[..n]);
        }
        let mut rar = b"Rar!\x1a\x07\x01\x00".to_vec();
        for b in 0..=255u8 {
            rar.push(b);
            inspect("a.rar", &rar);
            inspect("a.rar", &[b"Rar!\x1a\x07\x01\x00", &[b; 40][..]].concat());
            inspect("a.rar", &[b"Rar!\x1a\x07\x00", &[b; 40][..]].concat());
        }
    }

    #[test]
    fn fingerprint() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
