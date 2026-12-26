//! AES-NI + PCLMULQDQ accelerated AES-CTR / GHASH / CBC (x86_64 only, runtime detected).
//! All entry points return `None` when the CPU lacks the required features or on other
//! architectures; callers fall back to the portable software implementation in stdlib.rs.
//! Correctness is pinned by `aesni_matches_software_aes_gcm_cbc` in stdlib.rs unit tests.

#[cfg(target_arch = "x86_64")]
mod imp {
    use std::arch::x86_64::*;

    pub fn available() -> bool {
        static AVAIL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AVAIL.get_or_init(|| {
            if std::env::var("AIL2_NO_AESNI").is_ok() { return false; }
            is_x86_feature_detected!("aes")
                && is_x86_feature_detected!("pclmulqdq")
                && is_x86_feature_detected!("sse2")
        })
    }

    #[inline(always)]
    fn bitrev_u64(mut x: u64) -> u64 {
        x = ((x & 0x5555_5555_5555_5555) << 1) | ((x >> 1) & 0x5555_5555_5555_5555);
        x = ((x & 0x3333_3333_3333_3333) << 2) | ((x >> 2) & 0x3333_3333_3333_3333);
        x = ((x & 0x0F0F_0F0F_0F0F_0F0F) << 4) | ((x >> 4) & 0x0F0F_0F0F_0F0F_0F0F);
        x.swap_bytes()
    }

    /// Full 128-bit reversal = the GF(2^128) isomorphism between GHASH's reflected
    /// representation and the little-endian polynomial representation used by CLMUL.
    #[inline(always)]
    fn bitrev128(x: u128) -> u128 {
        let lo = x as u64;
        let hi = (x >> 64) as u64;
        ((bitrev_u64(lo) as u128) << 64) | (bitrev_u64(hi) as u128)
    }

    macro_rules! clmul64 {
        ($a:expr, $b:expr) => {{
            let va = _mm_set_epi64x(0, ($a) as i64);
            let vb = _mm_set_epi64x(0, ($b) as i64);
            let p = _mm_clmulepi64_si128(va, vb, 0x00);
            let mut out = [0u64; 2];
            _mm_storeu_si128(out.as_mut_ptr() as *mut __m128i, p);
            (out[0] as u128) | ((out[1] as u128) << 64)
        }};
    }

    /// Carry-less multiply modulo x^128 + x^7 + x^2 + x + 1 in the `phi` domain
    /// (bit k of the u128 = coefficient of z^k).
    macro_rules! gf_mul_phi {
        ($a:expr, $b:expr) => {{
            let a: u128 = $a;
            let b: u128 = $b;
            let al = a as u64;
            let ah = (a >> 64) as u64;
            let bl = b as u64;
            let bh = (b >> 64) as u64;
            let p00 = clmul64!(al, bl);
            let p11 = clmul64!(ah, bh);
            let p01 = clmul64!(al ^ ah, bl ^ bh) ^ p00 ^ p11;
            let lo = p00 ^ (p01 << 64);
            let hi = p11 ^ (p01 >> 64);
            let q0 = clmul64!(hi as u64, 0x87u64);
            let q1 = clmul64!((hi >> 64) as u64, 0x87u64);
            let res = lo ^ q0 ^ (q1 << 64);
            let over = (q1 >> 64) as u64; // at most 7 bits: degree <= 134 - 128
            res ^ clmul64!(over, 0x87u64)
        }};
    }

    #[target_feature(enable = "aes,pclmulqdq,sse2")]
    unsafe fn load_round_keys(w: &[[u8; 4]], nr: usize) -> Vec<__m128i> {
        let mut rks = Vec::with_capacity(nr + 1);
        for r in 0..=nr {
            let mut b = [0u8; 16];
            for c in 0..4 {
                b[c * 4..c * 4 + 4].copy_from_slice(&w[r * 4 + c]);
            }
            rks.push(_mm_loadu_si128(b.as_ptr() as *const __m128i));
        }
        rks
    }

    macro_rules! aes_enc {
        ($blk_ptr:expr, $rks:expr, $nr:expr) => {{
            let mut s = _mm_loadu_si128($blk_ptr);
            s = _mm_xor_si128(s, $rks[0]);
            let mut r = 1usize;
            while r < $nr {
                s = _mm_aesenc_si128(s, $rks[r]);
                r += 1;
            }
            _mm_aesenclast_si128(s, $rks[$nr])
        }};
    }

    #[target_feature(enable = "aes,pclmulqdq,sse2")]
    unsafe fn ctr_xor_impl(w: &[[u8; 4]], nr: usize, j0: [u8; 16], input: &[u8]) -> Vec<u8> {
        let rks = load_round_keys(w, nr);
        let mut out = vec![0u8; input.len()];
        let mut ctr = u128::from_be_bytes(j0);
        let inc32 = |c: u128| -> u128 {
            let low = (c as u32).wrapping_add(1) as u32;
            (c & !0xFFFF_FFFFu128) | (low as u128)
        };
        let mut i = 0usize;
        let n = input.len();
        let inp = input.as_ptr();
        let outp = out.as_mut_ptr();
        // 4-way interleaved AES-CTR (independent counter blocks → full AES-NI throughput)
        while i + 64 <= n {
            let mut ks = [_mm_setzero_si128(); 4];
            for k in 0..4 {
                ctr = inc32(ctr);
                let cb = ctr.to_be_bytes();
                ks[k] = aes_enc!(cb.as_ptr() as *const __m128i, rks, nr);
            }
            for k in 0..4 {
                let v = _mm_loadu_si128(inp.add(i + k * 16) as *const __m128i);
                _mm_storeu_si128(outp.add(i + k * 16) as *mut __m128i, _mm_xor_si128(v, ks[k]));
            }
            i += 64;
        }
        while i + 16 <= n {
            ctr = inc32(ctr);
            let cb = ctr.to_be_bytes();
            let ks = aes_enc!(cb.as_ptr() as *const __m128i, rks, nr);
            let v = _mm_loadu_si128(inp.add(i) as *const __m128i);
            _mm_storeu_si128(outp.add(i) as *mut __m128i, _mm_xor_si128(v, ks));
            i += 16;
        }
        if i < n {
            ctr = inc32(ctr);
            let cb = ctr.to_be_bytes();
            let ks = aes_enc!(cb.as_ptr() as *const __m128i, rks, nr);
            let mut ksb = [0u8; 16];
            _mm_storeu_si128(ksb.as_mut_ptr() as *mut __m128i, ks);
            for k in 0..(n - i) {
                let b = *inp.add(i + k);
                *outp.add(i + k) = b ^ ksb[k];
            }
        }
        out
    }

    #[target_feature(enable = "aes,pclmulqdq,sse2")]
    unsafe fn ghash_impl(h: u128, aad: &[u8], ct: &[u8]) -> u128 {
        let hphi = bitrev128(h);
        let mut yphi: u128 = 0;
        for data in [aad, ct] {
            for chunk in data.chunks(16) {
                let mut blk = [0u8; 16];
                blk[..chunk.len()].copy_from_slice(chunk);
                let b = u128::from_be_bytes(blk);
                yphi = gf_mul_phi!(yphi ^ bitrev128(b), hphi);
            }
        }
        let mut lenblk = [0u8; 16];
        lenblk[..8].copy_from_slice(&((aad.len() as u64).wrapping_mul(8)).to_be_bytes());
        lenblk[8..].copy_from_slice(&((ct.len() as u64).wrapping_mul(8)).to_be_bytes());
        yphi = gf_mul_phi!(yphi ^ bitrev128(u128::from_be_bytes(lenblk)), hphi);
        bitrev128(yphi)
    }

    #[target_feature(enable = "aes,pclmulqdq,sse2")]
    unsafe fn cbc_encrypt_impl(w: &[[u8; 4]], nr: usize, iv: [u8; 16], pt: &[u8]) -> Vec<u8> {
        let rks = load_round_keys(w, nr);
        let mut out = vec![0u8; pt.len()];
        let mut prev = _mm_loadu_si128(iv.as_ptr() as *const __m128i);
        let mut i = 0usize;
        while i < pt.len() {
            let x = _mm_xor_si128(_mm_loadu_si128(pt.as_ptr().add(i) as *const __m128i), prev);
            let mut buf = [0u8; 16];
            _mm_storeu_si128(buf.as_mut_ptr() as *mut __m128i, x);
            let enc = aes_enc!(buf.as_ptr() as *const __m128i, rks, nr);
            _mm_storeu_si128(out.as_mut_ptr().add(i) as *mut __m128i, enc);
            prev = enc;
            i += 16;
        }
        out
    }

    macro_rules! aes_dec {
        ($blk_ptr:expr, $drks:expr, $nr:expr) => {{
            let mut s = _mm_loadu_si128($blk_ptr);
            s = _mm_xor_si128(s, $drks[0]);
            let mut r = 1usize;
            while r < $nr {
                s = _mm_aesdec_si128(s, $drks[r]);
                r += 1;
            }
            _mm_aesdeclast_si128(s, $drks[$nr])
        }};
    }

    #[target_feature(enable = "aes,pclmulqdq,sse2")]
    unsafe fn cbc_decrypt_impl(w: &[[u8; 4]], nr: usize, iv: [u8; 16], ct: &[u8]) -> Vec<u8> {
        let rks = load_round_keys(w, nr);
        // Equivalent inverse cipher key schedule: first=last rk, middle keys pass through InvMixColumns.
        let mut drks: Vec<__m128i> = Vec::with_capacity(nr + 1);
        drks.push(rks[nr]);
        for r in 1..nr {
            drks.push(_mm_aesimc_si128(rks[nr - r]));
        }
        drks.push(rks[0]);
        let mut out = vec![0u8; ct.len()];
        let mut prev = _mm_loadu_si128(iv.as_ptr() as *const __m128i);
        let mut i = 0usize;
        while i < ct.len() {
            let c = _mm_loadu_si128(ct.as_ptr().add(i) as *const __m128i);
            let mut buf = [0u8; 16];
            _mm_storeu_si128(buf.as_mut_ptr() as *mut __m128i, c);
            let dec = aes_dec!(buf.as_ptr() as *const __m128i, drks, nr);
            let p = _mm_xor_si128(dec, prev);
            _mm_storeu_si128(out.as_mut_ptr().add(i) as *mut __m128i, p);
            prev = c;
            i += 16;
        }
        out
    }

    pub fn ctr_xor(w: &[[u8; 4]], nr: usize, j0: [u8; 16], input: &[u8]) -> Option<Vec<u8>> {
        if !available() { return None; }
        Some(unsafe { ctr_xor_impl(w, nr, j0, input) })
    }

    pub fn ghash(h: u128, aad: &[u8], ct: &[u8]) -> Option<u128> {
        if !available() { return None; }
        Some(unsafe { ghash_impl(h, aad, ct) })
    }

    pub fn cbc_encrypt(w: &[[u8; 4]], nr: usize, iv: [u8; 16], pt: &[u8]) -> Option<Vec<u8>> {
        if !available() || pt.len() % 16 != 0 { return None; }
        Some(unsafe { cbc_encrypt_impl(w, nr, iv, pt) })
    }

    pub fn cbc_decrypt(w: &[[u8; 4]], nr: usize, iv: [u8; 16], ct: &[u8]) -> Option<Vec<u8>> {
        if !available() || ct.len() % 16 != 0 { return None; }
        Some(unsafe { cbc_decrypt_impl(w, nr, iv, ct) })
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod imp {
    pub fn available() -> bool { false }
    pub fn ctr_xor(_w: &[[u8; 4]], _nr: usize, _j0: [u8; 16], _input: &[u8]) -> Option<Vec<u8>> { None }
    pub fn ghash(_h: u128, _aad: &[u8], _ct: &[u8]) -> Option<u128> { None }
    pub fn cbc_encrypt(_w: &[[u8; 4]], _nr: usize, _iv: [u8; 16], _pt: &[u8]) -> Option<Vec<u8>> { None }
    pub fn cbc_decrypt(_w: &[[u8; 4]], _nr: usize, _iv: [u8; 16], _ct: &[u8]) -> Option<Vec<u8>> { None }
}

pub use imp::{available, cbc_decrypt, cbc_encrypt, ctr_xor, ghash};
