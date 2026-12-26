use super::*;
use std::ptr::null_mut;
#[repr(C)]
struct Blob {
    size: u32,
    data: *mut u8,
}
#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        input: *const Blob,
        desc: usize,
        entropy: usize,
        reserved: usize,
        prompt: usize,
        flags: u32,
        out: *mut Blob,
    ) -> i32;
    fn CryptUnprotectData(
        input: *const Blob,
        desc: usize,
        entropy: usize,
        reserved: usize,
        prompt: usize,
        flags: u32,
        out: *mut Blob,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(mem: *mut u8) -> usize;
}
pub fn protect(mut bytes: Vec<u8>, save: bool) -> io::Result<Vec<u8>> {
    let input = Blob {
        size: bytes.len() as u32,
        data: bytes.as_mut_ptr(),
    };
    let mut out = Blob {
        size: 0,
        data: null_mut(),
    };
    let f = if save {
        CryptProtectData
    } else {
        CryptUnprotectData
    };
    unsafe {
        if f(&input, 0, 0, 0, 0, 1, &mut out) == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = std::slice::from_raw_parts(out.data, out.size as usize).to_vec();
        LocalFree(out.data);
        Ok(result)
    }
}
pub fn file() -> io::Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::Error::other("LOCALAPPDATA"))?)
            .join("LumaLAN/profile.dat"),
    )
}

#[cfg(test)]
#[test]
fn dpapi_profile_roundtrip(){
    let data=b"Luma private settings".to_vec();
    let blob=protect(data.clone(),true).unwrap();
    assert_ne!(data,blob);
    assert_eq!(protect(blob,false).unwrap(),data);
}
