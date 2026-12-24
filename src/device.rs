use super::*;
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(h: usize, p: *mut u8, n: u32, f: u32) -> i32;
}
#[link(name = "shell32")]
unsafe extern "system" {
    pub fn IsUserAnAdmin() -> i32;
}
pub fn code() -> String {
    let mut b = [0u8; 24];
    assert_eq!(unsafe { BCryptGenRandom(0, b.as_mut_ptr(), 24, 2) }, 0);
    b.iter().map(|x| format!("{x:02x}")).collect()
}
pub fn adapter(ip: &str) -> Result<std::sync::Arc<wintun::Session>, String> {
    let path = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("wintun.dll");
    let dll = unsafe { wintun::load_from_path(path) }.map_err(|e| e.to_string())?;
    for _attempt in 0..2 {
        let name = format!("Luma-{}", &code()[..6]);
        match wintun::Adapter::create(&dll, &name, "Luma LAN", None) {
            Ok(a) => {
                let session = a.start_session(0x400000).map_err(|e| e.to_string())?;
                let idx = a
                    .get_adapter_index()
                    .map_err(|e| e.to_string())?
                    .to_string();
                let ok =
                    Command::new(std::env::var("SystemRoot").unwrap() + r"\System32\netsh.exe")
                        .creation_flags(0x08000000)
                        .args([
                            "interface",
                            "ipv4",
                            "set",
                            "address",
                            &format!("name={idx}"),
                            "source=static",
                            &format!("address={ip}"),
                            "mask=255.255.255.0",
                            "gateway=none",
                            "store=active",
                        ])
                        .output()
                        .map_err(|e| e.to_string())?;
                if !ok.status.success() {
                    return Err("Windows не назначила IP адаптеру".into());
                }

                return Ok(std::sync::Arc::new(session));
            }
            Err(e) => {
                if _attempt == 1 {
                    return Err(format!("Wintun: {e}"));
                }
            }
        }
    }
    Err("Wintun не создал адаптер за две попытки".into())
}
