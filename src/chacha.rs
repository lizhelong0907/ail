//! ChaCha20 (RFC 8439) with an AVX2 8-block-parallel path (x86_64, runtime detected) plus a
//! portable scalar implementation, and Poly1305 (donna64, 44-bit limbs).
//! `available()` is false when AVX2 is missing or `AIL2_NO_CHACHA_AVX2=1`; results are identical
//! either way (pinned by `chacha20_avx2_matches_scalar` in stdlib.rs unit tests).

pub fn available() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        static AVAIL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AVAIL.get_or_init(|| {
            if std::env::var("AIL2_NO_CHACHA_AVX2").is_ok() { return false; }
            is_x86_feature_detected!("avx2")
        })
    }
    #[cfg(not(target_arch = "x86_64"))]
    { false }
}

#[inline(always)]
fn qr(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    x[a] = x[a].wrapping_add(x[b]); x[d] ^= x[a]; x[d] = x[d].rotate_left(16);
    x[c] = x[c].wrapping_add(x[d]); x[b] ^= x[c]; x[b] = x[b].rotate_left(12);
    x[a] = x[a].wrapping_add(x[b]); x[d] ^= x[a]; x[d] = x[d].rotate_left(8);
    x[c] = x[c].wrapping_add(x[d]); x[b] ^= x[c]; x[b] = x[b].rotate_left(7);
}

fn key_words(key: &[u8]) -> Option<[u32; 8]> {
    if key.len() != 32 { return None; }
    let mut k = [0u32; 8];
    for i in 0..8 { k[i] = u32::from_le_bytes([key[i*4], key[i*4+1], key[i*4+2], key[i*4+3]]); }
    Some(k)
}

fn nonce_words(nonce: &[u8]) -> Option<[u32; 3]> {
    if nonce.len() != 12 { return None; }
    let mut n = [0u32; 3];
    for i in 0..3 { n[i] = u32::from_le_bytes([nonce[i*4], nonce[i*4+1], nonce[i*4+2], nonce[i*4+3]]); }
    Some(n)
}

fn scalar_block(k: &[u32; 8], ctr: u32, n: &[u32; 3]) -> [u32; 16] {
    let mut s: [u32; 16] = [
        0x61707865, 0x3320646e, 0x79622d32, 0x6b206574,
        k[0], k[1], k[2], k[3], k[4], k[5], k[6], k[7],
        ctr, n[0], n[1], n[2],
    ];
    let init = s;
    for _ in 0..10 {
        qr(&mut s, 0, 4, 8, 12); qr(&mut s, 1, 5, 9, 13); qr(&mut s, 2, 6, 10, 14); qr(&mut s, 3, 7, 11, 15);
        qr(&mut s, 0, 5, 10, 15); qr(&mut s, 1, 6, 11, 12); qr(&mut s, 2, 7, 8, 13); qr(&mut s, 3, 4, 9, 14);
    }
    for i in 0..16 { s[i] = s[i].wrapping_add(init[i]); }
    s
}

/// One 64-byte ChaCha20 keystream block (counter is the 32-bit block counter).
pub fn chacha20_block(key: &[u8], nonce: &[u8], counter: u32) -> Option<[u8; 64]> {
    let k = key_words(key)?;
    let n = nonce_words(nonce)?;
    let s = scalar_block(&k, counter, &n);
    let mut out = [0u8; 64];
    for i in 0..16 { out[i*4..i*4+4].copy_from_slice(&s[i].to_le_bytes()); }
    Some(out)
}

fn poly1305_finish(key: &[u8; 32], msg: &[u8], mut h0: u64, mut h1: u64, mut h2: u64) -> [u8; 16] {
    let ld = |p: &[u8]| -> u64 {
        u64::from_le_bytes([p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]])
    };
    let t0 = ld(&key[0..8]);
    let t1 = ld(&key[8..16]);
    let r0 = t0 & 0xffc0_ffff_fff;
    let r1 = ((t0 >> 44) | (t1 << 20)) & 0x0000_0fff_ffc0_ffff;
    let r2 = (t1 >> 24) & 0x00ff_ffff_c0f;
    let s1 = r1 * 20;
    let s2 = r2 * 20;
    let mut off = 0usize;
    while off < msg.len() {
        let rem = msg.len() - off;
        let mut blk = [0u8; 16];
        let take = rem.min(16);
        blk[..take].copy_from_slice(&msg[off..off + take]);
        let hibit = if take == 16 { 1u64 << 40 } else { 0 };
        // Poly1305 pads a short final block with a single 1 byte after the message bytes.
        if take < 16 { blk[take] = 1; }
        let m0 = ld(&blk[0..8]);
        let m1 = ld(&blk[8..16]);
        h0 += m0 & 0xffff_ffff_fff;
        h1 += ((m0 >> 44) | (m1 << 20)) & 0xffff_ffff_fff;
        h2 += ((m1 >> 24) & 0x3ff_ffff_ffff) | hibit;
        let d0 = (h0 as u128) * (r0 as u128) + (h1 as u128) * (s2 as u128) + (h2 as u128) * (s1 as u128);
        let mut d1 = (h0 as u128) * (r1 as u128) + (h1 as u128) * (r0 as u128) + (h2 as u128) * (s2 as u128);
        let mut d2 = (h0 as u128) * (r2 as u128) + (h1 as u128) * (r1 as u128) + (h2 as u128) * (r0 as u128);
        let mut c = (d0 >> 44) as u128;
        h0 = (d0 & 0xffff_ffff_fff) as u64;
        d1 += c;
        c = d1 >> 44;
        h1 = (d1 & 0xffff_ffff_fff) as u64;
        d2 += c;
        c = d2 >> 42;
        h2 = (d2 & 0x3ff_ffff_ffff) as u64;
        h0 += (c as u64).wrapping_mul(5);
        c = (h0 >> 44) as u128;
        h0 &= 0xffff_ffff_fff;
        h1 += c as u64;
        off += take;
    }
    // Final carry chain.
    let mut c = h1 >> 44; h1 &= 0xffff_ffff_fff; h2 += c;
    c = h2 >> 42; h2 &= 0x3ff_ffff_ffff; h0 += c.wrapping_mul(5);
    c = h0 >> 44; h0 &= 0xffff_ffff_fff; h1 += c;
    c = h1 >> 44; h1 &= 0xffff_ffff_fff; h2 += c;
    c = h2 >> 42; h2 &= 0x3ff_ffff_ffff; h0 += c.wrapping_mul(5);
    c = h0 >> 44; h0 &= 0xffff_ffff_fff; h1 += c;
    // Compute h + 5 - 2^130 and select if non-negative.
    let mut g0 = h0.wrapping_add(5); let gc = g0 >> 44; g0 &= 0xffff_ffff_fff;
    let mut g1 = h1.wrapping_add(gc); let gc = g1 >> 44; g1 &= 0xffff_ffff_fff;
    let g2 = h2.wrapping_add(gc).wrapping_sub(1u64 << 42);
    let mask = (g2 >> 63).wrapping_sub(1);
    g0 &= mask; g1 &= mask; let g2m = g2 & mask;
    let nmask = !mask;
    h0 = (h0 & nmask) | g0; h1 = (h1 & nmask) | g1; h2 = (h2 & nmask) | g2m;
    // Pack to 128 bits.
    let f0 = h0 | (h1 << 44);
    let f1 = (h1 >> 20) | (h2 << 24);
    // tag = (h + pad) mod 2^128, pad is the second half of the one-time key.
    let pad0 = ld(&key[16..24]);
    let pad1 = ld(&key[24..32]);
    let (f0, carry) = f0.overflowing_add(pad0);
    let f1 = f1.wrapping_add(pad1).wrapping_add(carry as u64);
    let mut out = [0u8; 16];
    out[0..8].copy_from_slice(&f0.to_le_bytes());
    out[8..16].copy_from_slice(&f1.to_le_bytes());
    out
}

fn poly1305_scalar(key: &[u8; 32], msg: &[u8]) -> [u8; 16] {
    poly1305_finish(key, msg, 0, 0, 0)
}

#[cfg(target_arch = "x86_64")]
mod poly_avx2 {
    use super::*;
    use std::arch::x86_64::*;

    const M26: u64 = 0x3ff_ffff;

    #[inline(always)]
    fn limbs26_full(b: &[u8]) -> [u64; 5] {
        let t0 = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        let t1 = u64::from_le_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]);
        [
            t0 & M26,
            (t0 >> 26) & M26,
            ((t0 >> 52) | (t1 << 12)) & M26,
            (t1 >> 14) & M26,
            (t1 >> 40) | (1u64 << 24),
        ]
    }

    fn key_r26(key: &[u8; 32]) -> [u64; 5] {
        let mut k = *key;
        k[3] &= 15; k[7] &= 15; k[11] &= 15; k[15] &= 15;
        k[4] &= 252; k[8] &= 252; k[12] &= 252;
        let t0 = u64::from_le_bytes([k[0], k[1], k[2], k[3], k[4], k[5], k[6], k[7]]);
        let t1 = u64::from_le_bytes([k[8], k[9], k[10], k[11], k[12], k[13], k[14], k[15]]);
        [
            t0 & M26,
            (t0 >> 26) & M26,
            ((t0 >> 52) | (t1 << 12)) & M26,
            (t1 >> 14) & M26,
            (t1 >> 40) & M26,
        ]
    }

    fn mul26(a: &[u64; 5], b: &[u64; 5]) -> [u64; 5] {
        let (r0, r1, r2, r3, r4) = (b[0], b[1], b[2], b[3], b[4]);
        let s1 = r1 * 5; let s2 = r2 * 5; let s3 = r3 * 5; let s4 = r4 * 5;
        let d0 = a[0] as u128 * r0 as u128 + a[1] as u128 * s4 as u128 + a[2] as u128 * s3 as u128 + a[3] as u128 * s2 as u128 + a[4] as u128 * s1 as u128;
        let mut d1 = a[0] as u128 * r1 as u128 + a[1] as u128 * r0 as u128 + a[2] as u128 * s4 as u128 + a[3] as u128 * s3 as u128 + a[4] as u128 * s2 as u128;
        let mut d2 = a[0] as u128 * r2 as u128 + a[1] as u128 * r1 as u128 + a[2] as u128 * r0 as u128 + a[3] as u128 * s4 as u128 + a[4] as u128 * s3 as u128;
        let mut d3 = a[0] as u128 * r3 as u128 + a[1] as u128 * r2 as u128 + a[2] as u128 * r1 as u128 + a[3] as u128 * r0 as u128 + a[4] as u128 * s4 as u128;
        let mut d4 = a[0] as u128 * r4 as u128 + a[1] as u128 * r3 as u128 + a[2] as u128 * r2 as u128 + a[3] as u128 * r1 as u128 + a[4] as u128 * r0 as u128;
        let m = M26 as u128;
        let mut c = d0 >> 26; let mut h0 = (d0 & m) as u64;
        d1 += c; c = d1 >> 26; let mut h1 = (d1 & m) as u64;
        d2 += c; c = d2 >> 26; let mut h2 = (d2 & m) as u64;
        d3 += c; c = d3 >> 26; let mut h3 = (d3 & m) as u64;
        d4 += c; c = d4 >> 26; let mut h4 = (d4 & m) as u64;
        h0 += (c as u64) * 5;
        let mut c2 = h0 >> 26; h0 &= M26; h1 += c2;
        c2 = h1 >> 26; h1 &= M26; h2 += c2;
        c2 = h2 >> 26; h2 &= M26; h3 += c2;
        c2 = h3 >> 26; h3 &= M26; h4 += c2;
        c2 = h4 >> 26; h4 &= M26; h0 += c2 * 5;
        c2 = h0 >> 26; h0 &= M26; h1 += c2;
        [h0, h1, h2, h3, h4]
    }

    #[inline(always)]
    unsafe fn hsum4(v: __m256i) -> u64 {
        let lo = _mm256_castsi256_si128(v);
        let hi = _mm256_extracti128_si256::<1>(v);
        let s = _mm_add_epi64(lo, hi);
        let s = _mm_add_epi64(s, _mm_unpackhi_epi64(s, s));
        _mm_cvtsi128_si64(s) as u64
    }

    macro_rules! m5 {
        ($v:expr) => { _mm256_add_epi64($v, _mm256_slli_epi64::<2>($v)) };
    }
    macro_rules! add5 {
        ($a:expr, $b:expr, $c:expr, $d:expr, $e:expr) => {
            _mm256_add_epi64(_mm256_add_epi64($a, $b), _mm256_add_epi64(_mm256_add_epi64($c, $d), $e))
        };
    }

    #[target_feature(enable = "avx2")]
    unsafe fn inner(key: &[u8; 32], msg: &[u8]) -> [u8; 16] {
        let p1 = key_r26(key);
        let p2 = mul26(&p1, &p1);
        let p3 = mul26(&p2, &p1);
        let p4 = mul26(&p3, &p1);
        let p5 = mul26(&p4, &p1);
        let p6 = mul26(&p5, &p1);
        let p7 = mul26(&p6, &p1);
        let p8 = mul26(&p7, &p1);
        macro_rules! m5 { ($v:expr) => { _mm256_add_epi64($v, _mm256_slli_epi64::<2>($v)) }; }
        macro_rules! add5 {
            ($a:expr, $b:expr, $c:expr, $d:expr, $e:expr) => {
                _mm256_add_epi64(_mm256_add_epi64($a, $b), _mm256_add_epi64(_mm256_add_epi64($c, $d), $e))
            };
        }
        macro_rules! mul { ($a:expr, $b:expr) => { _mm256_mul_epu32($a, $b) }; }
        macro_rules! prod_into {
            ($h0:expr,$h1:expr,$h2:expr,$h3:expr,$h4:expr,
             $r0:expr,$r1:expr,$r2:expr,$r3:expr,$r4:expr,
             $v0:ident,$v1:ident,$v2:ident,$v3:ident,$v4:ident) => {{
                $v0 = _mm256_add_epi64($v0, add5!(mul!($h0, $r0), m5!(mul!($h1, $r4)), m5!(mul!($h2, $r3)), m5!(mul!($h3, $r2)), m5!(mul!($h4, $r1))));
                $v1 = _mm256_add_epi64($v1, add5!(mul!($h0, $r1), mul!($h1, $r0), m5!(mul!($h2, $r4)), m5!(mul!($h3, $r3)), m5!(mul!($h4, $r2))));
                $v2 = _mm256_add_epi64($v2, add5!(mul!($h0, $r2), mul!($h1, $r1), mul!($h2, $r0), m5!(mul!($h3, $r4)), m5!(mul!($h4, $r3))));
                $v3 = _mm256_add_epi64($v3, add5!(mul!($h0, $r3), mul!($h1, $r2), mul!($h2, $r1), mul!($h3, $r0), m5!(mul!($h4, $r4))));
                $v4 = _mm256_add_epi64($v4, add5!(mul!($h0, $r4), mul!($h1, $r3), mul!($h2, $r2), mul!($h3, $r1), mul!($h4, $r0)));
            }};
        }
        macro_rules! reduce_to_h {
            ($v0:expr,$v1:expr,$v2:expr,$v3:expr,$v4:expr,$h:ident) => {{
                let mut d0 = hsum4($v0);
                let mut d1 = hsum4($v1);
                let mut d2 = hsum4($v2);
                let mut d3 = hsum4($v3);
                let mut d4 = hsum4($v4);
                let mut c = d0 >> 26; d0 &= M26;
                d1 += c; c = d1 >> 26; d1 &= M26;
                d2 += c; c = d2 >> 26; d2 &= M26;
                d3 += c; c = d3 >> 26; d3 &= M26;
                d4 += c; c = d4 >> 26; d4 &= M26;
                d0 += c * 5;
                c = d0 >> 26; d0 &= M26; d1 += c;
                c = d1 >> 26; d1 &= M26; d2 += c;
                c = d2 >> 26; d2 &= M26; d3 += c;
                c = d3 >> 26; d3 &= M26; d4 += c;
                c = d4 >> 26; d4 &= M26; d0 += c * 5;
                c = d0 >> 26; d0 &= M26; d1 += c;
                $h = [d0, d1, d2, d3, d4];
            }};
        }
        // r power vectors: lanes 0..3 hold weights high..low for the four blocks in a group.
        let ra0 = _mm256_setr_epi64x(p8[0] as i64, p7[0] as i64, p6[0] as i64, p5[0] as i64);
        let ra1 = _mm256_setr_epi64x(p8[1] as i64, p7[1] as i64, p6[1] as i64, p5[1] as i64);
        let ra2 = _mm256_setr_epi64x(p8[2] as i64, p7[2] as i64, p6[2] as i64, p5[2] as i64);
        let ra3 = _mm256_setr_epi64x(p8[3] as i64, p7[3] as i64, p6[3] as i64, p5[3] as i64);
        let ra4 = _mm256_setr_epi64x(p8[4] as i64, p7[4] as i64, p6[4] as i64, p5[4] as i64);
        let rb0 = _mm256_setr_epi64x(p4[0] as i64, p3[0] as i64, p2[0] as i64, p1[0] as i64);
        let rb1 = _mm256_setr_epi64x(p4[1] as i64, p3[1] as i64, p2[1] as i64, p1[1] as i64);
        let rb2 = _mm256_setr_epi64x(p4[2] as i64, p3[2] as i64, p2[2] as i64, p1[2] as i64);
        let rb3 = _mm256_setr_epi64x(p4[3] as i64, p3[3] as i64, p2[3] as i64, p1[3] as i64);
        let rb4 = _mm256_setr_epi64x(p4[4] as i64, p3[4] as i64, p2[4] as i64, p1[4] as i64);
        let r0v = rb0; let r1v = rb1; let r2v = rb2; let r3v = rb3; let r4v = rb4;
        let rz = _mm256_setzero_si256();
        let mut h = [0u64; 5];
        let mut off = 0usize;
        while off + 128 <= msg.len() {
            let m1 = limbs26_full(&msg[off..off + 16]);
            let m2 = limbs26_full(&msg[off + 16..off + 32]);
            let m3 = limbs26_full(&msg[off + 32..off + 48]);
            let m4 = limbs26_full(&msg[off + 48..off + 64]);
            let m5 = limbs26_full(&msg[off + 64..off + 80]);
            let m6 = limbs26_full(&msg[off + 80..off + 96]);
            let m7 = limbs26_full(&msg[off + 96..off + 112]);
            let m8 = limbs26_full(&msg[off + 112..off + 128]);
            let ha0 = _mm256_setr_epi64x((h[0] + m1[0]) as i64, m2[0] as i64, m3[0] as i64, m4[0] as i64);
            let ha1 = _mm256_setr_epi64x((h[1] + m1[1]) as i64, m2[1] as i64, m3[1] as i64, m4[1] as i64);
            let ha2 = _mm256_setr_epi64x((h[2] + m1[2]) as i64, m2[2] as i64, m3[2] as i64, m4[2] as i64);
            let ha3 = _mm256_setr_epi64x((h[3] + m1[3]) as i64, m2[3] as i64, m3[3] as i64, m4[3] as i64);
            let ha4 = _mm256_setr_epi64x((h[4] + m1[4]) as i64, m2[4] as i64, m3[4] as i64, m4[4] as i64);
            let hb0 = _mm256_setr_epi64x(m5[0] as i64, m6[0] as i64, m7[0] as i64, m8[0] as i64);
            let hb1 = _mm256_setr_epi64x(m5[1] as i64, m6[1] as i64, m7[1] as i64, m8[1] as i64);
            let hb2 = _mm256_setr_epi64x(m5[2] as i64, m6[2] as i64, m7[2] as i64, m8[2] as i64);
            let hb3 = _mm256_setr_epi64x(m5[3] as i64, m6[3] as i64, m7[3] as i64, m8[3] as i64);
            let hb4 = _mm256_setr_epi64x(m5[4] as i64, m6[4] as i64, m7[4] as i64, m8[4] as i64);
            let mut v0 = rz; let mut v1 = rz; let mut v2 = rz; let mut v3 = rz; let mut v4 = rz;
            prod_into!(ha0, ha1, ha2, ha3, ha4, ra0, ra1, ra2, ra3, ra4, v0, v1, v2, v3, v4);
            prod_into!(hb0, hb1, hb2, hb3, hb4, rb0, rb1, rb2, rb3, rb4, v0, v1, v2, v3, v4);
            reduce_to_h!(v0, v1, v2, v3, v4, h);
            off += 128;
        }
        while off + 64 <= msg.len() {
            let m1 = limbs26_full(&msg[off..off + 16]);
            let m2 = limbs26_full(&msg[off + 16..off + 32]);
            let m3 = limbs26_full(&msg[off + 32..off + 48]);
            let m4 = limbs26_full(&msg[off + 48..off + 64]);
            let h0v = _mm256_setr_epi64x((h[0] + m1[0]) as i64, m2[0] as i64, m3[0] as i64, m4[0] as i64);
            let h1v = _mm256_setr_epi64x((h[1] + m1[1]) as i64, m2[1] as i64, m3[1] as i64, m4[1] as i64);
            let h2v = _mm256_setr_epi64x((h[2] + m1[2]) as i64, m2[2] as i64, m3[2] as i64, m4[2] as i64);
            let h3v = _mm256_setr_epi64x((h[3] + m1[3]) as i64, m2[3] as i64, m3[3] as i64, m4[3] as i64);
            let h4v = _mm256_setr_epi64x((h[4] + m1[4]) as i64, m2[4] as i64, m3[4] as i64, m4[4] as i64);
            let mut v0 = rz; let mut v1 = rz; let mut v2 = rz; let mut v3 = rz; let mut v4 = rz;
            prod_into!(h0v, h1v, h2v, h3v, h4v, r0v, r1v, r2v, r3v, r4v, v0, v1, v2, v3, v4);
            reduce_to_h!(v0, v1, v2, v3, v4, h);
            off += 64;
        }
        // Repack 26-bit limbs into the scalar 44/44/42-bit limbs without a 130-bit intermediate.
        let f0 = h[0] | ((h[1] & 0x3ffff) << 26);
        let f1 = (h[1] >> 18) | (h[2] << 8) | ((h[3] & 0x3ff) << 34);
        let f2 = (h[3] >> 10) | (h[4] << 16);
        poly1305_finish(key, &msg[off..], f0, f1, f2)
    }

    pub(super) fn run(key: &[u8; 32], msg: &[u8]) -> Option<[u8; 16]> {
        if msg.len() < 64 || !available() || !is_x86_feature_detected!("avx2") { return None; }
        Some(unsafe { inner(key, msg) })
    }
}

/// Poly1305 one-time MAC (RFC 8439). Uses a 4-block AVX2 path when available
/// (`AIL2_NO_CHACHA_AVX2=1` forces the scalar donna64 path; outputs are identical).
pub fn poly1305(key: &[u8; 32], msg: &[u8]) -> [u8; 16] {
    #[cfg(target_arch = "x86_64")]
    {
        if let Some(tag) = poly_avx2::run(key, msg) { return tag; }
    }
    poly1305_scalar(key, msg)
}

fn scalar_xor(k: &[u32; 8], n: &[u32; 3], counter: u32, data: &[u8], out: &mut [u8]) {
    for (i, chunk) in data.chunks(64).enumerate() {
        let s = scalar_block(k, counter.wrapping_add(i as u32), n);
        for (j, b) in chunk.iter().enumerate() {
            let w = s[j / 4];
            let kb = ((w >> ((j % 4) * 8)) & 0xff) as u8;
            out[i * 64 + j] = *b ^ kb;
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod avx2 {
    use std::arch::x86_64::*;
    use super::available;

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn xor_blocks8(k: &[u32; 8], n: &[u32; 3], ctr: u32, data: &[u8], out: &mut [u8]) {
        debug_assert!(data.len() == 512 && out.len() == 512);
        let rot16 = _mm256_setr_epi8(
            2, 3, 0, 1, 6, 7, 4, 5, 10, 11, 8, 9, 14, 15, 12, 13,
            2, 3, 0, 1, 6, 7, 4, 5, 10, 11, 8, 9, 14, 15, 12, 13,
        );
        let rot8 = _mm256_setr_epi8(
            3, 0, 1, 2, 7, 4, 5, 6, 11, 8, 9, 10, 15, 12, 13, 14,
            3, 0, 1, 2, 7, 4, 5, 6, 11, 8, 9, 10, 15, 12, 13, 14,
        );
        let mut v = [_mm256_setzero_si256(); 16];
        v[0] = _mm256_set1_epi32(0x61707865u32 as i32);
        v[1] = _mm256_set1_epi32(0x3320646eu32 as i32);
        v[2] = _mm256_set1_epi32(0x79622d32u32 as i32);
        v[3] = _mm256_set1_epi32(0x6b206574u32 as i32);
        for i in 0..8 { v[4 + i] = _mm256_set1_epi32(k[i] as i32); }
        let c: i32 = ctr as i32;
        v[12] = _mm256_setr_epi32(c, c.wrapping_add(1), c.wrapping_add(2), c.wrapping_add(3), c.wrapping_add(4), c.wrapping_add(5), c.wrapping_add(6), c.wrapping_add(7));
        for i in 0..3 { v[13 + i] = _mm256_set1_epi32(n[i] as i32); }
        let init = v;
        macro_rules! qr {
            ($a:expr, $b:expr, $cc:expr, $d:expr) => {{
                let (mut a, mut b, mut c2, mut d) = (v[$a], v[$b], v[$cc], v[$d]);
                a = _mm256_add_epi32(a, b); d = _mm256_xor_si256(d, a); d = _mm256_shuffle_epi8(d, rot16);
                c2 = _mm256_add_epi32(c2, d); b = _mm256_xor_si256(b, c2);
                b = _mm256_or_si256(_mm256_slli_epi32::<12>(b), _mm256_srli_epi32::<20>(b));
                a = _mm256_add_epi32(a, b); d = _mm256_xor_si256(d, a); d = _mm256_shuffle_epi8(d, rot8);
                c2 = _mm256_add_epi32(c2, d); b = _mm256_xor_si256(b, c2);
                b = _mm256_or_si256(_mm256_slli_epi32::<7>(b), _mm256_srli_epi32::<25>(b));
                v[$a] = a; v[$b] = b; v[$cc] = c2; v[$d] = d;
            }};
        }
        for _ in 0..10 {
            qr!(0, 4, 8, 12); qr!(1, 5, 9, 13); qr!(2, 6, 10, 14); qr!(3, 7, 11, 15);
            qr!(0, 5, 10, 15); qr!(1, 6, 11, 12); qr!(2, 7, 8, 13); qr!(3, 4, 9, 14);
        }
        for i in 0..16 { v[i] = _mm256_add_epi32(v[i], init[i]); }
        let mut rows = [[0u32; 8]; 16];
        for i in 0..16 {
            _mm256_storeu_si256(rows[i].as_mut_ptr() as *mut __m256i, v[i]);
        }
        for b in 0..8 {
            for w in 0..16 {
                let wb = rows[w][b].to_le_bytes();
                let base = b * 64 + w * 4;
                out[base] = data[base] ^ wb[0];
                out[base + 1] = data[base + 1] ^ wb[1];
                out[base + 2] = data[base + 2] ^ wb[2];
                out[base + 3] = data[base + 3] ^ wb[3];
            }
        }
    }

    pub(super) fn run(k: &[u32; 8], n: &[u32; 3], counter: u32, data: &[u8], out: &mut [u8]) -> usize {
        if !available() { return 0; }
        let mut off = 0usize;
        while data.len() - off >= 512 {
            if counter.checked_add((off / 64) as u32 + 7).is_none() { break; }
            unsafe { xor_blocks8(k, n, counter.wrapping_add((off / 64) as u32), &data[off..off + 512], &mut out[off..off + 512]); }
            off += 512;
        }
        off
    }
}

/// XOR `data` with the ChaCha20 keystream starting at `counter` (key 32 bytes, nonce 12 bytes).
/// Returns None on bad key/nonce sizes.
pub fn chacha20_xor(key: &[u8], nonce: &[u8], counter: u32, data: &[u8]) -> Option<Vec<u8>> {
    let k = key_words(key)?;
    let n = nonce_words(nonce)?;
    let mut out = vec![0u8; data.len()];
    let mut off = 0usize;
    #[cfg(target_arch = "x86_64")]
    {
        off = avx2::run(&k, &n, counter, data, &mut out);
    }
    if off < data.len() {
        scalar_xor(&k, &n, counter.wrapping_add((off / 64) as u32), &data[off..], &mut out[off..]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

    #[test]
    fn rfc8439_vectors() {
        // RFC 8439 2.3.2 block function
        let key: Vec<u8> = (0..32).map(|i| i as u8).collect();
        let nonce = [0u8, 0, 0, 9, 0, 0, 0, 0x4a, 0, 0, 0, 0];
        let blk = chacha20_block(&key, &nonce, 1).unwrap();
        assert_eq!(hex(&blk), "10f1e7e4d13b5915500fdd1fa32071c4c7d1f4c733c068030422aa9ac3d46c4ed2826446079faa0914c2d705d98b02a2b5129cd1de164eb9cbd083e8a2503c4e");
        // RFC 8439 2.4.2 encryption
        let pt = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let n2 = [0u8, 0, 0, 0, 0, 0, 0, 0x4a, 0, 0, 0, 0];
        let ct = chacha20_xor(&key, &n2, 1, pt).unwrap();
        assert_eq!(hex(&ct), "6e2e359a2568f98041ba0728dd0d6981e97e7aec1d4360c20a27afccfd9fae0bf91b65c5524733ab8f593dabcd62b3571639d624e65152ab8f530c359f0861d807ca0dbf500d6a6156a38e088a22b65e52bc514d16ccf806818ce91ab77937365af90bbf74a35be6b40b8eedf2785e42874d");
        assert_eq!(ct.len(), pt.len());
        // RFC 8439 2.5.2 Poly1305
        let pkey: [u8; 32] = [0x85,0xd6,0xbe,0x78,0x57,0x55,0x6d,0x33,0x7f,0x44,0x52,0xfe,0x42,0xd5,0x06,0xa8,0x01,0x03,0x80,0x8a,0xfb,0x0d,0xb2,0xfd,0x4a,0xbf,0xf6,0xaf,0x41,0x49,0xf5,0x1b];
        let msg = b"Cryptographic Forum Research Group";
        assert_eq!(hex(&poly1305(&pkey, msg)), "a8061dc1305136c6c22b8baf0c0127a9");
        // RFC 8439 2.8.2 AEAD (constructed via the same primitives the builtins use)
        let aead_key: Vec<u8> = (0x80..=0x9f).collect();
        let aead_nonce = [0x07u8, 0, 0, 0, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47];
        let aad = [0x50u8, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7];
        let plaintext = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let otk_blk = chacha20_block(&aead_key, &aead_nonce, 0).unwrap();
        let otk: [u8; 32] = otk_blk[..32].try_into().unwrap();
        let ct2 = chacha20_xor(&aead_key, &aead_nonce, 1, plaintext).unwrap();
        assert_eq!(hex(&ct2[..32]), "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d6");
        let mut mac = Vec::new();
        mac.extend_from_slice(&aad);
        while mac.len() % 16 != 0 { mac.push(0); }
        mac.extend_from_slice(&ct2);
        while mac.len() % 16 != 0 { mac.push(0); }
        mac.extend_from_slice(&(aad.len() as u64).to_le_bytes());
        mac.extend_from_slice(&(ct2.len() as u64).to_le_bytes());
        assert_eq!(hex(&poly1305(&otk, &mac)), "1ae10b594f09e26a7e902ecbd0600691");
    }

    #[test]
    fn chacha20_avx2_matches_scalar() {
        // deterministic data + varied lengths crossing the 512-byte AVX2 batch boundary
        let mut data = Vec::with_capacity(20_000);
        let mut seed: u64 = 0xdead_beef_1234_5678;
        for i in 0..20_000u32 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            data.push(((seed >> 33) as u8) ^ (i as u8));
        }
        let key: Vec<u8> = (0..32).map(|i| (i * 7 + 3) as u8).collect();
        let nonce: Vec<u8> = (0..12).map(|i| (i * 11 + 5) as u8).collect();
        let kw = key_words(&key).unwrap();
        let nw = nonce_words(&nonce).unwrap();
        for len in [0usize, 1, 63, 64, 65, 127, 128, 255, 511, 512, 513, 576, 1023, 1024, 1025, 4096, 5000, 20_000] {
            let hw = chacha20_xor(&key, &nonce, 7, &data[..len]).unwrap();
            let mut sw = vec![0u8; len];
            scalar_xor(&kw, &nw, 7, &data[..len], &mut sw);
            assert_eq!(hw, sw, "avx2/scalar mismatch at len {len}");
        }
        // counter wrap boundary: near u32::MAX the AVX2 batch must be skipped safely
        let near = chacha20_xor(&key, &nonce, u32::MAX - 3, &data[..1024]).unwrap();
        let mut near_sw = vec![0u8; 1024];
        scalar_xor(&kw, &nw, u32::MAX - 3, &data[..1024], &mut near_sw);
        assert_eq!(near, near_sw, "counter wrap mismatch");
    }

    #[test]
    fn poly1305_avx2_matches_scalar() {
        let mut data = Vec::with_capacity(9000);
        let mut seed: u64 = 0x1234_5678_9abc_def0;
        for i in 0..9000u32 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            data.push(((seed >> 29) as u8) ^ (i as u8));
        }
        let key: [u8; 32] = core::array::from_fn(|i| ((i * 13 + 7) as u8) | 1);
        for len in [0usize, 1, 15, 16, 17, 31, 32, 63, 64, 65, 79, 80, 127, 128, 129, 191, 192, 255, 256, 511, 512, 513, 1023, 1024, 4096, 5000, 8999] {
            let want = poly1305_scalar(&key, &data[..len]);
            let got = poly1305(&key, &data[..len]);
            assert_eq!(got, want, "poly1305 avx2/scalar mismatch at len {len}");
            #[cfg(target_arch = "x86_64")]
            {
                if len >= 64 {
                    let direct = unsafe { poly_avx2::run(&key, &data[..len]).unwrap() };
                    assert_eq!(direct, want, "poly1305 avx2 direct mismatch at len {len}");
                }
            }
        }
        // RFC 8439 2.5.2 vector through both paths
        let pkey: [u8; 32] = [0x85,0xd6,0xbe,0x78,0x57,0x55,0x6d,0x33,0x7f,0x44,0x52,0xfe,0x42,0xd5,0x06,0xa8,0x01,0x03,0x80,0x8a,0xfb,0x0d,0xb2,0xfd,0x4a,0xbf,0xf6,0xaf,0x41,0x49,0xf5,0x1b];
        let msg = b"Cryptographic Forum Research Group";
        assert_eq!(hex(&poly1305(&pkey, msg)), "a8061dc1305136c6c22b8baf0c0127a9");
    }
}
