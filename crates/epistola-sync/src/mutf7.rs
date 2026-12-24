//! UTF-7 modifié des noms de boîtes IMAP (RFC 3501, §5.1.3).

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";

pub fn decode(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let Some(end) = rest.find('-') else {
            out.push('&');
            break;
        };
        let run = &rest[..end];
        rest = &rest[end + 1..];
        if run.is_empty() {
            out.push('&');
            continue;
        }
        let (mut bits, mut n, mut units) = (0u32, 0, Vec::new());
        for b in run.bytes() {
            let Some(v) = B64.iter().position(|c| *c == b) else { continue };
            bits = (bits << 6) | v as u32;
            n += 6;
            if n >= 16 {
                n -= 16;
                units.push((bits >> n) as u16);
                bits &= (1 << n) - 1;
            }
        }
        out.push_str(&String::from_utf16_lossy(&units));
    }
    out.push_str(rest);
    out
}

pub fn encode(s: &str) -> String {
    let mut out = String::new();
    let mut run: Vec<u16> = Vec::new();
    let flush = |run: &mut Vec<u16>, out: &mut String| {
        if run.is_empty() {
            return;
        }
        out.push('&');
        let (mut bits, mut n) = (0u32, 0);
        for u in run.drain(..) {
            bits = (bits << 16) | u as u32;
            n += 16;
            while n >= 6 {
                n -= 6;
                out.push(B64[(bits >> n) as usize & 63] as char);
            }
            bits &= (1 << n) - 1;
        }
        if n > 0 {
            out.push(B64[(bits << (6 - n)) as usize & 63] as char);
        }
        out.push('-');
    };
    for c in s.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut run, &mut out);
            out.push(c);
            if c == '&' {
                out.push('-');
            }
        } else {
            run.extend(c.encode_utf16(&mut [0; 2]).iter());
        }
    }
    flush(&mut run, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        assert_eq!(decode("&AMk-l&AOk-ments envoy&AOk-s"), "Éléments envoyés");
        assert_eq!(encode("Éléments envoyés"), "&AMk-l&AOk-ments envoy&AOk-s");
        for s in ["台北 & co", "Été 🎉", "A&B", "plain"] {
            assert_eq!(decode(&encode(s)), s);
        }
        assert_eq!(decode("cassé&"), "cassé&");
    }
}
