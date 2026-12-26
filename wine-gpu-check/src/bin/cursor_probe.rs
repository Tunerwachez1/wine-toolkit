#[cfg(not(windows))]
fn main() {
    eprintln!("Windows-only cursor regression probe");
}
#[cfg(windows)]
mod probe {
    use std::{
        ffi::c_void,
        ptr,
        sync::atomic::{AtomicUsize, Ordering},
    };
    type H = *mut c_void;
    #[repr(C)]
    struct Class {
        style: u32,
        procedure: unsafe extern "system" fn(H, u32, usize, isize) -> isize,
        cls: i32,
        wnd: i32,
        instance: H,
        icon: H,
        cursor: H,
        brush: H,
        menu: *const u16,
        name: *const u16,
    }
    #[repr(C)]
    struct Msg {
        hwnd: H,
        message: u32,
        w: usize,
        l: isize,
        time: u32,
        x: i32,
        y: i32,
        private: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(c: *const Class) -> u16;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: H,
            menu: H,
            instance: H,
            param: H,
        ) -> H;
        fn DefWindowProcW(w: H, m: u32, a: usize, b: isize) -> isize;
        fn GetMessageW(msg: *mut Msg, w: H, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn SetTimer(w: H, id: usize, ms: u32, callback: usize) -> usize;
        fn SetCursor(c: H) -> H;
        fn LoadCursorW(instance: H, name: *const u16) -> H;
        fn SendMessageW(w: H, m: u32, a: usize, b: isize) -> isize;
    }
    static CURSOR: AtomicUsize = AtomicUsize::new(0);
    static PHASE: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn proc(w: H, m: u32, a: usize, b: isize) -> isize {
        match m {
            0x8001 => {
                CURSOR.store(a, Ordering::SeqCst);
                println!("foreign_cursor={a:#x}");
                1
            }
            0x20 => {
                unsafe {
                    if PHASE.load(Ordering::SeqCst) < 2 {
                        SetCursor(ptr::null_mut());
                        if PHASE.swap(1, Ordering::SeqCst) == 0 {
                            SetTimer(w, 2, 200, 0);
                        }
                    } else {
                        SetCursor(CURSOR.load(Ordering::SeqCst) as H);
                    }
                }
                1
            }
            0x113 if a == 2 => {
                PHASE.store(2, Ordering::SeqCst);
                unsafe {
                    SetCursor(CURSOR.load(Ordering::SeqCst) as H);
                }
                0
            }
            0x113 | 0x10 => {
                unsafe {
                    PostQuitMessage(0);
                }
                0
            }
            _ => unsafe { DefWindowProcW(w, m, a, b) },
        }
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    pub fn run() {
        unsafe {
            let args: Vec<String> = std::env::args().collect();
            if args.get(1).map(String::as_str) == Some("child") {
                let parent = args[2].parse::<usize>().unwrap() as H;
                let cursor = LoadCursorW(ptr::null_mut(), 32649usize as *const u16);
                assert!(!cursor.is_null());
                SendMessageW(parent, 0x8001, cursor as usize, 0);
                // Keep the owner alive until the parent finishes its event-loop test.
                std::thread::sleep(std::time::Duration::from_secs(30));
                return;
            }
            let mode = args.get(1).map(String::as_str).unwrap_or("foreign");
            assert!(matches!(mode, "foreign" | "local" | "hidden"));
            let name = wide("Wine cursor regression");
            let c = Class {
                style: 0,
                procedure: proc,
                cls: 0,
                wnd: 0,
                instance: ptr::null_mut(),
                icon: ptr::null_mut(),
                cursor: ptr::null_mut(),
                brush: 6usize as H,
                menu: ptr::null(),
                name: name.as_ptr(),
            };
            assert_ne!(RegisterClassW(&c), 0);
            let w = CreateWindowExW(
                0,
                name.as_ptr(),
                name.as_ptr(),
                0x10cf0000,
                100,
                100,
                500,
                300,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            assert!(!w.is_null());
            SetCursor(ptr::null_mut());
            let mut child = if mode == "foreign" {
                Some(
                    std::process::Command::new(std::env::current_exe().unwrap())
                        .args(["child", &(w as usize).to_string()])
                        .spawn()
                        .unwrap(),
                )
            } else {
                None
            };
            if mode == "local" {
                CURSOR.store(
                    LoadCursorW(ptr::null_mut(), 32649usize as *const u16) as usize,
                    Ordering::SeqCst,
                );
            }
            println!("mode={mode} hwnd={:#x}", w as usize);
            SetTimer(w, 1, 15000, 0);
            let mut msg: Msg = std::mem::zeroed();
            while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(ref mut child) = child {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}
#[cfg(windows)]
fn main() {
    probe::run();
}
