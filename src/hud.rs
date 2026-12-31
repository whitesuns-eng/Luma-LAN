use super::*;
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    thread,
};
use windows_sys::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};
type View = Arc<Mutex<Status>>;
#[derive(Default)]
struct Data {
    view: Option<View>,
    peer: u8,
    locked: bool,
    alpha: u8,
    reset: bool,
    pos: Option<(i32, i32)>,
    stop: bool,
    err: bool,
    #[cfg(test)]
    verified: u8,
}
pub struct Hud(Arc<Mutex<Data>>);
impl Drop for Hud {
    fn drop(&mut self) {
        self.0.lock().unwrap().stop = true;
    }
}
impl Hud {
    pub fn start(x: i32, y: i32) -> Self {
        let a = Arc::new(Mutex::new(Data {
            alpha: 204,
            ..Default::default()
        }));
        let b = a.clone();
        thread::spawn(move || unsafe {
            if !window(b.clone(), x, y) {
                b.lock().unwrap().err = true;
            }
        });
        Self(a)
    }
    pub fn update(
        &self,
        v: Option<View>,
        peer: u8,
        opacity: u8,
        locked: bool,
        reset: bool,
    ) -> Result<Option<(i32, i32)>, ()> {
        let mut d = self.0.lock().unwrap();
        if d.err {
            return Err(());
        }
        d.view = v;
        d.peer = peer;
        d.alpha = ((opacity.clamp(5, 100) as u16 * 255 + 50) / 100) as u8;
        d.locked = locked;
        d.reset |= reset;
        Ok(d.pos.take())
    }
}
thread_local! {static LINE:RefCell<(String,u32)>=RefCell::new((String::new(),0));}
const WIDTH: i32 = 224;
const HEIGHT: i32 = 21;
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_NCHITTEST => HTCAPTION as isize,
            WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(h, &mut paint);
                let mem = CreateCompatibleDC(dc);
                let bmp = CreateCompatibleBitmap(dc, WIDTH, HEIGHT);
                let old = SelectObject(mem, bmp);
                let bg = CreateSolidBrush(0x17130f);
                FillRect(
                    mem,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: WIDTH,
                        bottom: HEIGHT,
                    },
                    bg,
                );
                DeleteObject(bg);
                let font = CreateFontW(-14, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 4, 0, w!("Consolas"));
                let oldf = SelectObject(mem, font);
                SetBkMode(mem, TRANSPARENT as i32);
                LINE.with(|s| {
                    let v = s.borrow();
                    let text: Vec<u16> = v.0.encode_utf16().collect();
                    SetTextColor(mem, v.1);
                    TextOutW(mem, 5, 2, text.as_ptr(), text.len() as i32);
                });
                BitBlt(dc, 0, 0, WIDTH, HEIGHT, mem, 0, 0, SRCCOPY);
                SelectObject(mem, oldf);
                DeleteObject(font);
                SelectObject(mem, old);
                DeleteObject(bmp);
                DeleteDC(mem);
                EndPaint(h, &paint);
                0
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}
fn line(d: &Data) -> (String, u32) {
    let Some(view) = &d.view else {
        return ("PING  --  LOSS  --  DC  0".into(), 0xf2eee6);
    };
    let v = view.lock().unwrap();
    let p = v.peers.get(&d.peer).or_else(|| v.peers.values().next());
    let (ms, loss, col) = match p {
        Some(p) if p.gap >= 3 => ("GAP".into(), format!("{}s", p.gap), 0x6a8fff),
        Some(p) if p.ready => (
            format!("{}", p.ms.min(9999)),
            p.loss.map(|l| format!("{:.0}%", l)).unwrap_or("--".into()),
            if p.loss.unwrap_or(0.) > 3. {
                0x68c8ff
            } else {
                0xbdfb95
            },
        ),
        _ => ("--".into(), "--".into(), 0xf2eee6),
    };
    (
        format!("PING{ms:>4}  LOSS{loss:>4}  DC{:>3}", v.drops.min(999)),
        col,
    )
}
unsafe fn window(a: Arc<Mutex<Data>>, x: i32, y: i32) -> bool {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = w!("LumaStats11");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: class,
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_SIZEALL),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let style = WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let h = CreateWindowExW(
            style,
            class,
            w!("Pepsa HUD"),
            WS_POPUP,
            x,
            y,
            WIDTH,
            HEIGHT,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if h.is_null() {
            return false;
        }
        let mut old = (0u8, false);
        let mut pos = (x, y);
        let mut msg: MSG = std::mem::zeroed();
        loop {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let mut d = a.lock().unwrap();
            if d.stop {
                break;
            }
            if old != (d.alpha, d.locked) {
                SetWindowLongW(
                    h,
                    GWL_EXSTYLE,
                    (style | if d.locked { WS_EX_TRANSPARENT } else { 0 }) as i32,
                );
                if SetLayeredWindowAttributes(h, 0, d.alpha, LWA_ALPHA) == 0 {
                    d.err = true;
                    break;
                }
                let mut actual = 0;
                if GetLayeredWindowAttributes(h, null_mut(), &mut actual, null_mut()) == 0
                    || actual != d.alpha
                {
                    d.err = true;
                    break;
                }
                SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
                );
                #[cfg(test)]
                {
                    d.verified = actual;
                }
                old = (d.alpha, d.locked);
            }
            if d.reset || MonitorFromWindow(h, MONITOR_DEFAULTTONULL).is_null() {
                SetWindowPos(h, HWND_TOPMOST, 16, 16, WIDTH, HEIGHT, SWP_NOACTIVATE);
                d.reset = false;
            }
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            if pos != (r.left, r.top) {
                pos = (r.left, r.top);
                d.pos = Some(pos);
            }
            let text = line(&d);
            LINE.with(|s| {
                if *s.borrow() != text {
                    *s.borrow_mut() = text;
                    InvalidateRect(h, null(), 0);
                }
            });
            drop(d);
            MsgWaitForMultipleObjects(0, null(), 0, 50, QS_ALLINPUT);
        }
        DestroyWindow(h);
        true
    }
}

#[test]
#[ignore]
fn native_opacity() {
    let h = Hud::start(12, 12);
    for (opacity, expected) in [(100, 255), (20, 51), (80, 204)] {
        h.update(None, 1, opacity, opacity == 20, false).unwrap();
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(25));
            if h.0.lock().unwrap().verified == expected {
                break;
            }
        }
        assert_eq!(h.0.lock().unwrap().verified, expected);
    }
    assert_eq!(
        unsafe { proc(null_mut(), WM_NCHITTEST, 0, 0) },
        HTCAPTION as isize
    );
    let _ = h.update(None, 1, 80, false, true);
    thread::sleep(Duration::from_millis(180));
    assert_eq!(h.0.lock().unwrap().pos, Some((16, 16)));
}
