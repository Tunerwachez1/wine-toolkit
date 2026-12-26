use crate::{row, win};
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    mem::{size_of, transmute},
    ptr,
};
type F0 = unsafe extern "C" fn() -> i32;
type F1 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThermalSensor {
    controller: i32,
    min: i32,
    max: i32,
    current: i32,
    target: i32,
}
#[repr(C)]
struct Thermal {
    version: u32,
    count: u32,
    sensor: [ThermalSensor; 3],
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ClockDomain {
    present: u32,
    khz: u32,
}
#[repr(C)]
struct Clocks {
    version: u32,
    flags: u32,
    domain: [ClockDomain; 32],
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct UtilDomain {
    present: u32,
    percent: u32,
}
#[repr(C)]
struct Util {
    version: u32,
    flags: u32,
    domain: [UtilDomain; 8],
}
#[repr(C)]
struct Mem {
    version: u32,
    dedicated: u32,
    available: u32,
    system: u32,
    shared: u32,
    current: u32,
    eviction_kb: u32,
    eviction_count: u32,
}
fn ver<T>(n: u32) -> u32 {
    (size_of::<T>() as u32) | (n << 16)
}
fn query(h: win::H, id: u32, name: &str, out: &mut Vec<Value>) -> Option<*mut c_void> {
    let q = win::function(h, "nvapi", "nvapi_QueryInterface", out)?;
    let f: unsafe extern "C" fn(u32) -> *mut c_void = unsafe { transmute(q) };
    let p = unsafe { f(id) };
    if p.is_null() {
        out.push(row(
            "nvapi",
            name,
            "MISSING_SYMBOL",
            Value::Null,
            Some(id as i64),
            "QueryInterface returned null",
        ));
        None
    } else {
        Some(p)
    }
}
fn call1(
    h: win::H,
    id: u32,
    name: &str,
    gpu: *mut c_void,
    data: *mut c_void,
    out: &mut Vec<Value>,
) -> Option<i32> {
    let p = query(h, id, name, out)?;
    let f: F1 = unsafe { transmute(p) };
    Some(unsafe { f(gpu, data) })
}
pub fn run(out: &mut Vec<Value>) {
    let n = if cfg!(target_pointer_width = "64") {
        "nvapi64.dll"
    } else {
        "nvapi.dll"
    };
    let Some(h) = win::dll("nvapi", n, out) else {
        return;
    };
    let Some(p) = query(h, 0x0150e828, "Initialize", out) else {
        return;
    };
    let f: F0 = unsafe { transmute(p) };
    let rc = unsafe { f() };
    out.push(win::result("nvapi", "Initialize", rc, Value::Null));
    if rc != 0 {
        return;
    }
    for (id, name) in [
        (0xaef96ca1, "symbol.reflex.GetSleepStatus"),
        (0xac1ca9e0, "symbol.reflex.SetSleepMode"),
        (0x852cd1d2, "symbol.reflex.Sleep"),
        (0x1a587f9c, "symbol.reflex.GetLatency"),
        (0xd9984c05, "symbol.reflex.SetLatencyMarker"),
        (0x3fd96fba, "symbol.ngx.GetNGXOverrideState"),
    ] {
        if query(h, id, name, out).is_some() {
            out.push(row(
                "nvapi",
                name,
                "PASS",
                json!({"interface_id":id}),
                None,
                "QueryInterface resolution only; rendering and latency behavior are not exercised.",
            ));
        }
    }
    if let Some(p) = query(h, 0x2926aaad, "driver_version", out) {
        let f: unsafe extern "C" fn(*mut u32, *mut i8) -> i32 = unsafe { transmute(p) };
        let (mut v, mut b) = (0u32, [0i8; 64]);
        let rc = unsafe { f(&mut v, b.as_mut_ptr()) };
        out.push(win::result(
            "nvapi",
            "driver_version",
            rc,
            if rc == 0 {
                json!({"version":v,"branch":win::cstr(&b)})
            } else {
                Value::Null
            },
        ));
    }
    let Some(p) = query(h, 0xe5ac921f, "EnumPhysicalGPUs", out) else {
        return;
    };
    let f: unsafe extern "C" fn(*mut *mut c_void, *mut u32) -> i32 = unsafe { transmute(p) };
    let mut g = [ptr::null_mut(); 64];
    let mut count = 0u32;
    let rc = unsafe { f(g.as_mut_ptr(), &mut count) };
    out.push(win::result("nvapi", "EnumPhysicalGPUs", rc, json!(count)));
    if rc != 0 {
        return;
    }
    for (i, &gpu) in g.iter().take(count.min(64) as usize).enumerate() {
        let key = |s: &str| format!("gpu{i}.{s}");
        let mut name = [0i8; 64];
        if let Some(rc) = call1(
            h,
            0xceee8e9f,
            &key("name"),
            gpu,
            name.as_mut_ptr().cast(),
            out,
        ) {
            out.push(win::result(
                "nvapi",
                &key("name"),
                rc,
                if rc == 0 {
                    json!(win::cstr(&name))
                } else {
                    Value::Null
                },
            ));
        }
        if let Some(p) = query(h, 0x2ddfb66e, &key("pci"), out) {
            let f: unsafe extern "C" fn(
                *mut c_void,
                *mut u32,
                *mut u32,
                *mut u32,
                *mut u32,
            ) -> i32 = unsafe { transmute(p) };
            let (mut d, mut sub, mut rev, mut ext) = (0, 0, 0, 0);
            let rc = unsafe { f(gpu, &mut d, &mut sub, &mut rev, &mut ext) };
            out.push(win::result("nvapi",&key("pci"),rc,if rc==0{json!({"device_id":format!("0x{:04x}",d>>16),"vendor_id":format!("0x{:04x}",d&65535),"subsystem":sub,"revision":rev,"external_device_id":ext})}else{Value::Null}));
        }
        for (id, label) in [(0x1be0b8e5, "bus_id"), (0x2a0a350f, "bus_slot_id")] {
            let mut value = 0u32;
            if let Some(rc) = call1(
                h,
                id,
                &key(label),
                gpu,
                (&mut value as *mut u32).cast(),
                out,
            ) {
                out.push(win::result(
                    "nvapi",
                    &key(label),
                    rc,
                    if rc == 0 { json!(value) } else { Value::Null },
                ));
            }
        }
        let mut m = Mem {
            version: ver::<Mem>(3),
            dedicated: 0,
            available: 0,
            system: 0,
            shared: 0,
            current: 0,
            eviction_kb: 0,
            eviction_count: 0,
        };
        if let Some(rc) = call1(
            h,
            0x07f9b368,
            &key("memory"),
            gpu,
            (&mut m as *mut Mem).cast(),
            out,
        ) {
            out.push(win::result("nvapi",&key("memory"),rc,if rc==0{json!({"dedicated_kb":m.dedicated,"available_kb":m.available,"current_available_kb":m.current})}else{Value::Null}));
        }
        let mut t = Thermal {
            version: ver::<Thermal>(2),
            count: 0,
            sensor: [ThermalSensor::default(); 3],
        };
        if let Some(p) = query(h, 0xe3640a56, &key("temperature"), out) {
            let f: unsafe extern "C" fn(*mut c_void, u32, *mut Thermal) -> i32 =
                unsafe { transmute(p) };
            let rc = unsafe { f(gpu, 0, &mut t) };
            out.push(win::result(
                "nvapi",
                &key("temperature"),
                rc,
                if rc == 0 && t.count > 0 {
                    json!(t.sensor[0].current)
                } else {
                    Value::Null
                },
            ));
        }
        let mut c = Clocks {
            version: ver::<Clocks>(3),
            flags: 0,
            domain: [ClockDomain::default(); 32],
        };
        if let Some(rc) = call1(
            h,
            0xdcb616c3,
            &key("clocks"),
            gpu,
            (&mut c as *mut Clocks).cast(),
            out,
        ) {
            out.push(win::result("nvapi",&key("clocks"),rc,if rc==0{json!({"graphics_khz":if c.domain[0].present&1!=0{Some(c.domain[0].khz)}else{None},"memory_khz":if c.domain[4].present&1!=0{Some(c.domain[4].khz)}else{None}})}else{Value::Null}));
        }
        let mut u = Util {
            version: ver::<Util>(1),
            flags: 0,
            domain: [UtilDomain::default(); 8],
        };
        if let Some(rc) = call1(
            h,
            0x60ded2ed,
            &key("utilization"),
            gpu,
            (&mut u as *mut Util).cast(),
            out,
        ) {
            out.push(win::result(
                "nvapi",
                &key("utilization"),
                rc,
                if rc == 0 && u.domain[0].present & 1 != 0 {
                    json!(u.domain[0].percent)
                } else {
                    Value::Null
                },
            ));
        }
        let mut fan = 0u32;
        if let Some(rc) = call1(
            h,
            0x5f608315,
            &key("fan_rpm"),
            gpu,
            (&mut fan as *mut u32).cast(),
            out,
        ) {
            out.push(win::result(
                "nvapi",
                &key("fan_rpm"),
                rc,
                if rc == 0 { json!(fan) } else { Value::Null },
            ));
        }
        out.push(row(
            "nvapi",
            &key("power"),
            "SKIPPED",
            Value::Null,
            None,
            "No public stable NVAPI power telemetry signature in official header; use NVML.",
        ));
    }
    if let Some(p) = query(h, 0xd22bdd7e, "Unload", out) {
        let f: F0 = unsafe { transmute(p) };
        out.push(win::result("nvapi", "Unload", unsafe { f() }, Value::Null));
    }
}
