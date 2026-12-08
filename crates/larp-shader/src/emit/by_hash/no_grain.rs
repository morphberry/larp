// The entries of `by_hash::NO_GRAIN`: data only, read by the code there; in use only in a
// translation made inside `by_hash::with_grain_left_out` (the grainless twin of a composite,
// `larp-gpu` `pipeline::Shader::grainless`, drawn while the F10 `film_grain` row leaves the
// grain out). Not part of the translator's identity (`crate::sources`): such a translation's
// cache key takes them (`crate::emit::rules_for`), every other translation's does not.
//
// The title's film grain, in the eight builds of its final composite pixel program (source
// 97148495) that have it: the Noise and MaskedLUTs variants (PS_Composite, NMB and DM without
// them have no grain). Each reads row 0x60 of its constants into s[0:3] (offset s0, s1, strength
// s2, scale s3), samples a noise texture (alpha) at `fract(uv * (1.6, 0.9) * s3 + (s0, s1))`,
// takes `noise - 0.5` (`v_add_f32 v0, -0.5, v0`), weighs it (`v_mul_legacy_f32`) and adds it
// times s2 to each channel (`v_fma_f32 c, s2, n, c`), then `max(c, c / 2)`. The entry makes the
// noise term `v_mov_b32 v0, 0`: the legacy multiply gives 0 whatever the weight, and each channel
// is `c + s2 * 0`, the title's own result with a strength of 0. Keys and offsets read from this
// game build's code (`larp shader-info --disasm`).
{
/// `v_mov_b32 v0, 0`.
const ZERO: &[u32] = &[0x7E00_0280];
&[
    // PS_CompositeNoise, 21da915f3071c7a5.
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x94c, to: 0x950, every_host: true, words: ZERO },
    // PS_CompositeNMBNoise, 5970ee6dbc47ec61.
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x994, to: 0x998, every_host: true, words: ZERO },
    // PS_CompositeNoiseDM, 0d516ef9c316e80e.
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x984, to: 0x988, every_host: true, words: ZERO },
    // PS_CompositeNMBNoiseDM, edc1d860ca8cdb6f.
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x9d4, to: 0x9d8, every_host: true, words: ZERO },
    // PS_CompositeMaskedLUTs, be9c4e3519c1360a.
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x94c, to: 0x950, every_host: true, words: ZERO },
    // PS_CompositeNMBMaskedLUTs, 31d25b75128c30a0.
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x994, to: 0x998, every_host: true, words: ZERO },
    // PS_CompositeDMMaskedLUTs, 7e423c68e6346a24.
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x984, to: 0x988, every_host: true, words: ZERO },
    // PS_CompositeNMBDMMaskedLUTs, 7a5b7c591df68abf.
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x9d4, to: 0x9d8, every_host: true, words: ZERO },
]
}
