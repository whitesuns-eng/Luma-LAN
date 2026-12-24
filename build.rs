use std::{fs, path::PathBuf, process::Command};
fn render(n: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for y in 0..n {
        for x in 0..n {
            let mut rgba = [0usize; 4];
            for j in 0..8 {
                for i in 0..8 {
                    let u = (x as f32 + (i as f32 + 0.5) / 8.) * 32. / n as f32;
                    let v = (y as f32 + (j as f32 + 0.5) / 8.) * 32. / n as f32;
                    if (u - 16.).abs() > 15.7 || (v - 16.).abs() > 15.7 {
                        continue;
                    }
                    let paper = (u >= 5. && u < 10. && v >= 5. && v < 26.)
                        || (u >= 5. && u < 26. && v >= 21. && v < 26.);
                    let z = u + 0.42 * (v - 5.);
                    let stripes =
                        v >= 5. && v < 18. && ((z >= 18. && z < 21.5) || (z >= 24. && z < 27.5));
                    let c = if paper || stripes {
                        [246, 243, 231]
                    } else {
                        [192, 42, 29]
                    };
                    for q in 0..3 {
                        rgba[q] += c[q]
                    }
                    rgba[3] += 1;
                }
            }
            for q in 0..3 {
                out.push((rgba[q] / rgba[3].max(1)) as u8)
            }
            out.push(((rgba[3] * 255 + 32) / 64) as u8);
        }
    }
    out
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_ELEVATED");
    let d = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    fs::write(d.join("mark.rgba"), render(64)).unwrap();
    let sizes = [16usize, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut payload = vec![];
    for n in sizes {
        let mut bmp = vec![];
        for k in [
            40u32,
            n as u32,
            2 * n as u32,
            0x200001,
            0,
            (n * n * 4) as u32,
            0,
            0,
            0,
            0,
        ] {
            bmp.extend(k.to_le_bytes());
        }
        let pixels = render(n);
        for line in pixels.chunks_exact(4 * n).rev() {
            for p in line.chunks_exact(4) {
                bmp.extend([p[2], p[1], p[0], p[3]])
            }
        }
        bmp.resize(bmp.len() + n * n.div_ceil(32) * 4, 0);
        ico.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((bmp.len() as u32).to_le_bytes());
        ico.extend(((6 + 16 * sizes.len() + payload.len()) as u32).to_le_bytes());
        payload.extend(bmp);
    }
    ico.extend(payload);
    fs::write(d.join("luma.ico"), ico).unwrap();
    fs::write(d.join("luma.rc"), "101 ICON \"luma.ico\"\r\n").unwrap();
    let mut paths: Vec<_> = fs::read_dir(
        PathBuf::from(std::env::var_os("ProgramFiles(x86)").unwrap()).join("Windows Kits/10/bin"),
    )
    .unwrap()
    .flatten()
    .map(|p| p.path().join("x64/rc.exe"))
    .filter(|p| p.is_file())
    .collect();
    paths.sort();
    assert!(
        Command::new(paths.last().expect("Windows SDK rc.exe"))
            .current_dir(&d)
            .args(["/nologo", "/fo", "luma.res", "luma.rc"])
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg-bins={}", d.join("luma.res").display());
    if std::env::var_os("CARGO_FEATURE_ELEVATED").is_some() {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
