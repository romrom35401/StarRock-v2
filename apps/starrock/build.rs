//! Two things for the link of StarRock.exe alone.
//!
//! The C runtime linked into it, its static libraries in place of the DLLs,
//! so that it runs on a Windows with nothing installed: the compiler's
//! `vcruntime140.dll` is not part of Windows. The workspace links the DLLs
//! (`-C target-feature=+crt-static` would change that for every program of
//! it), so the libraries are swapped at this link alone.
//!
//! Its icon, drawn here (a star on our pink to cyan, in a rounded square)
//! and handed to the linker as a compiled resource file, which it takes as
//! it is: no resource compiler is needed.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    // The distributed launcher is statically linked. Development/test builds
    // retain the GPU allocator's debug code, which imports the workspace CRT.
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        for dll in ["msvcrt", "msvcrtd", "vcruntime", "vcruntimed", "ucrt", "ucrtd", "libcmtd", "libvcruntimed", "libucrtd"] {
            println!("cargo:rustc-link-arg-bins=/NODEFAULTLIB:{dll}.lib");
        }
        for lib in ["libcmt", "libvcruntime", "libucrt"] {
            println!("cargo:rustc-link-arg-bins=/DEFAULTLIB:{lib}.lib");
        }
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("starrock.res");
    std::fs::write(&out, resources()).expect("the icon's resource file is written");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

/// The sizes the icon is drawn at.
const SIZES: [u32; 7] = [16, 20, 24, 32, 40, 48, 64];

/// The icon `n` pixels square as BGRA rows, top first: four by four samples
/// a pixel.
fn draw(n: u32) -> Vec<u8> {
    let pink = [255.0, 79.0, 163.0];
    let cyan = [92.0, 235.0, 255.0];
    let ink = [17.0, 13.0, 28.0];
    let r = 0.22;
    // The star's points, about the middle, a little low to look centred.
    let star: Vec<(f32, f32)> = (0..10)
        .map(|k| {
            let a = std::f32::consts::PI * (k as f32 / 5.0 - 0.5);
            let d = if k % 2 == 0 { 0.34 } else { 0.145 };
            (0.5 + d * a.cos(), 0.53 + d * a.sin())
        })
        .collect();
    let inside_star = |x: f32, y: f32| {
        let mut inside = false;
        for i in 0..star.len() {
            let (a, b) = (star[i], star[(i + 1) % star.len()]);
            if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1) {
                inside = !inside;
            }
        }
        inside
    };
    let inside_square = |x: f32, y: f32| {
        let qx = ((x - 0.5).abs() - (0.5 - r)).max(0.0);
        let qy = ((y - 0.5).abs() - (0.5 - r)).max(0.0);
        qx * qx + qy * qy <= r * r
    };
    let mut px = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (mut cover, mut rgb) = (0.0f32, [0.0f32; 3]);
            for s in 0..16 {
                let fx = (x as f32 + (s % 4) as f32 / 4.0 + 0.125) / n as f32;
                let fy = (y as f32 + (s / 4) as f32 / 4.0 + 0.125) / n as f32;
                if !inside_square(fx, fy) {
                    continue;
                }
                cover += 1.0 / 16.0;
                let t = ((fx + fy) / 2.0).clamp(0.0, 1.0);
                let c = if inside_star(fx, fy) { ink } else { [0, 1, 2].map(|i| pink[i] + (cyan[i] - pink[i]) * t) };
                for i in 0..3 {
                    rgb[i] += c[i] / 16.0;
                }
            }
            let a = cover.max(1e-6);
            px.extend_from_slice(&[(rgb[2] / a) as u8, (rgb[1] / a) as u8, (rgb[0] / a) as u8, (cover * 255.0).round() as u8]);
        }
    }
    px
}

/// An icon image as Windows keeps it: a bitmap header, the pixels from the
/// bottom row up, and an empty mask (the pixels' alpha is used).
fn icon_image(n: u32) -> Vec<u8> {
    let px = draw(n);
    let mask_row = n.div_ceil(32) * 4;
    let mut out = Vec::new();
    for v in [40u32, n, 2 * n] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    for v in [0u32, n * n * 4 + mask_row * n, 0, 0, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for row in px.chunks_exact((n * 4) as usize).rev() {
        out.extend_from_slice(row);
    }
    out.resize(out.len() + (mask_row * n) as usize, 0);
    out
}

/// One resource of a `.res` file: its type and name by number.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    for v in [0xFFFFu16, kind, 0xFFFF, name] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0x0409u16.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// The `.res` file: its empty first entry, an image of each size, and the
/// group that lists them (name 1, the program's icon).
fn resources() -> Vec<u8> {
    // The empty first entry: no data, a header of 32 bytes, type and name 0.
    let mut out = vec![0, 0, 0, 0, 0x20, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0];
    out.resize(32, 0);
    let mut group = Vec::new();
    for v in [0u16, 1, SIZES.len() as u16] {
        group.extend_from_slice(&v.to_le_bytes());
    }
    for (k, n) in SIZES.into_iter().enumerate() {
        let image = icon_image(n);
        resource(&mut out, 3, k as u16 + 1, 0x1010, &image);
        group.extend_from_slice(&[n as u8, n as u8, 0, 0]);
        group.extend_from_slice(&1u16.to_le_bytes());
        group.extend_from_slice(&32u16.to_le_bytes());
        group.extend_from_slice(&(image.len() as u32).to_le_bytes());
        group.extend_from_slice(&(k as u16 + 1).to_le_bytes());
    }
    resource(&mut out, 14, 1, 0x1030, &group);
    out
}
