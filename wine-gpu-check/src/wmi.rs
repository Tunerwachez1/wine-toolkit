use crate::row;
use serde_json::{Value, json};
use std::{ffi::c_void, mem::transmute, ptr};
type H = *mut c_void;
#[repr(C)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}
const CLSID: Guid = Guid {
    a: 0x4590f811,
    b: 0x1d3a,
    c: 0x11d0,
    d: [0x89, 0x1f, 0x00, 0xaa, 0x00, 0x4b, 0x2e, 0x24],
};
const IID: Guid = Guid {
    a: 0xdc12a687,
    b: 0x737f,
    c: 0x11cf,
    d: [0x88, 0x4d, 0x00, 0xaa, 0x00, 0x4b, 0x2e, 0x24],
};
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(p: H, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(c: *const Guid, o: H, ctx: u32, i: *const Guid, p: *mut H) -> i32;
}
#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SysAllocStringLen(s: *const u16, n: u32) -> *mut u16;
    fn SysFreeString(s: *mut u16);
    fn SysStringLen(s: *const u16) -> u32;
    fn VariantClear(v: *mut c_void) -> i32;
}
unsafe fn method(o: H, i: usize) -> H {
    unsafe { *(*(o as *mut *mut H)).add(i) }
}
unsafe fn release(o: H) {
    if !o.is_null() {
        let f: unsafe extern "system" fn(H) -> u32 = unsafe { transmute(method(o, 2)) };
        unsafe { f(o) };
    }
}
fn bstr(s: &str) -> *mut u16 {
    let v: Vec<u16> = s.encode_utf16().collect();
    unsafe { SysAllocStringLen(v.as_ptr(), v.len() as u32) }
}
fn result(out: &mut Vec<Value>, t: &str, hr: i32, v: Value) {
    out.push(row(
        "wmi",
        t,
        if hr >= 0 {
            "PASS"
        } else if hr == 0x80041010u32 as i32 {
            "UNSUPPORTED"
        } else {
            "FAIL"
        },
        if hr >= 0 { v } else { Value::Null },
        Some(hr as i64),
        "",
    ))
}
fn variant(v: &[u64; 3]) -> Value {
    let vt = (v[0] & 0xffff) as u16;
    match vt {
        8 => {
            let p = v[1] as *const u16;
            if p.is_null() {
                Value::Null
            } else {
                let n = unsafe { SysStringLen(p) } as usize;
                json!(String::from_utf16_lossy(unsafe {
                    std::slice::from_raw_parts(p, n)
                }))
            }
        }
        3 => json!(v[1] as i32),
        19 => json!(v[1] as u32),
        20 => json!(v[1] as i64),
        21 => json!(v[1]),
        11 => json!(v[1] != 0),
        _ => Value::Null,
    }
}
pub fn run(out: &mut Vec<Value>) {
    let hr = unsafe { CoInitializeEx(ptr::null_mut(), 0) };
    result(out, "CoInitializeEx", hr, Value::Null);
    if hr < 0 {
        return;
    }
    let mut loc = ptr::null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID, ptr::null_mut(), 1, &IID, &mut loc) };
    result(out, "WbemLocator", hr, Value::Null);
    if hr < 0 {
        unsafe { CoUninitialize() };
        return;
    }
    let ns = bstr("ROOT\\CIMV2");
    let mut svc = ptr::null_mut();
    let f: unsafe extern "system" fn(
        H,
        *mut u16,
        *mut u16,
        *mut u16,
        *mut u16,
        i32,
        *mut u16,
        *mut c_void,
        *mut H,
    ) -> i32 = unsafe { transmute(method(loc, 3)) };
    let hr = unsafe {
        f(
            loc,
            ns,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut svc,
        )
    };
    unsafe { SysFreeString(ns) };
    result(out, "ConnectServer", hr, Value::Null);
    if hr >= 0 {
        for (class, props) in [
            (
                "Win32_VideoController",
                &["Name", "AdapterRAM", "DriverVersion", "PNPDeviceID"] as &[&str],
            ),
            (
                "Win32_Processor",
                &["Name", "NumberOfCores", "NumberOfLogicalProcessors"],
            ),
            (
                "Win32_ComputerSystem",
                &["Manufacturer", "Model", "TotalPhysicalMemory"],
            ),
            (
                "Win32_PhysicalMemory",
                &["Capacity", "Speed", "Manufacturer"],
            ),
            (
                "Win32_OperatingSystem",
                &["Caption", "Version", "OSArchitecture"],
            ),
        ] {
            let lang = bstr("WQL");
            let q = bstr(&format!("SELECT * FROM {class}"));
            let mut en = ptr::null_mut();
            let f: unsafe extern "system" fn(
                H,
                *mut u16,
                *mut u16,
                i32,
                *mut c_void,
                *mut H,
            ) -> i32 = unsafe { transmute(method(svc, 20)) };
            let hr = unsafe { f(svc, lang, q, 0x30, ptr::null_mut(), &mut en) };
            unsafe {
                SysFreeString(lang);
                SysFreeString(q)
            };
            result(out, &format!("{class}.query"), hr, Value::Null);
            if hr < 0 {
                continue;
            }
            let mut obj = ptr::null_mut();
            let mut n = 0u32;
            let f: unsafe extern "system" fn(H, i32, u32, *mut H, *mut u32) -> i32 =
                unsafe { transmute(method(en, 4)) };
            let hr = unsafe { f(en, 5000, 1, &mut obj, &mut n) };
            if hr < 0 || n == 0 {
                out.push(row(
                    "wmi",
                    &format!("{class}.instance"),
                    if hr < 0 { "FAIL" } else { "INVALID_DATA" },
                    Value::Null,
                    Some(hr as i64),
                    "No instance returned",
                ));
            } else {
                for p in props {
                    let b = bstr(p);
                    let mut v = [0u64; 3];
                    let mut cim_type = 0i32;
                    let f: unsafe extern "system" fn(
                        H,
                        *mut u16,
                        i32,
                        *mut c_void,
                        *mut i32,
                        *mut i32,
                    ) -> i32 = unsafe { transmute(method(obj, 4)) };
                    let hr = unsafe {
                        f(
                            obj,
                            b,
                            0,
                            v.as_mut_ptr().cast(),
                            &mut cim_type,
                            ptr::null_mut(),
                        )
                    };
                    unsafe { SysFreeString(b) };
                    let mut val = if hr >= 0 { variant(&v) } else { Value::Null };
                    let mut detail = "";
                    if *p == "AdapterRAM" && hr >= 0 {
                        let vt = (v[0] & 0xffff) as u16;
                        if cim_type == 19 && (vt == 3 || vt == 19) {
                            let raw = v[1] as u32;
                            val = json!({"uint32_bytes":raw,"raw_i32":raw as i32,"variant_type":vt,"cim_type":cim_type});
                            detail = "AdapterRAM is CIM uint32; values above 4 GiB wrap. Use DXGI for full VRAM.";
                        }
                    }
                    out.push(row(
                        "wmi",
                        &format!("{class}.{p}"),
                        if hr < 0 {
                            if hr == 0x80041002u32 as i32 {
                                "UNSUPPORTED"
                            } else {
                                "FAIL"
                            }
                        } else if val.is_null() {
                            "INVALID_DATA"
                        } else {
                            "PASS"
                        },
                        val,
                        Some(hr as i64),
                        detail,
                    ));
                    unsafe {
                        VariantClear(v.as_mut_ptr().cast());
                    }
                }
            }
            unsafe {
                release(obj);
                release(en)
            }
        }
        unsafe { release(svc) }
    }
    unsafe {
        release(loc);
        CoUninitialize()
    };
}
