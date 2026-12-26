#[cfg(not(windows))]
fn main() {
    eprintln!("Windows-only application probe");
}
#[cfg(windows)]
mod windows {
    use serde_json::json;
    use std::{ffi::c_void, ptr};
    type H = *mut c_void;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct CursorInfo {
        size: u32,
        flags: u32,
        cursor: H,
        position: Point,
    }
    #[repr(C)]
    struct IconInfo {
        icon: i32,
        xhot: u32,
        yhot: u32,
        mask: H,
        color: H,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(callback: unsafe extern "system" fn(H, isize) -> i32, data: isize) -> i32;
        fn GetWindowTextW(window: H, text: *mut u16, length: i32) -> i32;
        fn GetClassNameW(window: H, text: *mut u16, length: i32) -> i32;
        fn GetWindowRect(window: H, rect: *mut Rect) -> i32;
        fn GetClientRect(window: H, rect: *mut Rect) -> i32;
        fn GetWindowLongW(window: H, index: i32) -> i32;
        fn IsIconic(window: H) -> i32;
        fn GetForegroundWindow() -> H;
        fn GetCursorInfo(info: *mut CursorInfo) -> i32;
        fn GetIconInfo(cursor: H, info: *mut IconInfo) -> i32;
        fn FindWindowW(class: *const u16, title: *const u16) -> H;
        fn ChildWindowFromPointEx(window: H, point: Point, flags: u32) -> H;
        fn ClientToScreen(window: H, point: *mut Point) -> i32;
        fn ScreenToClient(window: H, point: *mut Point) -> i32;
        fn PostMessageW(window: H, message: u32, w: usize, l: isize) -> i32;
        fn SetForegroundWindow(window: H) -> i32;
    }
    unsafe extern "system" fn list_window(window: H, data: isize) -> i32 {
        let mut title = [0u16; 1024];
        let mut class = [0u16; 256];
        let n = unsafe { GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32) };
        if n > 0 {
            let c = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
            let mut rect = Rect::default();
            let mut client = Rect::default();
            unsafe { GetWindowRect(window, &mut rect) };
            unsafe { GetClientRect(window, &mut client) };
            let rows = unsafe { &mut *(data as *mut Vec<serde_json::Value>) };
            rows.push(json!({"hwnd":window as usize,"title":String::from_utf16_lossy(&title[..n as usize]),"class":String::from_utf16_lossy(&class[..c as usize]),"rect":[rect.left,rect.top,rect.right,rect.bottom],"client":[client.left,client.top,client.right,client.bottom],"style":unsafe{GetWindowLongW(window,-16)} as u32,"minimized":unsafe{IsIconic(window)}!=0,"foreground":unsafe{GetForegroundWindow()}==window}));
        }
        1
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> H;
        fn MapViewOfFile(h: H, access: u32, high: u32, low: u32, bytes: usize) -> H;
        fn UnmapViewOfFile(p: H) -> i32;
        fn CloseHandle(h: H) -> i32;
        fn GetLastError() -> u32;
        fn VirtualQuery(p: H, info: *mut u8, len: usize) -> usize;
    }
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(p: H, f: u32) -> i32;
        fn CoCreateInstance(c: *const Guid, o: H, ctx: u32, i: *const Guid, p: *mut H) -> i32;
        fn CoUninitialize();
    }
    unsafe fn method(h: H, n: usize) -> H {
        unsafe { *(*(h as *mut *mut H)).add(n) }
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn text(b: &[u8]) -> String {
        {
            let bytes = &b[..b.iter().position(|&x| x == 0).unwrap_or(b.len())];
            String::from_utf8(bytes.to_vec())
                .unwrap_or_else(|_| bytes.iter().map(|&v| v as char).collect())
        }
    }
    pub fn run() {
        let a: Vec<String> = std::env::args().collect();
        match a.get(1).map(String::as_str) {
            Some("ui") => unsafe {
                let mut rows = Vec::<serde_json::Value>::new();
                EnumWindows(
                    list_window,
                    (&mut rows as *mut Vec<serde_json::Value>) as isize,
                );
                let mut cursor = CursorInfo {
                    size: std::mem::size_of::<CursorInfo>() as u32,
                    flags: 0,
                    cursor: ptr::null_mut(),
                    position: Point::default(),
                };
                let result = GetCursorInfo(&mut cursor);
                let mut icon: IconInfo = std::mem::zeroed();
                let icon_result = if result != 0 && !cursor.cursor.is_null() {
                    GetIconInfo(cursor.cursor, &mut icon)
                } else {
                    0
                };
                println!(
                    "{}",
                    json!({"windows":rows,"cursor_query":result,"cursor_flags":cursor.flags,"cursor_handle":cursor.cursor as usize,"cursor_position":[cursor.position.x,cursor.position.y],"icon_query":icon_result,"last_error":GetLastError()})
                );
            },
            Some("post-click") => unsafe {
                let window = FindWindowW(ptr::null(), wide(&a[2]).as_ptr());
                assert!(!window.is_null(), "Window not found");
                SetForegroundWindow(window);
                let mut screen = Point {
                    x: a[3].parse().unwrap(),
                    y: a[4].parse().unwrap(),
                };
                ClientToScreen(window, &mut screen);
                let mut current = window;
                let mut point = screen;
                for _ in 0..16 {
                    point = screen;
                    ScreenToClient(current, &mut point);
                    let child = ChildWindowFromPointEx(current, point, 7);
                    if child.is_null() || child == current {
                        break;
                    }
                    current = child;
                }
                let l = (point.x as u16 as u32 | ((point.y as u16 as u32) << 16)) as isize;
                assert_ne!(PostMessageW(current, 0x200, 0, l), 0);
                assert_ne!(PostMessageW(current, 0x201, 1, l), 0);
                assert_ne!(PostMessageW(current, 0x202, 0, l), 0);
                println!(
                    "{}",
                    json!({"target":current as usize,"point":[point.x,point.y],"posted":true})
                );
            },
            Some("hold") => {
                let sec = a.get(2).and_then(|s| s.parse::<u64>().ok()).unwrap_or(30);
                println!("holding process {}", std::process::id());
                std::thread::sleep(std::time::Duration::from_secs(sec));
            }
            Some("shortcut") => unsafe {
                let cls = Guid(0x00021401, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
                let iid = Guid(0x000214f9, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
                let persist = Guid(0x0000010b, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
                CoInitializeEx(ptr::null_mut(), 2);
                let mut h = ptr::null_mut();
                let hr = CoCreateInstance(&cls, ptr::null_mut(), 1, &iid, &mut h);
                assert!(hr >= 0, "CoCreateInstance {hr}");
                let set: unsafe extern "system" fn(H, *const u16) -> i32 =
                    std::mem::transmute(method(h, 20));
                assert!(set(h, wide(&a[2]).as_ptr()) >= 0);
                let query: unsafe extern "system" fn(H, *const Guid, *mut H) -> i32 =
                    std::mem::transmute(method(h, 0));
                let mut p = ptr::null_mut();
                assert!(query(h, &persist, &mut p) >= 0);
                let save: unsafe extern "system" fn(H, *const u16, i32) -> i32 =
                    std::mem::transmute(method(p, 6));
                let hr = save(p, wide(&a[3]).as_ptr(), 1);
                assert!(hr >= 0, "Save {hr}");
                println!("shortcut saved");
                CoUninitialize();
            },
            Some("mahm") => unsafe {
                let h = OpenFileMappingW(4, 0, wide("MAHMSharedMemory").as_ptr());
                if h.is_null() {
                    println!("{}", json!({"status":"UNAVAILABLE","win32":GetLastError()}));
                    return;
                }
                let p = MapViewOfFile(h, 4, 0, 0, 0);
                if p.is_null() {
                    println!("{}", json!({"status":"FAIL","win32":GetLastError()}));
                    CloseHandle(h);
                    return;
                }
                let mut info = [0u64; 6];
                let n = VirtualQuery(p, info.as_mut_ptr().cast(), 48);
                let len = if n != 0 { info[3] as usize } else { 0 };
                if len < 32 {
                    println!("{}", json!({"status":"INVALID_DATA"}));
                    return;
                }
                let bytes = std::slice::from_raw_parts(p.cast::<u8>(), len);
                let u = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
                let signature = u(0);
                let header = u(8) as usize;
                let count = u(12) as usize;
                let size = u(16) as usize;
                let mut entries = vec![];
                if signature == 0x4d41484d
                    && size >= 1324
                    && header
                        .checked_add(count.saturating_mul(size))
                        .is_some_and(|end| end <= len)
                    && count < 4096
                {
                    for i in 0..count {
                        let b = &bytes[header + i * size..header + (i + 1) * size];
                        let data = f32::from_le_bytes(b[1300..1304].try_into().unwrap());
                        entries.push(json!({"name":text(&b[..260]),"units":text(&b[260..520]),"value":if data.is_finite()&&data!=f32::MAX{Some(data)}else{None},"gpu":u32::from_le_bytes(b[1316..1320].try_into().unwrap()),"source_id":u32::from_le_bytes(b[1320..1324].try_into().unwrap())}));
                    }
                }
                println!(
                    "{}",
                    json!({"status":if entries.is_empty(){"NO_READINGS"}else{"READINGS"},"signature":signature,"version":u(4),"poll_time":u(20),"entries":entries})
                );
                UnmapViewOfFile(p);
                CloseHandle(h);
            },
            _ => eprintln!(
                "application_probe hold SECONDS | shortcut WINDOWS_TARGET WINDOWS_LNK | mahm"
            ),
        }
    }
}
#[cfg(windows)]
fn main() {
    windows::run();
}
