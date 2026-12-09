//! Optional custom icon. With `LAUNCHER_ICON=/path/to.ico` set, the Windows exe gets that icon as its
//! file icon (RT_GROUP_ICON/RT_ICON resources written here as a `.res` and handed to the linker, no extra
//! tools or crates) and the window uses it at runtime (`launcher_icon` cfg, `include_bytes!`).
//! Unset: nothing happens and the build is the neutral default.
use std::{env, fs, path::PathBuf};

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn push_res(out: &mut Vec<u8>, rtype: u16, name: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes()); // header size
    out.extend([0xFF, 0xFF]);
    out.extend(rtype.to_le_bytes());
    out.extend([0xFF, 0xFF]);
    out.extend(name.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(0x1030u16.to_le_bytes()); // MOVEABLE | PURE | DISCARDABLE
    out.extend(0x0409u16.to_le_bytes()); // en-US
    out.extend(0u32.to_le_bytes()); // version
    out.extend(0u32.to_le_bytes()); // characteristics
    out.extend(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn ico_to_res(ico: &[u8]) -> Vec<u8> {
    assert!(ico.len() >= 6 && u16le(ico, 0) == 0 && u16le(ico, 2) == 1, "not an .ico file");
    let n = u16le(ico, 4) as usize;
    let mut out = Vec::new();
    // Mandatory empty first resource.
    out.extend([0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    out.extend([0u8; 16]);
    let mut grp = vec![0, 0, 1, 0];
    grp.extend((n as u16).to_le_bytes());
    for i in 0..n {
        let e = 6 + i * 16;
        let size = u32le(ico, e + 8) as usize;
        let off = u32le(ico, e + 12) as usize;
        push_res(&mut out, 3, (i + 1) as u16, &ico[off..off + size]);
        grp.extend(&ico[e..e + 12]);
        grp.extend(((i + 1) as u16).to_le_bytes());
    }
    push_res(&mut out, 14, 1, &grp);
    out
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(launcher_icon)");
    println!("cargo:rerun-if-env-changed=LAUNCHER_ICON");
    println!("cargo:rerun-if-changed=build.rs");
    let Some(path) = env::var_os("LAUNCHER_ICON").filter(|p| !p.is_empty()) else { return };
    let path = fs::canonicalize(&path).expect("LAUNCHER_ICON: file not found");
    println!("cargo:rerun-if-changed={}", path.display());
    let ico = fs::read(&path).expect("LAUNCHER_ICON: unreadable");
    println!("cargo:rustc-cfg=launcher_icon");
    println!("cargo:rustc-env=LAUNCHER_ICON_PATH={}", path.display());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let res = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("launcher-icon.res");
        fs::write(&res, ico_to_res(&ico)).unwrap();
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}
