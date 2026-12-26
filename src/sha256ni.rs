//! SHA-256 via x86 SHA-NI extensions (x86_64 only, runtime detected).
//! `sha256` returns `None` when the CPU lacks SHA-NI or `AIL2_NO_SHANI=1` is set; callers fall
//! back to the portable implementation in stdlib.rs. Correctness is pinned against the software
//! path by `sha256ni_matches_software_sha256` in stdlib.rs unit tests.

#[cfg(target_arch = "x86_64")]
mod imp {
    use std::arch::x86_64::*;

    pub fn available() -> bool {
        static AVAIL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AVAIL.get_or_init(|| {
            if std::env::var("AIL2_NO_SHANI").is_ok() { return false; }
            is_x86_feature_detected!("sha")
                && is_x86_feature_detected!("sse2")
                && is_x86_feature_detected!("ssse3")
                && is_x86_feature_detected!("sse4.1")
        })
    }

    const IV: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    const K: [u32; 64] = [
        0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
        0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
        0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
        0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
        0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
        0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
        0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
        0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
    ];

    #[inline(always)]
    unsafe fn kw(k: &[u32; 64], i: usize) -> __m128i {
        _mm_loadu_si128(k.as_ptr().add(i) as *const __m128i)
    }

    /// Process `nblocks` 64-byte blocks at `data` into `state` (big-endian SHA-256 state words).
    /// Register layout (verified against manual rounds): X = lanes [F,E,B,A], Y = lanes [H,G,D,C];
    /// `rnds2(Y, X, [W+K r, W+K r+1])` returns the next X in the same reversed layout and the next
    /// Y is the previous X.
    #[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
    unsafe fn process(state: &mut [u32; 8], data: *const u8, nblocks: usize) {
        let mask = _mm_set_epi64x(0x0c0d0e0f_08090a0b_u64 as i64, 0x04050607_00010203_u64 as i64);
        let s0 = _mm_loadu_si128(state.as_ptr() as *const __m128i);
        let s1 = _mm_loadu_si128(state.as_ptr().add(4) as *const __m128i);
        let abef = _mm_unpacklo_epi64(s0, s1); // [A,B,E,F]
        let cdgh = _mm_unpackhi_epi64(s0, s1); // [C,D,G,H]
        let mut x = _mm_shuffle_epi32::<0x1B>(abef); // [F,E,B,A]
        let mut y = _mm_shuffle_epi32::<0x1B>(cdgh); // [H,G,D,C]
        for b in 0..nblocks {
            let block = data.add(b * 64);
            let xsave = x;
            let ysave = y;
            let mut msgs: [__m128i; 4] = [
                _mm_shuffle_epi8(_mm_loadu_si128(block as *const __m128i), mask),
                _mm_shuffle_epi8(_mm_loadu_si128(block.add(16) as *const __m128i), mask),
                _mm_shuffle_epi8(_mm_loadu_si128(block.add(32) as *const __m128i), mask),
                _mm_shuffle_epi8(_mm_loadu_si128(block.add(48) as *const __m128i), mask),
            ];
            for g in 0..16usize {
                let ci = g & 3;
                let pi = (g + 3) & 3;
                let ni = (g + 1) & 3;
                let cur = msgs[ci];
                let kv = _mm_add_epi32(cur, _mm_loadu_si128(K.as_ptr().add(g * 4) as *const __m128i));
                let nx = _mm_sha256rnds2_epu32(y, x, kv);
                y = x;
                x = nx;
                let kv2 = _mm_shuffle_epi32::<0x0E>(kv);
                let nx2 = _mm_sha256rnds2_epu32(y, x, kv2);
                y = x;
                x = nx2;
                // Message schedule: W[i] = W[i-16] + sigma0(W[i-15]) + W[i-7] + sigma1(W[i-2]).
                // sha256msg1(a, b) adds small sigma0 over a's shifted lanes plus b's lane 0;
                // sha256msg2(a, b) adds small sigma1 over b lanes 2/3 and the freshly computed
                // lanes. Schedule registers stay raw (K is only added to the round key copy).
                if g >= 3 && g <= 14 {
                    let tmp = _mm_alignr_epi8::<4>(cur, msgs[pi]);
                    let want = _mm_add_epi32(msgs[ni], tmp);
                    msgs[ni] = _mm_sha256msg2_epu32(want, cur);
                }
                if g >= 1 && g <= 14 {
                    msgs[pi] = _mm_sha256msg1_epu32(msgs[pi], cur);
                }
            }
            // Reversed layout is elementwise-preserved by add, so no shuffles needed here.
            x = _mm_add_epi32(x, xsave);
            y = _mm_add_epi32(y, ysave);
        }
        let abef = _mm_shuffle_epi32::<0x1B>(x); // [A,B,E,F]
        let cdgh = _mm_shuffle_epi32::<0x1B>(y); // [C,D,G,H]
        let out0 = _mm_unpacklo_epi64(abef, cdgh); // [A,B,C,D]
        let out1 = _mm_unpackhi_epi64(abef, cdgh); // [E,F,G,H]
        _mm_storeu_si128(state.as_mut_ptr() as *mut __m128i, out0);
        _mm_storeu_si128(state.as_mut_ptr().add(4) as *mut __m128i, out1);
    }

    pub fn sha256(data: &[u8]) -> Option<[u8; 32]> {
        if !available() { return None; }
        let mut state = IV;
        let full = data.len() / 64;
        unsafe { process(&mut state, data.as_ptr(), full); }
        // Padding without copying the whole message: at most two tail blocks.
        let rem = data.len() - full * 64;
        let mut tail = [0u8; 128];
        tail[..rem].copy_from_slice(&data[full * 64..]);
        tail[rem] = 0x80;
        let total = if rem < 56 { 64 } else { 128 };
        let bitlen = (data.len() as u64).wrapping_mul(8);
        tail[total - 8..total].copy_from_slice(&bitlen.to_be_bytes());
        unsafe { process(&mut state, tail.as_ptr(), total / 64); }
        let mut out = [0u8; 32];
        for i in 0..8 { out[i * 4..i * 4 + 4].copy_from_slice(&state[i].to_be_bytes()); }
        Some(out)
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod imp {
    pub fn available() -> bool { false }
    pub fn sha256(_data: &[u8]) -> Option<[u8; 32]> { None }
}

pub use imp::{available, sha256};
