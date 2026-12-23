//! A list of texts in the binary format of Apple's property lists, which the
//! Finder keeps tags in.

/// None: it is something else.
pub fn strings(b: &[u8]) -> Option<Vec<String>> {
    let rest = b.strip_prefix(b"bplist00")?;
    let end = rest.len().checked_sub(32)?;
    let trailer = &rest[end..];
    let (offsets, refs) = (trailer[6] as usize, trailer[7] as usize);
    let word = |at: usize| usize::try_from(u64::from_be_bytes(trailer[at..at + 8].try_into().ok()?)).ok();
    let (count, top, table) = (word(8)?, word(16)?, word(24)?);
    let number = |at: usize, size: usize| (1..=8).contains(&size).then(|| b.get(at..at.checked_add(size)?)).flatten().map(|n| n.iter().fold(0usize, |a, x| a << 8 | *x as usize));
    let object = |n: usize| (n < count).then(|| number(table.checked_add(n.checked_mul(offsets)?)?, offsets)).flatten();
    // The kind, the length and where the content begins.
    let head = |at: usize| {
        let h = *b.get(at)?;
        if h & 15 < 15 {
            return Some((h >> 4, (h & 15) as usize, at + 1));
        }
        let size = 1usize << (*b.get(at + 1)? & 15).min(3);
        Some((h >> 4, number(at + 2, size)?, at + 2 + size))
    };
    let (0xA, n, at) = head(object(top)?)? else { return None };
    let text = |i: usize| match head(object(number(at.checked_add(i.checked_mul(refs)?)?, refs)?)?)? {
        (5, n, at) => Some(String::from_utf8_lossy(b.get(at..at.checked_add(n)?)?).into_owned()),
        (6, n, at) => Some(String::from_utf16_lossy(&b.get(at..at.checked_add(n.checked_mul(2)?)?)?.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())),
        _ => None,
    };
    (n <= count).then(|| (0..n).map(text).collect()).flatten()
}

#[must_use]
pub fn from_strings(all: &[String]) -> Vec<u8> {
    let all = &all[..all.len().min(200)];
    let head = |kind: u8, n: usize| match u16::try_from(n) {
        Ok(n) if n < 15 => vec![kind << 4 | n as u8],
        n => [vec![kind << 4 | 15, 0x11], n.unwrap_or(u16::MAX).to_be_bytes().to_vec()].concat(),
    };
    let (mut out, mut places) = (b"bplist00".to_vec(), vec![8usize]);
    out.extend(head(0xA, all.len()));
    out.extend((1..=all.len()).map(|i| i as u8));
    for t in all {
        places.push(out.len());
        let units: Vec<u16> = t.encode_utf16().take(1000).collect();
        out.extend(head(6, units.len()));
        out.extend(units.iter().flat_map(|u| u.to_be_bytes()));
    }
    let table = out.len() as u64;
    out.extend(places.iter().flat_map(|p| (*p as u32).to_be_bytes()));
    out.extend([0, 0, 0, 0, 0, 0, 4, 1]);
    for n in [places.len() as u64, 0, table] {
        out.extend(n.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for all in [vec![], vec!["Red\n6"], vec!["Grün\n2", "a tag with a long name"], vec!["x"; 40]] {
            let all: Vec<String> = all.into_iter().map(String::from).collect();
            assert_eq!(strings(&from_strings(&all)).unwrap(), all);
        }
        // As the Finder writes one: an ASCII text, and numbers of one byte.
        let mut b = b"bplist00\xa1\x01\x55Red\n6\x08\x0a".to_vec();
        b.extend([0, 0, 0, 0, 0, 0, 1, 1]);
        for n in [2u64, 0, 16] {
            b.extend(n.to_be_bytes());
        }
        assert_eq!(strings(&b).unwrap(), ["Red\n6"]);
        for cut in 0..b.len() {
            let _ = strings(&b[cut..]);
            let mut broken = b.clone();
            broken[cut] = 0xff;
            let _ = strings(&broken);
        }
    }
}
