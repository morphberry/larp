// The entries of `by_hash::NO_VIGNETTE`: data only, read by the code there; in use only while the
// vignette is left out (`by_hash::vignette_kept`, the F10 `vignette` row, `LARP_VIGNETTE`). Not
// part of the translator's identity (`crate::sources`): each program's cache key takes what
// applies to it (`crate::emit::rules_for`), and only while the vignette is left out.
//
// The title's vignette, in the twelve builds of its final composite pixel program (source
// 97148495: PS_Composite and its NMB, Noise, DM and MaskedLUTs variants) and in
// PS_LateComposite (source f0b98a13). Each entry turns one guard into the path the title itself
// takes when that vignette's strength is 0, so the vignette's factor is 1 and nothing else of the
// picture changes. Keys and offsets read from this game build's code (`larp shader-info
// --disasm`):
//
// - The falloff tint (row 0x260 of the program's constants; strength 0x26c, loaded into s[8:11]):
//   a mask from the screen position (`uv` less a centre at 0x250, turned and scaled by 0x270, its
//   squared length less a radius, `1 - exp(-10 x)`), times the strength; the colour is then drawn
//   toward itself times the tint s8..s10 by the mask, the darkening toward the edges. The guard
//   `s_cmp_eq_u32 s11, 0` becomes `s_cmp_eq_u32 0, 0`: SCC is 1, the branch that reads it skips
//   the tint. The same mask's earlier blend toward another image (its own compare of 0x26c,
//   around 0x41c) is left as it is.
// - The radial term (rows 0x210-0x24c; strength 0x22c): the colour drawn toward the colour at
//   0x220 by a falloff texture sampled at the squared distance from the centre at 0x210. The
//   guard `s_cbranch_scc1 +0x53` after `s_cmp_eq_u32 s<n>, 0` of 0x22c becomes `s_branch +0x53`,
//   the same target.
{
/// `s_cmp_eq_u32 0, 0`.
const ALWAYS: &[u32] = &[0xBF06_8080];
/// `s_branch +0x53`: where `s_cbranch_scc1 +0x53` goes with a strength of 0.
const SKIP: &[u32] = &[0xBF82_0053];
&[
    // PS_Composite, 7c649c422f6208e4 (also replaced by `shaders/replace`; its no-vignette
    // replacement is `no-vignette/7c649c422f6208e4.pixel.dxil`).
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x8f0, to: 0x8f4, every_host: true, words: ALWAYS },
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x1208, to: 0x120c, every_host: true, words: SKIP },
    // PS_CompositeDM, bfd618d6a92d6fbd.
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x900, to: 0x904, every_host: true, words: ALWAYS },
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x1210, to: 0x1214, every_host: true, words: SKIP },
    // PS_CompositeNMB, 6318f669e4f17d65.
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x938, to: 0x93c, every_host: true, words: ALWAYS },
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x1250, to: 0x1254, every_host: true, words: SKIP },
    // PS_CompositeNMBDM, 04162eaed327d750.
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x950, to: 0x954, every_host: true, words: ALWAYS },
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x1268, to: 0x126c, every_host: true, words: SKIP },
    // PS_CompositeNoise, 21da915f3071c7a5 (the compare's SCC is read at 0x97c).
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x93c, to: 0x940, every_host: true, words: ALWAYS },
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x1280, to: 0x1284, every_host: true, words: SKIP },
    // PS_CompositeNoiseDM, 0d516ef9c316e80e.
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x970, to: 0x974, every_host: true, words: ALWAYS },
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x12b8, to: 0x12bc, every_host: true, words: SKIP },
    // PS_CompositeNMBNoise, 5970ee6dbc47ec61.
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x984, to: 0x988, every_host: true, words: ALWAYS },
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x12c8, to: 0x12cc, every_host: true, words: SKIP },
    // PS_CompositeNMBNoiseDM, edc1d860ca8cdb6f (the compare's SCC is read at 0xa04).
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x9c0, to: 0x9c4, every_host: true, words: ALWAYS },
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x1308, to: 0x130c, every_host: true, words: SKIP },
    // PS_CompositeMaskedLUTs, be9c4e3519c1360a.
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x93c, to: 0x940, every_host: true, words: ALWAYS },
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x1858, to: 0x185c, every_host: true, words: SKIP },
    // PS_CompositeDMMaskedLUTs, 7e423c68e6346a24.
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x970, to: 0x974, every_host: true, words: ALWAYS },
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x1890, to: 0x1894, every_host: true, words: SKIP },
    // PS_CompositeNMBMaskedLUTs, 31d25b75128c30a0.
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x984, to: 0x988, every_host: true, words: ALWAYS },
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x18a0, to: 0x18a4, every_host: true, words: SKIP },
    // PS_CompositeNMBDMMaskedLUTs, 7a5b7c591df68abf.
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x9c0, to: 0x9c4, every_host: true, words: ALWAYS },
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x18e0, to: 0x18e4, every_host: true, words: SKIP },
    // PS_LateComposite (source f0b98a13): the radial term only (`s_cmp_eq_u32 s23, 0` at 0x80).
    Code { len: 1920, fnv: 0x4944_f6f2_af4f_0c8e, from: 0x84, to: 0x88, every_host: true, words: SKIP },
]
}
