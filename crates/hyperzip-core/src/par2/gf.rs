use std::sync::OnceLock;

pub(super) struct GfTables {
    log: Vec<u16>,
    exp: Vec<u16>,
}

pub(super) fn gf_tables() -> &'static GfTables {
    static TABLES: OnceLock<GfTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut log = vec![0u16; 65536];
        let mut exp = vec![0u16; 2 * 65535];
        let mut x: u32 = 1;
        for i in 0..65535usize {
            exp[i] = x as u16;
            exp[i + 65535] = x as u16;
            log[x as usize] = i as u16;
            x <<= 1;
            if x & 0x10000 != 0 {
                x ^= 0x1100B;
            }
        }
        GfTables { log, exp }
    })
}

#[inline]
pub(super) fn gf_mul(a: u16, b: u16, t: &GfTables) -> u16 {
    if a == 0 || b == 0 {
        0
    } else {
        t.exp[t.log[a as usize] as usize + t.log[b as usize] as usize]
    }
}

#[inline]
pub(super) fn gf_inv(a: u16, t: &GfTables) -> u16 {
    if a == 0 {
        0
    } else {
        t.exp[65535 - t.log[a as usize] as usize]
    }
}

/// PAR2 generator constants: `2^n` for `n` not divisible by 3, 5, 17 or 257.
pub(super) fn input_constants(count: usize) -> Vec<u16> {
    let t = gf_tables();
    let mut out = Vec::with_capacity(count);
    let mut n: u64 = 1;
    while out.len() < count {
        if !n.is_multiple_of(3)
            && !n.is_multiple_of(5)
            && !n.is_multiple_of(17)
            && !n.is_multiple_of(257)
        {
            out.push(t.exp[(n % 65535) as usize]);
        }
        n += 1;
    }
    out
}

#[inline]
pub(super) fn gf_factor(constant: u16, exponent: u32, t: &GfTables) -> u16 {
    if exponent == 0 {
        return 1;
    }
    let lc = t.log[constant as usize] as u64;
    t.exp[((lc * exponent as u64) % 65535) as usize]
}

/// `dst ^= src * factor` over GF(2^16) little-endian 16-bit words.
pub(super) fn xor_mul_slice(dst: &mut [u8], src: &[u8], factor: u16, t: &GfTables) {
    if factor == 0 {
        return;
    }
    if factor == 1 {
        for (d, s) in dst.iter_mut().zip(src.iter()) {
            *d ^= *s;
        }
        return;
    }
    let lf = t.log[factor as usize] as usize;
    for (d, s) in dst
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<2>().0.iter())
    {
        let w = u16::from_le_bytes([s[0], s[1]]);
        if w != 0 {
            let prod = t.exp[t.log[w as usize] as usize + lf];
            let cur = u16::from_le_bytes([d[0], d[1]]) ^ prod;
            d[0] = cur as u8;
            d[1] = (cur >> 8) as u8;
        }
    }
}

/// Number of u32 entries in one 4-bit split-table coefficient.
pub(super) const FACTOR_TABLE_U32S: usize = 64;

/// Build four 16-entry nibble tables for `x * factor`:
/// `table[k * 16 + n] = gf_mul(n << (4 * k), factor)`.
pub(super) fn fill_factor_table(factor: u16, t: &GfTables, out: &mut [u32; FACTOR_TABLE_U32S]) {
    for k in 0..4usize {
        for n in 0..16usize {
            let x = ((n << (4 * k)) & 0xFFFF) as u16;
            out[k * 16 + n] = gf_mul(x, factor, t) as u32;
        }
    }
}

pub(super) fn invert_gf_matrix(a: &[Vec<u16>], t: &GfTables) -> Option<Vec<Vec<u16>>> {
    let n = a.len();
    let mut m: Vec<Vec<u16>> = a.to_vec();
    let mut inv: Vec<Vec<u16>> = (0..n)
        .map(|i| {
            let mut row = vec![0u16; n];
            row[i] = 1;
            row
        })
        .collect();
    for col in 0..n {
        let pivot = (col..n).find(|&r| m[r][col] != 0)?;
        if pivot != col {
            m.swap(col, pivot);
            inv.swap(col, pivot);
        }
        let pv_inv = gf_inv(m[col][col], t);
        for cell in &mut m[col][col..n] {
            *cell = gf_mul(*cell, pv_inv, t);
        }
        for cell in &mut inv[col][..n] {
            *cell = gf_mul(*cell, pv_inv, t);
        }
        for r in 0..n {
            if r == col {
                continue;
            }
            let f = m[r][col];
            if f == 0 {
                continue;
            }
            for j in col..n {
                let v = gf_mul(f, m[col][j], t);
                m[r][j] ^= v;
            }
            for j in 0..n {
                let v = gf_mul(f, inv[col][j], t);
                inv[r][j] ^= v;
            }
        }
    }
    Some(inv)
}
