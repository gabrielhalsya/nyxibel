// Generates a multi-size Win32 icon resource (RT_ICON + RT_GROUP_ICON id 1) and links it into every binary.
include!("src/brand_math.rs");

use std::{env, fs, path::PathBuf};

const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn push_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn push_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn dib_blob(sz: u32) -> Vec<u8> {
    let rgba = sample_nyxibel_icon_rgba(sz, false, true);
    let mask_row = (((sz + 31) / 32) * 4) as usize;
    let mask_len = mask_row * sz as usize;
    let mut b = Vec::new();
    push_u32(&mut b, 40);
    push_u32(&mut b, sz);
    push_u32(&mut b, sz * 2);
    push_u16(&mut b, 1);
    push_u16(&mut b, 32);
    push_u32(&mut b, 0);
    push_u32(&mut b, sz * sz * 4 + mask_len as u32);
    for _ in 0..4 {
        push_u32(&mut b, 0);
    }
    for y in (0..sz).rev() {
        let s = (y * sz * 4) as usize;
        b.extend_from_slice(&rgba[s..s + (sz * 4) as usize]);
    }
    let mut mask = vec![0u8; mask_len];
    for (row, y) in (0..sz).rev().enumerate() {
        for x in 0..sz {
            if rgba[((y * sz + x) * 4 + 3) as usize] == 0 {
                mask[row * mask_row + (x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
    }
    b.extend_from_slice(&mask);
    b
}

fn push_resource(res: &mut Vec<u8>, rtype: u16, id: u16, flags: u16, data: &[u8]) {
    push_u32(res, data.len() as u32);
    push_u32(res, 32);
    push_u16(res, 0xFFFF);
    push_u16(res, rtype);
    push_u16(res, 0xFFFF);
    push_u16(res, id);
    push_u32(res, 0);
    push_u16(res, flags);
    push_u16(res, 0x0409);
    push_u32(res, 0);
    push_u32(res, 0);
    res.extend_from_slice(data);
    for _ in 0..((4 - data.len() % 4) % 4) {
        res.push(0);
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/brand_math.rs");
    if env::var("CARGO_CFG_TARGET_OS").map(|o| o != "windows").unwrap_or(true) {
        return;
    }

    let mut res = Vec::new();
    res.extend_from_slice(&[0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    res.extend_from_slice(&[0u8; 16]);

    let blobs: Vec<Vec<u8>> = SIZES.iter().map(|&s| dib_blob(s)).collect();
    for (i, blob) in blobs.iter().enumerate() {
        push_resource(&mut res, 3, (i + 1) as u16, 0x1010, blob);
    }

    let mut grp = Vec::new();
    push_u16(&mut grp, 0);
    push_u16(&mut grp, 1);
    push_u16(&mut grp, SIZES.len() as u16);
    for (i, &s) in SIZES.iter().enumerate() {
        let dim = if s == 256 { 0 } else { s as u8 };
        grp.push(dim);
        grp.push(dim);
        grp.push(0);
        grp.push(0);
        push_u16(&mut grp, 1);
        push_u16(&mut grp, 32);
        push_u32(&mut grp, blobs[i].len() as u32);
        push_u16(&mut grp, (i + 1) as u16);
    }
    push_resource(&mut res, 14, 1, 0x1030, &grp);

    let path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("nyxibel.res");
    fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
