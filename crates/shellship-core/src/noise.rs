//! For tests: damaged copies of valid input, the same ones in every run.

/// Call `f` with `n` damaged copies of the samples.
pub fn damaged(samples: &[Vec<u8>], n: usize, mut f: impl FnMut(&[u8])) {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below.max(1) as u64) as usize
    };
    // Lengths and numbers that break careless code, text and separators.
    let odd: [&[u8]; 12] = [&[0xff; 4], &[0; 4], &[0x7f, 0xff, 0xff, 0xff], &[0x80, 0, 0, 0], b"\n", b" ", b"|", b"/", b"'", b"-9223372036854775808", b"99999999999999999999", &[0xc3]];
    for _ in 0..n {
        let mut d = samples[next(samples.len())].clone();
        for _ in 0..=next(4) {
            let at = next(d.len() + 1);
            match next(5) {
                0 => d.truncate(at),
                1 if at < d.len() => d[at] = next(256) as u8,
                2 => {
                    let o = odd[next(odd.len())];
                    let end = (at + o.len()).min(d.len());
                    d.splice(at..end, o.iter().copied());
                }
                3 => {
                    let o = odd[next(odd.len())];
                    d.splice(at..at, o.iter().copied());
                }
                _ => {
                    let end = at + next(d.len() + 1 - at);
                    let part = d[at..end].to_vec();
                    d.splice(at..at, part);
                }
            }
        }
        f(&d);
    }
}
