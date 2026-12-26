use crate::row;
use serde_json::{Value, json};
use std::ffi::{CStr, CString, c_void};
pub type H = *mut c_void;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const u8) -> H;
    fn GetProcAddress(h: H, name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
    fn GetModuleFileNameA(h: H, b: *mut u8, n: u32) -> u32;
    fn GetModuleHandleA(name: *const u8) -> H;
    fn IsWow64Process(h: H, v: *mut i32) -> i32;
    fn GetCurrentProcess() -> H;
}
pub unsafe fn load(n: &str) -> Result<H, u32> {
    let s = CString::new(n).unwrap();
    let h = unsafe { LoadLibraryA(s.as_ptr().cast()) };
    if h.is_null() {
        Err(unsafe { GetLastError() })
    } else {
        Ok(h)
    }
}
pub unsafe fn sym(h: H, n: &str) -> Option<*mut c_void> {
    let s = CString::new(n).unwrap();
    let p = unsafe { GetProcAddress(h, s.as_ptr().cast()) };
    if p.is_null() { None } else { Some(p) }
}
pub fn path(h: H) -> String {
    let mut b = [0u8; 4096];
    let n = unsafe { GetModuleFileNameA(h, b.as_mut_ptr(), b.len() as u32) } as usize;
    String::from_utf8_lossy(&b[..n]).into_owned()
}
pub fn cstr(b: &[i8]) -> String {
    let p = b.as_ptr();
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}
pub fn result(c: &str, t: &str, rc: i32, v: Value) -> Value {
    row(
        c,
        t,
        if rc == 0 {
            "PASS"
        } else if rc == -104 || rc == -3 || rc == 3 {
            "UNSUPPORTED"
        } else {
            "FAIL"
        },
        v,
        Some(rc as i64),
        "",
    )
}
pub fn dll(c: &str, n: &str, out: &mut Vec<Value>) -> Option<H> {
    match unsafe { load(n) } {
        Ok(h) => {
            out.push(row(
                c,
                "dll",
                "PASS",
                json!({"name":n,"path":path(h)}),
                None,
                "",
            ));
            Some(h)
        }
        Err(e) => {
            out.push(row(
                c,
                "dll",
                "MISSING_DLL",
                json!(n),
                Some(e as i64),
                "LoadLibraryA failed",
            ));
            None
        }
    }
}
pub fn function(h: H, c: &str, n: &str, out: &mut Vec<Value>) -> Option<*mut c_void> {
    let p = unsafe { sym(h, n) };
    if p.is_none() {
        out.push(row(
            c,
            n,
            "MISSING_SYMBOL",
            Value::Null,
            None,
            "GetProcAddress returned null",
        ))
    }
    p
}
pub fn run(out: &mut Vec<Value>) {
    let arch = if cfg!(target_pointer_width = "64") {
        "x64"
    } else {
        "x86"
    };
    out.push(row("wine", "process_arch", "PASS", json!(arch), None, ""));
    let mut wow = 0;
    let rc = unsafe { IsWow64Process(GetCurrentProcess(), &mut wow) };
    out.push(row(
        "wine",
        "wow64",
        if rc != 0 { "PASS" } else { "FAIL" },
        json!(wow != 0),
        if rc != 0 {
            None
        } else {
            Some(unsafe { GetLastError() } as i64)
        },
        "",
    ));
    let n = b"ntdll.dll\0";
    let h = unsafe { GetModuleHandleA(n.as_ptr()) };
    if !h.is_null() {
        if let Some(p) = unsafe { sym(h, "wine_get_version") } {
            let f: unsafe extern "C" fn() -> *const i8 = unsafe { std::mem::transmute(p) };
            let s = unsafe { CStr::from_ptr(f()) }
                .to_string_lossy()
                .into_owned();
            out.push(row("wine", "version", "PASS", json!(s), None, ""))
        } else {
            out.push(row(
                "wine",
                "version",
                "MISSING_SYMBOL",
                Value::Null,
                None,
                "wine_get_version unavailable",
            ))
        }
    }
    for n in [
        "nvapi.dll",
        "nvapi64.dll",
        "nvml.dll",
        "dxgi.dll",
        "d3d11.dll",
        "d3d12.dll",
        "wbemprox.dll",
    ] {
        if (arch == "x86" && n == "nvapi64.dll") || (arch == "x64" && n == "nvapi.dll") {
            continue;
        }
        let _ = dll("wine", n, out);
    }
}
