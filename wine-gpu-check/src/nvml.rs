use crate::{row, win};
use serde_json::{Value, json};
use std::{ffi::c_void, mem::transmute, ptr};
type Dev = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Mem {
    total: u64,
    free: u64,
    used: u64,
}
#[repr(C)]
#[derive(Default)]
struct Util {
    gpu: u32,
    memory: u32,
}
#[repr(C)]
#[derive(Default)]
struct Pci {
    legacy_bus_id: [u8; 16],
    domain: u32,
    bus: u32,
    device: u32,
    pci_device_id: u32,
    pci_subsystem_id: u32,
    bus_id: [u8; 32],
}
fn status(rc: i32) -> &'static str {
    if rc == 0 {
        "PASS"
    } else if rc == 3 {
        "UNSUPPORTED"
    } else {
        "FAIL"
    }
}
fn rec(out: &mut Vec<Value>, n: &str, rc: i32, v: Value) {
    out.push(row(
        "nvml",
        n,
        status(rc),
        if rc == 0 { v } else { Value::Null },
        Some(rc as i64),
        "",
    ))
}
fn get(h: win::H, n: &str, out: &mut Vec<Value>) -> Option<*mut c_void> {
    win::function(h, "nvml", n, out)
}
pub fn run(out: &mut Vec<Value>) {
    let h = match win::dll("nvml", "nvml.dll", out) {
        Some(h) => h,
        None => {
            let fallback = "Z:\\usr\\share\\steam\\compatibilitytools.d\\proton-cachyos-slr\\files\\lib\\wine\\nvidia-libs\\nvml\\wine\\x86_64-windows\\nvml.dll";
            if cfg!(target_pointer_width = "32") {
                out.push(row(
                    "nvml",
                    "fallback",
                    "SKIPPED",
                    Value::Null,
                    None,
                    "Installed Wine-NVML is x64 only",
                ));
                return;
            }
            let Some(h) = win::dll("nvml", fallback, out) else {
                return;
            };
            h
        }
    };
    let Some(p) = get(h, "nvmlInit_v2", out) else {
        return;
    };
    let f: unsafe extern "C" fn() -> i32 = unsafe { transmute(p) };
    let rc = unsafe { f() };
    rec(out, "init", rc, Value::Null);
    if rc != 0 {
        return;
    }
    if let Some(p) = get(h, "nvmlSystemGetDriverVersion", out) {
        let f: unsafe extern "C" fn(*mut i8, u32) -> i32 = unsafe { transmute(p) };
        let mut b = [0i8; 96];
        let rc = unsafe { f(b.as_mut_ptr(), 96) };
        rec(out, "driver_version", rc, json!(win::cstr(&b)));
    }
    let Some(p) = get(h, "nvmlDeviceGetCount_v2", out) else {
        return;
    };
    let f: unsafe extern "C" fn(*mut u32) -> i32 = unsafe { transmute(p) };
    let mut count = 0;
    let rc = unsafe { f(&mut count) };
    rec(out, "device_count", rc, json!(count));
    if rc != 0 {
        return;
    }
    for i in 0..count {
        let key = |n: &str| format!("gpu{i}.{n}");
        let Some(p) = get(h, "nvmlDeviceGetHandleByIndex_v2", out) else {
            break;
        };
        let f: unsafe extern "C" fn(u32, *mut Dev) -> i32 = unsafe { transmute(p) };
        let mut d: Dev = ptr::null_mut();
        let rc = unsafe { f(i, &mut d) };
        rec(out, &key("handle"), rc, Value::Null);
        if rc != 0 {
            continue;
        }
        if let Some(p) = get(h, "nvmlDeviceGetName", out) {
            let f: unsafe extern "C" fn(Dev, *mut i8, u32) -> i32 = unsafe { transmute(p) };
            let mut b = [0i8; 96];
            let rc = unsafe { f(d, b.as_mut_ptr(), 96) };
            rec(out, &key("name"), rc, json!(win::cstr(&b)));
        }
        if let Some(p) = get(h, "nvmlDeviceGetPciInfo_v3", out) {
            let f: unsafe extern "C" fn(Dev, *mut Pci) -> i32 = unsafe { transmute(p) };
            let mut pci = Pci::default();
            let rc = unsafe { f(d, &mut pci) };
            let end = pci
                .bus_id
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(pci.bus_id.len());
            let bus_id = String::from_utf8_lossy(&pci.bus_id[..end]);
            rec(
                out,
                &key("pci"),
                rc,
                json!({"bus_id":bus_id,"domain":pci.domain,"bus":pci.bus,"device":pci.device,"pci_device_id":pci.pci_device_id}),
            );
        }
        for (n, arg) in [
            ("temperature", 0u32),
            ("graphics_clock_mhz", 0),
            ("memory_clock_mhz", 2),
        ] {
            let symbol = if n == "temperature" {
                "nvmlDeviceGetTemperature"
            } else {
                "nvmlDeviceGetClockInfo"
            };
            if let Some(p) = get(h, symbol, out) {
                let f: unsafe extern "C" fn(Dev, u32, *mut u32) -> i32 = unsafe { transmute(p) };
                let mut v = 0;
                let rc = unsafe { f(d, arg, &mut v) };
                rec(out, &key(n), rc, json!(v));
            }
        }
        for (n, symbol) in [
            ("power_mw", "nvmlDeviceGetPowerUsage"),
            ("fan_percent", "nvmlDeviceGetFanSpeed"),
        ] {
            if let Some(p) = get(h, symbol, out) {
                let f: unsafe extern "C" fn(Dev, *mut u32) -> i32 = unsafe { transmute(p) };
                let mut v = 0;
                let rc = unsafe { f(d, &mut v) };
                rec(out, &key(n), rc, json!(v));
            }
        }
        if let Some(p) = get(h, "nvmlDeviceGetMemoryInfo", out) {
            let f: unsafe extern "C" fn(Dev, *mut Mem) -> i32 = unsafe { transmute(p) };
            let mut m = Mem::default();
            let rc = unsafe { f(d, &mut m) };
            rec(
                out,
                &key("memory"),
                rc,
                json!({"total":m.total,"used":m.used,"free":m.free}),
            );
        }
        if let Some(p) = get(h, "nvmlDeviceGetUtilizationRates", out) {
            let f: unsafe extern "C" fn(Dev, *mut Util) -> i32 = unsafe { transmute(p) };
            let mut u = Util::default();
            let rc = unsafe { f(d, &mut u) };
            rec(
                out,
                &key("utilization"),
                rc,
                json!({"gpu_percent":u.gpu,"memory_percent":u.memory}),
            );
        }
    }
    if let Some(p) = get(h, "nvmlShutdown", out) {
        let f: unsafe extern "C" fn() -> i32 = unsafe { transmute(p) };
        rec(out, "shutdown", unsafe { f() }, Value::Null);
    }
}
