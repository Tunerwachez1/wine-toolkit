#[cfg(target_os = "linux")]
mod app {
    use serde_json::json;
    use std::{
        collections::VecDeque,
        ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void},
        io, ptr,
        sync::atomic::{AtomicUsize, Ordering},
    };
    type D = *mut c_void;
    type W = c_ulong;
    #[repr(C)]
    struct ErrorEvent {
        kind: c_int,
        display: D,
        resource: W,
        serial: c_ulong,
        code: u8,
        request: u8,
        minor: u8,
    }
    static VANISHED: AtomicUsize = AtomicUsize::new(0);
    static X_ERROR: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn enumeration_error(_: D, event: *mut ErrorEvent) -> c_int {
        let code = unsafe { (*event).code };
        if code == 3 {
            VANISHED.fetch_add(1, Ordering::Relaxed);
        } else {
            X_ERROR.store(code as usize, Ordering::Relaxed);
        }
        0
    }
    #[link(name = "X11")]
    unsafe extern "C" {
        fn XOpenDisplay(n: *const c_char) -> D;
        fn XCloseDisplay(d: D) -> c_int;
        fn XDefaultRootWindow(d: D) -> W;
        fn XQueryTree(d: D, w: W, r: *mut W, p: *mut W, c: *mut *mut W, n: *mut c_uint) -> c_int;
        fn XFetchName(d: D, w: W, n: *mut *mut c_char) -> c_int;
        fn XFree(p: *mut c_void) -> c_int;
        fn XInternAtom(d: D, n: *const c_char, only: c_int) -> W;
        fn XGetWindowProperty(
            d: D,
            w: W,
            a: W,
            o: c_long,
            l: c_long,
            del: c_int,
            t: W,
            actual: *mut W,
            f: *mut c_int,
            n: *mut c_ulong,
            after: *mut c_ulong,
            data: *mut *mut u8,
        ) -> c_int;
        fn XTranslateCoordinates(
            d: D,
            src: W,
            dst: W,
            x: c_int,
            y: c_int,
            rx: *mut c_int,
            ry: *mut c_int,
            child: *mut W,
        ) -> c_int;
        fn XGetGeometry(
            d: D,
            w: W,
            r: *mut W,
            x: *mut c_int,
            y: *mut c_int,
            width: *mut c_uint,
            height: *mut c_uint,
            border: *mut c_uint,
            depth: *mut c_uint,
        ) -> c_int;
        fn XSetInputFocus(d: D, w: W, revert: c_int, time: c_ulong) -> c_int;
        fn XRaiseWindow(d: D, w: W) -> c_int;
        fn XSync(d: D, discard: c_int) -> c_int;
        fn XSetErrorHandler(
            handler: Option<unsafe extern "C" fn(D, *mut ErrorEvent) -> c_int>,
        ) -> Option<unsafe extern "C" fn(D, *mut ErrorEvent) -> c_int>;
    }
    #[link(name = "Xtst")]
    unsafe extern "C" {
        fn XTestFakeMotionEvent(d: D, screen: c_int, x: c_int, y: c_int, delay: c_ulong) -> c_int;
        fn XTestFakeButtonEvent(d: D, b: c_uint, press: c_int, delay: c_ulong) -> c_int;
    }
    #[repr(C)]
    struct CursorImage {
        x: i16,
        y: i16,
        width: u16,
        height: u16,
        xhot: u16,
        yhot: u16,
        serial: c_ulong,
        pixels: *mut c_ulong,
        atom: c_ulong,
        name: *mut c_char,
    }
    #[link(name = "Xfixes")]
    unsafe extern "C" {
        fn XFixesGetCursorImage(display: D) -> *mut CursorImage;
    }
    fn owned(d: D, w: W, prefix: &str) -> bool {
        unsafe {
            let a = XInternAtom(d, c"_NET_WM_PID".as_ptr(), 1);
            let (mut actual, mut n, mut after) = (0, 0, 0);
            let mut format = 0;
            let mut data = ptr::null_mut();
            if a == 0
                || XGetWindowProperty(
                    d,
                    w,
                    a,
                    0,
                    1,
                    0,
                    0,
                    &mut actual,
                    &mut format,
                    &mut n,
                    &mut after,
                    &mut data,
                ) != 0
            {
                return false;
            }
            let pid = if format == 32 && n > 0 && !data.is_null() {
                *data.cast::<c_ulong>()
            } else {
                0
            };
            if !data.is_null() {
                XFree(data.cast());
            }
            std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|v| {
                v.split(|b| *b == 0)
                    .any(|s| s == format!("WINEPREFIX={prefix}").as_bytes())
            })
        }
    }
    pub fn run() -> io::Result<()> {
        let args: Vec<String> = std::env::args().collect();
        let prefix = std::env::var("SEH_TEST_PREFIX").map_err(io::Error::other)?;
        let canonical = std::path::Path::new(&prefix).canonicalize()?;
        if canonical == std::path::Path::new("/wine") {
            return Err(io::Error::other("Working prefix forbidden"));
        }
        let d = unsafe { XOpenDisplay(ptr::null()) };
        if d.is_null() {
            return Err(io::Error::other("No X11 display"));
        }
        let root = unsafe { XDefaultRootWindow(d) };
        let result = (|| -> io::Result<()> {
            if args.get(1).map(String::as_str) == Some("cursor") {
                let image = unsafe { XFixesGetCursorImage(d) };
                if image.is_null() {
                    return Err(io::Error::other("XFixes cursor query failed"));
                }
                unsafe {
                    let image_ref = &*image;
                    let pixels = std::slice::from_raw_parts(
                        image_ref.pixels,
                        image_ref.width as usize * image_ref.height as usize,
                    );
                    println!(
                        "{}",
                        json!({"width":image_ref.width,"height":image_ref.height,"x":image_ref.x,"y":image_ref.y,"visible_alpha_pixels":pixels.iter().filter(|&&p|(p>>24)&255!=0).count(),"serial":image_ref.serial,"name":if image_ref.name.is_null(){None}else{Some(CStr::from_ptr(image_ref.name).to_string_lossy())}})
                    );
                    XFree(image.cast());
                }
            } else if matches!(args.get(1).map(String::as_str), Some("click" | "move")) {
                let w = c_ulong::from_str_radix(
                    args.get(2)
                        .ok_or_else(|| io::Error::other("Missing window"))?
                        .trim_start_matches("0x"),
                    16,
                )
                .map_err(io::Error::other)?;
                if !owned(d, w, &prefix) {
                    return Err(io::Error::other(
                        "Window does not belong to isolated prefix",
                    ));
                }
                let parse = |i: usize| -> io::Result<c_int> {
                    args.get(i)
                        .ok_or_else(|| io::Error::other("Missing coordinate"))?
                        .parse()
                        .map_err(io::Error::other)
                };
                let (x, y) = (parse(3)?, parse(4)?);
                let (mut rr, mut xx, mut yy, mut width, mut height, mut border, mut depth) =
                    (0, 0, 0, 0, 0, 0, 0);
                unsafe {
                    XGetGeometry(
                        d,
                        w,
                        &mut rr,
                        &mut xx,
                        &mut yy,
                        &mut width,
                        &mut height,
                        &mut border,
                        &mut depth,
                    )
                };
                if x < 0 || y < 0 || x >= width as c_int || y >= height as c_int {
                    return Err(io::Error::other("Coordinate outside window"));
                }
                let (mut rx, mut ry, mut child) = (0, 0, 0);
                unsafe {
                    XTranslateCoordinates(d, w, root, x, y, &mut rx, &mut ry, &mut child);
                    XRaiseWindow(d, w);
                    XSetInputFocus(d, w, 2, 0);
                    // Trigger motion even when consecutive fixtures use the same geometry.
                    if width > 1 {
                        XTestFakeMotionEvent(
                            d,
                            -1,
                            rx + if x + 1 < width as c_int { 1 } else { -1 },
                            ry,
                            0,
                        );
                    }
                    XTestFakeMotionEvent(d, -1, rx, ry, 0);
                    if args[1] == "click" {
                        XTestFakeButtonEvent(d, 1, 1, 0);
                        XTestFakeButtonEvent(d, 1, 0, 0);
                    }
                    XSync(d, 0);
                }
                println!("clicked isolated window 0x{w:x}");
            } else {
                // Windows can disappear between XQueryTree and property queries.
                // Recovery applies only to enumeration, never to input actions.
                let previous = unsafe { XSetErrorHandler(Some(enumeration_error)) };
                let mut queue = VecDeque::from([root]);
                let mut rows = vec![];
                let mut visited = 0;
                while let Some(w) = queue.pop_front() {
                    visited += 1;
                    if visited > 10000 {
                        return Err(io::Error::other("Window tree limit exceeded"));
                    }
                    let (mut r, mut p, mut children, mut n) = (0, 0, ptr::null_mut(), 0);
                    unsafe {
                        if XQueryTree(d, w, &mut r, &mut p, &mut children, &mut n) != 0
                            && !children.is_null()
                        {
                            queue.extend(std::slice::from_raw_parts(children, n as usize));
                            XFree(children.cast());
                        }
                    }
                    if owned(d, w, &prefix) {
                        let mut name = ptr::null_mut();
                        unsafe {
                            if XFetchName(d, w, &mut name) != 0 && !name.is_null() {
                                rows.push(json!({"window":format!("0x{w:x}"),"title":CStr::from_ptr(name).to_string_lossy()}));
                                XFree(name.cast());
                            }
                        }
                    }
                }
                unsafe {
                    XSync(d, 0);
                    XSetErrorHandler(previous);
                }
                if X_ERROR.load(Ordering::Relaxed) != 0 {
                    return Err(io::Error::other(format!(
                        "X11 enumeration error {}",
                        X_ERROR.load(Ordering::Relaxed)
                    )));
                }
                if VANISHED.load(Ordering::Relaxed) != 0 {
                    eprintln!(
                        "Enumeration skipped {} queries for destroyed windows",
                        VANISHED.load(Ordering::Relaxed)
                    );
                }
                println!("{}", json!(rows));
            }
            Ok(())
        })();
        unsafe { XCloseDisplay(d) };
        result
    }
}
fn main() {
    #[cfg(target_os = "linux")]
    if let Err(e) = app::run() {
        eprintln!("research_x11: {e}");
        std::process::exit(1)
    }
    #[cfg(not(target_os = "linux"))]
    eprintln!("Linux X11 research helper only");
}
