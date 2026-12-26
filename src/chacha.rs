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

pub fn poly1305(key: &[u8; 32], msg: &[u8]) -> [u8; 16] {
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
    let (mut h0, mut h1, mut h2) = (0u64, 0u64, 0u64);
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
}
