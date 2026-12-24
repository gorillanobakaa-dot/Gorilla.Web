//! Build script of both programs: puts packaging/icons/gorilla-web.ico inside the Windows .exe.
//! The linker takes a compiled resource file (.res), so this writes one; no extra crate is needed.
use std::{env, fs, path::Path};

const ICO: &str = "../../packaging/icons/gorilla-web.ico";

/// One resource: its header (type and name are numbers) and its data, filled up to 4 bytes.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for half in [0xFFFF, kind, 0xFFFF, name, 0, 0, 0x1030, 0x0409, 0, 0, 0, 0] {
        out.extend(u16::to_le_bytes(half));
    }
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// An .ico file is a list of 16-byte entries, then the pictures. Windows wants each picture as a
/// resource, and the list with a picture's number in place of its position.
fn icon_resources(ico: &[u8]) -> Vec<u8> {
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut list = ico[..6].to_vec();
    let mut out = Vec::new();
    resource(&mut out, 0, 0, &[]);
    for id in 1..=count {
        let entry = 6 + 16 * (usize::from(id) - 1);
        let (size, start) = (number(entry + 8), number(entry + 12));
        resource(&mut out, 3, id, &ico[start..start + size]);
        list.extend(&ico[entry..entry + 12]);
        list.extend(id.to_le_bytes());
    }
    resource(&mut out, 14, 1, &list);
    out
}

fn main() {
    println!("cargo:rerun-if-changed={ICO}");
    println!("cargo:rerun-if-changed=../../packaging/exe_icon.rs");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let res = Path::new(&env::var("OUT_DIR").unwrap()).join("icon.res");
    fs::write(&res, icon_resources(&fs::read(ICO).unwrap())).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
}
