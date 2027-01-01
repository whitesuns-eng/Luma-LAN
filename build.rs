use std::{fs, path::PathBuf, process::Command};
fn render(n: usize, pixels: &[u8], side: usize, channels: usize) -> Vec<u8> {
    let mut out=Vec::with_capacity(n*n*4);
    for y in 0..n {
        for x in 0..n {
            let (mut value,mut alpha,mut count)=(0u64,0u64,0u64);
            for row in y*side/n..(y+1)*side/n {
                for col in x*side/n..(x+1)*side/n {
                    let offset=(row*side+col)*channels;
                    let a=match pixels[offset+3] {0..=4=>0,245..=255=>255,v=>v as u64};
                    value+=pixels[offset] as u64*a;
                    alpha+=a;
                    count+=1;
                }
            }
            let grey=((value+alpha/2)/alpha.max(1)) as u8;
            out.extend([grey,grey,grey,match ((alpha+count/2)/count) as u8 { 248..=255=>255,v=>v }]);
        }
    }
    assert_eq!(out[3],0,"opaque corner at {n}px");
    assert!(out.chunks_exact(4).any(|p|p[3]==255 && p[0]>220));
    assert!(out.chunks_exact(4).any(|p|p[3]==255 && p[0]<35));
    out
}
fn main() {
    println!("cargo:rerun-if-changed=docs/Pepsa.png");
    let mut reader=png::Decoder::new(std::io::Cursor::new(include_bytes!("docs/Pepsa.png").as_slice())).read_info().unwrap();
    let mut pixels=vec![0;reader.output_buffer_size().unwrap()];
    let info=reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.width,info.height);
    assert_eq!(info.color_type,png::ColorType::Rgba);
    assert_eq!(info.bit_depth,png::BitDepth::Eight);
    let render=|n|render(n,&pixels,info.width as usize,info.color_type.samples());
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
        let stride=n.div_ceil(32)*4;
        for line in pixels.chunks_exact(4*n).rev(){
            let mut mask=vec![0u8;stride];
            for (x,p) in line.chunks_exact(4).enumerate(){
                if p[3]==0 { mask[x/8]|=128>>(x%8); }
            }
            bmp.extend(mask);
        }
        ico.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((bmp.len() as u32).to_le_bytes());
        ico.extend(((6 + 16 * sizes.len() + payload.len()) as u32).to_le_bytes());
        payload.extend(bmp);
    }
    ico.extend(payload);
    fs::write(d.join("pepsa.ico"), ico).unwrap();
    fs::write(d.join("pepsa.rc"), "101 ICON \"pepsa.ico\"\r\n").unwrap();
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
            .args(["/nologo", "/fo", "pepsa.res", "pepsa.rc"])
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg-bins={}", d.join("pepsa.res").display());
    if std::env::var_os("CARGO_FEATURE_ELEVATED").is_some() {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
