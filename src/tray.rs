use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::null;
use windows_sys::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};
const EVENT: u32 = WM_APP + 174;
const ID: usize = 714;
const TAG: *const u16 = w!("LumaLAN.Root.14");
fn icon(size: i32) -> HICON {
    unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            101usize as *const u16,
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        )
    }
}
fn notify(h: HWND, op: u32) -> bool {
    unsafe {
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of_val(&data) as u32;
        data.hWnd = h;
        data.uID = ID as u32;
        data.uCallbackMessage = EVENT;
        data.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
        data.hIcon = icon(GetSystemMetrics(SM_CXSMICON));
        for (a, b) in data.szTip.iter_mut().zip("Pepsa".encode_utf16()) {
            *a = b
        }
        Shell_NotifyIconW(op, &data) != 0
    }
}
fn restore(h: HWND) {
    unsafe {
        ShowWindow(
            h,
            if IsIconic(h) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(h);
    }
}
pub fn existing() -> bool {
    unsafe {
        let mut h = FindWindowW(null(), w!("Pepsa"));
        if h.is_null(){h=FindWindowW(null(),w!("Luma LAN"));}
        if h.is_null() || GetPropW(h, TAG).is_null() {
            return false;
        }
        restore(h);
        true
    }
}
fn popup(h: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            restore(h);
            return;
        }
        AppendMenuW(menu, MF_STRING, 1, w!("Открыть Pepsa"));
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, 2, w!("Выход"));
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        SetForegroundWindow(h);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            h,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(h, WM_NULL, 0, 0);
        match cmd {
            1 => restore(h),
            2 => exit(h),
            _ => {}
        }
    }
}
fn exit(h: HWND) {
    unsafe {
        detach(h);
        ShowWindow(h, SW_SHOWNA);
        PostMessageW(h, WM_CLOSE, 0, 0);
    }
}
fn detach(h: HWND) {
    unsafe {
        RemoveWindowSubclass(h, Some(callback), ID);
        RemovePropW(h, TAG);
        notify(h, NIM_DELETE);
    }
}
unsafe extern "system" fn callback(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    taskbar: usize,
) -> LRESULT {
    unsafe {
        match m {
            WM_CLOSE => {
                if notify(h, NIM_MODIFY) || notify(h, NIM_ADD) {
                    ShowWindow(h, SW_HIDE);
                    return 0;
                }
            }
            EVENT if w == ID => {
                match l as u32 {
                    WM_LBUTTONUP => restore(h),
                    WM_RBUTTONUP | WM_CONTEXTMENU => popup(h),
                    _ => {}
                }
                return 0;
            }
            WM_NCDESTROY => {
                detach(h);
            }
            _ if taskbar != 0 && m == taskbar as u32 => {
                if !notify(h, NIM_ADD) && !notify(h, NIM_MODIFY) {
                    restore(h);
                }
            }
            _ => {}
        }
        DefSubclassProc(h, m, w, l)
    }
}
fn install(h: HWND) -> bool {
    unsafe {
        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let img = icon(GetSystemMetrics(metric));
            if !img.is_null() {
                SendMessageW(h, WM_SETICON, kind as usize, img as isize);
            }
        }
        if SetWindowSubclass(h, Some(callback), ID, taskbar as usize) == 0 {
            return false;
        }
        if !notify(h, NIM_ADD) {
            RemoveWindowSubclass(h, Some(callback), ID);
            return false;
        }
        SetPropW(h, TAG, h);
        true
    }
}
pub fn attach(cc: &eframe::CreationContext<'_>) -> bool {
    if let Ok(handle) = cc.window_handle() {
        if let RawWindowHandle::Win32(w) = handle.as_raw() {
            return install(w.hwnd.get() as HWND);
        }
    }
    false
}

#[test]
#[ignore]
fn tray_lifecycle() {
    unsafe {
        use std::ptr::null_mut;
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Pepsa"),
            WS_POPUP,
            12,
            12,
            32,
            32,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!h.is_null());
        assert!(!icon(16).is_null());
        assert!(!icon(32).is_null());
        assert!(install(h));
        ShowWindow(h, SW_SHOWNA);
        SendMessageW(h, WM_CLOSE, 0, 0);
        assert_ne!(IsWindow(h), 0);
        assert_eq!(IsWindowVisible(h), 0);
        SendMessageW(h, EVENT, ID, WM_LBUTTONUP as isize);
        assert_ne!(IsWindowVisible(h), 0);
        SendMessageW(h, WM_CLOSE, 0, 0);
        assert!(existing());
        assert_ne!(IsWindowVisible(h), 0);
        SendMessageW(h, WM_CLOSE, 0, 0);
        exit(h);
        let mut m: MSG = std::mem::zeroed();
        while PeekMessageW(&mut m, h, WM_CLOSE, WM_CLOSE, PM_REMOVE) != 0 {
            DispatchMessageW(&m);
        }
        assert_eq!(IsWindow(h), 0);
    }
}

pub fn message(text:&str){
    // Use the app's registered tray icon and fixed-size, NUL-terminated buffers.
    unsafe{
        let h=FindWindowW(null(),w!("Pepsa"));
        if h.is_null() || GetPropW(h,TAG).is_null(){return}
        let mut d:NOTIFYICONDATAW=std::mem::zeroed();
        d.cbSize=std::mem::size_of_val(&d) as u32;d.hWnd=h;d.uID=ID as u32;
        d.uFlags=NIF_INFO;d.dwInfoFlags=NIIF_INFO;
        for (a,b) in d.szInfoTitle.iter_mut().zip("Pepsa".encode_utf16()){*a=b;}
        for (a,b) in d.szInfo.iter_mut().zip(text.encode_utf16().take(254)){*a=b;}
        Shell_NotifyIconW(NIM_MODIFY,&d);
    }
}
