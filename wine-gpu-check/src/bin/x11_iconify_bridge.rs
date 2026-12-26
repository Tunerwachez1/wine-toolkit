#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Linux X11 only");
}
#[cfg(target_os = "linux")]
mod app {
    use std::{
        ffi::{c_char, c_int, c_long, c_ulong, c_void},
        io, ptr,
        sync::atomic::{AtomicU8, Ordering},
    };
    type D = *mut c_void;
    type W = c_ulong;
    #[repr(C)]
    struct Error {
        kind: c_int,
        display: D,
        resource: W,
        serial: W,
        code: u8,
        request: u8,
        minor: u8,
    }
    #[repr(C)]
    struct Attributes {
        x: c_int,
        y: c_int,
        width: c_int,
        height: c_int,
        border: c_int,
        depth: c_int,
        visual: D,
        root: W,
        class: c_int,
        bit_gravity: c_int,
        win_gravity: c_int,
        backing_store: c_int,
        backing_planes: W,
        backing_pixel: W,
        save_under: c_int,
        colormap: W,
        map_installed: c_int,
        map_state: c_int,
        all_masks: c_long,
        our_mask: c_long,
        propagate: c_long,
        override_redirect: c_int,
        screen: D,
    }
    #[repr(C)]
    union Data {
        bytes: [c_char; 20],
        shorts: [i16; 10],
        longs: [c_long; 5],
    }
    #[repr(C)]
    struct ClientMessage {
        kind: c_int,
        serial: W,
        sent: c_int,
        display: D,
        window: W,
        message: W,
        format: c_int,
        data: Data,
    }
    #[repr(C)]
    union Event {
        kind: c_int,
        client: std::mem::ManuallyDrop<ClientMessage>,
        padding: [c_long; 24],
    }
    #[link(name = "X11")]
    unsafe extern "C" {
        fn XOpenDisplay(name: *const c_char) -> D;
        fn XDefaultRootWindow(d: D) -> W;
        fn XInternAtom(d: D, name: *const c_char, only: c_int) -> W;
        fn XGetWindowProperty(
            d: D,
            w: W,
            a: W,
            offset: c_long,
            len: c_long,
            delete: c_int,
            ty: W,
            actual: *mut W,
            format: *mut c_int,
            count: *mut W,
            after: *mut W,
            data: *mut *mut u8,
        ) -> c_int;
        fn XGetWindowAttributes(d: D, w: W, a: *mut Attributes) -> c_int;
        fn XChangeProperty(
            d: D,
            w: W,
            a: W,
            ty: W,
            format: c_int,
            mode: c_int,
            data: *const u8,
            count: c_int,
        ) -> c_int;
        fn XSelectInput(d: D, w: W, mask: c_long) -> c_int;
        fn XNextEvent(d: D, event: *mut Event) -> c_int;
        fn XSync(d: D, discard: c_int) -> c_int;
        fn XFree(data: *mut c_void) -> c_int;
        fn XSetErrorHandler(
            handler: Option<unsafe extern "C" fn(D, *mut Error) -> c_int>,
        ) -> Option<unsafe extern "C" fn(D, *mut Error) -> c_int>;
    }
    static ERROR: AtomicU8 = AtomicU8::new(0);
    unsafe extern "C" fn on_error(_: D, e: *mut Error) -> c_int {
        ERROR.store(unsafe { (*e).code }, Ordering::Relaxed);
        0
    }
    unsafe fn property(d: D, w: W, a: W, ty: W) -> io::Result<Option<(i32, Vec<u8>)>> {
        let (mut actual, mut format, mut count, mut after, mut data) =
            (0, 0, 0, 0, ptr::null_mut());
        let result = unsafe {
            XGetWindowProperty(
                d,
                w,
                a,
                0,
                256,
                0,
                ty,
                &mut actual,
                &mut format,
                &mut count,
                &mut after,
                &mut data,
            )
        };
        if result != 0 {
            return Err(io::Error::other(format!(
                "XGetWindowProperty failed: {result}"
            )));
        }
        if actual == 0 || data.is_null() {
            if !data.is_null() {
                unsafe {
                    XFree(data.cast());
                }
            }
            return Ok(None);
        }
        let size = match format {
            8 => 1,
            16 => 2,
            32 => std::mem::size_of::<W>(),
            _ => 0,
        };
        let bytes = unsafe { std::slice::from_raw_parts(data, count as usize * size) }.to_vec();
        unsafe {
            XFree(data.cast());
        }
        if after != 0 {
            return Err(io::Error::other("Oversized X11 property"));
        }
        Ok(Some((format, bytes)))
    }
    fn word(bytes: &[u8]) -> Option<W> {
        Some(W::from_ne_bytes(
            bytes.get(..std::mem::size_of::<W>())?.try_into().ok()?,
        ))
    }
    pub fn run() -> io::Result<()> {
        unsafe {
            let arg = std::env::args().nth(1);
            if arg.as_deref() == Some("--help") {
                println!(
                    "x11_iconify_bridge [--check]\nTemporary WM_CHANGE_STATE acknowledgement for existing xwayland-satellite sessions.\nNo window activation, polling, DLL changes or keyboard input. Stop after logging into patched satellite."
                );
                return Ok(());
            }
            if arg.is_some() && arg.as_deref() != Some("--check") {
                return Err(io::Error::other("Unknown argument"));
            }
            let d = XOpenDisplay(ptr::null());
            if d.is_null() {
                return Err(io::Error::other("Cannot connect to DISPLAY"));
            }
            XSetErrorHandler(Some(on_error));
            let root = XDefaultRootWindow(d);
            let check = XInternAtom(d, c"_NET_SUPPORTING_WM_CHECK".as_ptr(), 0);
            let name = XInternAtom(d, c"_NET_WM_NAME".as_ptr(), 0);
            let wm = property(d, root, check, 33)?
                .and_then(|(f, b)| if f == 32 { word(&b) } else { None })
                .ok_or_else(|| io::Error::other("No X11 window manager"))?;
            let manager = property(d, wm, name, 0)?
                .filter(|(f, _)| *f == 8)
                .map(|(_, b)| b)
                .ok_or_else(|| io::Error::other("No manager name"))?;
            if manager.strip_suffix(&[0]).unwrap_or(&manager) != b"xwayland-satellite" {
                return Err(io::Error::other(
                    "Refusing to run with another window manager",
                ));
            }
            if arg.as_deref() == Some("--check") {
                println!("xwayland-satellite detected on DISPLAY; bridge available");
                return Ok(());
            }
            let change = XInternAtom(d, c"WM_CHANGE_STATE".as_ptr(), 0);
            let state = XInternAtom(d, c"WM_STATE".as_ptr(), 0);
            // Observe client requests alongside the existing manager; never claim SubstructureRedirect.
            XSelectInput(d, root, 1 << 19);
            XSync(d, 0);
            if ERROR.swap(0, Ordering::Relaxed) != 0 {
                return Err(io::Error::other("Unable to observe root events"));
            }
            eprintln!("Observing WM_CHANGE_STATE; no focus or geometry changes");
            loop {
                let mut event: Event = std::mem::zeroed();
                XNextEvent(d, &mut event);
                if event.kind != 33 {
                    continue;
                }
                let e = &event.client;
                if e.sent == 0
                    || e.message != change
                    || e.format != 32
                    || e.data.longs[0] != 3
                    || e.window == 0
                {
                    continue;
                }
                ERROR.store(0, Ordering::Relaxed);
                let mut attrs: Attributes = std::mem::zeroed();
                if XGetWindowAttributes(d, e.window, &mut attrs) == 0 {
                    eprintln!("Skipping vanished window {:#x}", e.window);
                    continue;
                }
                if attrs.override_redirect != 0 || attrs.map_state != 2 {
                    continue;
                }
                let current = property(d, e.window, state, state)?;
                let current = current.and_then(|(f, b)| if f == 32 { word(&b) } else { None });
                if !matches!(current, Some(1 | 3)) {
                    continue;
                }
                // Mirror the client's actual minimize request. The original manager restores
                // NormalState when Wayland focus returns; it was missing this acknowledgement.
                let values = [3 as W, 0];
                XChangeProperty(d, e.window, state, state, 32, 0, values.as_ptr().cast(), 2);
                XSync(d, 0);
                let error = ERROR.swap(0, Ordering::Relaxed);
                if error == 3 {
                    eprintln!("Window vanished while acknowledging {:#x}", e.window);
                } else if error != 0 {
                    return Err(io::Error::other(format!("X11 error {error}")));
                } else {
                    eprintln!("Acknowledged IconicState for {:#x}", e.window);
                }
            }
        }
    }
}
#[cfg(target_os = "linux")]
fn main() {
    if let Err(e) = app::run() {
        eprintln!("x11_iconify_bridge: {e}");
        std::process::exit(1);
    }
}
