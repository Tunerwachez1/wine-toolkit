use serde_json::{Value, json};
use std::{env, fs, process::Command};
fn find<'a>(v: &'a Value, c: &str, t: &str) -> Option<&'a Value> {
    v["tests"]
        .as_array()?
        .iter()
        .find(|r| r["component"] == c && r["test"] == t)
}
fn main() {
    let a: Vec<String> = env::args().collect();
    if a.len() != 3 {
        eprintln!("usage: compare x86.json x64.json");
        std::process::exit(2)
    }
    let x86: Value = serde_json::from_slice(&fs::read(&a[1]).unwrap()).unwrap();
    let x64: Value = serde_json::from_slice(&fs::read(&a[2]).unwrap()).unwrap();
    let o=Command::new("nvidia-smi").args(["--query-gpu=name,driver_version,temperature.gpu,clocks.gr,clocks.mem,utilization.gpu,memory.total,memory.used,power.draw,fan.speed","--format=csv,noheader,nounits"]).output();
    let linux = match o {
        Ok(v) if v.status.success() => json!(String::from_utf8_lossy(&v.stdout).trim()),
        Ok(v) => json!({"error":String::from_utf8_lossy(&v.stderr).trim()}),
        Err(e) => json!({"error":e.to_string()}),
    };
    let keys = [
        ("nvapi", "gpu0.name"),
        ("nvapi", "gpu0.memory"),
        ("nvapi", "gpu0.temperature"),
        ("nvapi", "gpu0.clocks"),
        ("nvapi", "gpu0.utilization"),
        ("nvml", "gpu0.temperature"),
        ("nvml", "gpu0.graphics_clock_mhz"),
        ("nvml", "gpu0.memory_clock_mhz"),
        ("nvml", "gpu0.power_mw"),
        ("nvml", "gpu0.fan_percent"),
        ("dx", "adapter0"),
        ("dx", "d3d11_device"),
        ("wmi", "Win32_VideoController.AdapterRAM"),
    ];
    let mut comparisons = Vec::new();
    for (c, t) in keys {
        comparisons.push(json!({"component":c,"test":t,"x86":find(&x86,c,t),"x64":find(&x64,c,t)}));
    }
    println!(
        "{}",
        json!({"schema":1,"linux_nvidia_smi_columns":["name","driver_version","temperature_c","graphics_clock_mhz","memory_clock_mhz","utilization_percent","memory_total_mib","memory_used_mib","power_w","fan_percent"],"linux_nvidia_smi":linux,"comparisons":comparisons})
    );
}
