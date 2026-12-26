use crate::{row, win};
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
const IID_FACTORY1: Guid = Guid {
    a: 0x770aae78,
    b: 0xf26f,
    c: 0x4dba,
    d: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};
const IID_D3D12: Guid = Guid {
    a: 0x189819f1,
    b: 0x1db6,
    c: 0x4b57,
    d: [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7],
};
#[repr(C)]
struct Desc {
    description: [u16; 128],
    vendor: u32,
    device: u32,
    subsys: u32,
    revision: u32,
    dedicated: usize,
    system: usize,
    shared: usize,
    luid: [u32; 2],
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
fn rec(o: &mut Vec<Value>, t: &str, hr: i32, v: Value) {
    o.push(row(
        "dx",
        t,
        if hr >= 0 {
            "PASS"
        } else if hr == 0x887a0004u32 as i32 {
            "UNSUPPORTED"
        } else {
            "FAIL"
        },
        if hr >= 0 { v } else { Value::Null },
        Some(hr as i64),
        "",
    ))
}
pub fn run(out: &mut Vec<Value>) {
    let mut adapter = ptr::null_mut();
    if let Some(h) = win::dll("dx", "dxgi.dll", out) {
        if let Some(p) = win::function(h, "dx", "CreateDXGIFactory1", out) {
            let f: unsafe extern "system" fn(*const Guid, *mut H) -> i32 = unsafe { transmute(p) };
            let mut factory = ptr::null_mut();
            let hr = unsafe { f(&IID_FACTORY1, &mut factory) };
            rec(out, "factory", hr, Value::Null);
            if hr >= 0 {
                for i in 0..16u32 {
                    let f: unsafe extern "system" fn(H, u32, *mut H) -> i32 =
                        unsafe { transmute(method(factory, 12)) };
                    let mut a = ptr::null_mut();
                    let hr = unsafe { f(factory, i, &mut a) };
                    if hr == 0x887a0002u32 as i32 {
                        break;
                    }
                    if hr < 0 {
                        rec(out, "EnumAdapters1", hr, Value::Null);
                        break;
                    }
                    let mut d: Desc = unsafe { std::mem::zeroed() };
                    let f: unsafe extern "system" fn(H, *mut Desc) -> i32 =
                        unsafe { transmute(method(a, 10)) };
                    let hr = unsafe { f(a, &mut d) };
                    let name = String::from_utf16_lossy(
                        &d.description[..d.description.iter().position(|&x| x == 0).unwrap_or(128)],
                    );
                    rec(
                        out,
                        &format!("adapter{i}"),
                        hr,
                        json!({"description":name,"vendor_id":d.vendor,"device_id":d.device,"dedicated_bytes":d.dedicated,"shared_bytes":d.shared}),
                    );
                    if i == 0 {
                        adapter = a
                    } else {
                        unsafe { release(a) }
                    }
                }
                unsafe { release(factory) }
            }
        }
    }
    if let Some(h) = win::dll("dx", "d3d11.dll", out) {
        if let Some(p) = win::function(h, "dx", "D3D11CreateDevice", out) {
            let f: unsafe extern "system" fn(
                H,
                u32,
                H,
                u32,
                *const u32,
                u32,
                u32,
                *mut H,
                *mut u32,
                *mut H,
            ) -> i32 = unsafe { transmute(p) };
            let levels = [0xb000, 0xa100, 0xa000, 0x9300, 0x9200, 0x9100];
            let (mut dev, mut ctx, mut level) = (ptr::null_mut(), ptr::null_mut(), 0);
            let hr = unsafe {
                f(
                    adapter,
                    if adapter.is_null() { 1 } else { 0 },
                    ptr::null_mut(),
                    0,
                    levels.as_ptr(),
                    levels.len() as u32,
                    7,
                    &mut dev,
                    &mut level,
                    &mut ctx,
                )
            };
            rec(
                out,
                "d3d11_device",
                hr,
                json!({"feature_level":format!("0x{level:04x}")}),
            );
            unsafe {
                release(ctx);
                release(dev)
            }
        }
    }
    if let Some(h) = win::dll("dx", "d3d12.dll", out) {
        if let Some(p) = win::function(h, "dx", "D3D12CreateDevice", out) {
            let f: unsafe extern "system" fn(H, u32, *const Guid, *mut H) -> i32 =
                unsafe { transmute(p) };
            for level in [0xc200, 0xc100, 0xc000, 0xb100, 0xb000] {
                let mut dev = ptr::null_mut();
                let hr = unsafe { f(adapter, level, &IID_D3D12, &mut dev) };
                rec(out, &format!("d3d12_level_{level:04x}"), hr, Value::Null);
                unsafe { release(dev) };
                if hr >= 0 {
                    break;
                }
            }
        }
    }
    unsafe { release(adapter) };
}
