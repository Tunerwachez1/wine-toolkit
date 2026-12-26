use serde_json::{Value, json};
use std::{env, fs, process::Command};
fn find<'a>(report: &'a Value, component: &str, test: &str) -> Option<&'a Value> {
    report["tests"]
        .as_array()?
        .iter()
        .find(|r| r["component"] == component && r["test"] == test)
}
fn read(path: &str) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() != 5 {
        eprintln!(
            "usage: compare_changes before-x86.json before-x64.json after-x86.json after-x64.json"
        );
        std::process::exit(2);
    }
    let reports = [
        read(&args[1]),
        read(&args[2]),
        read(&args[3]),
        read(&args[4]),
    ];
    let keys = [
        ("nvapi", "gpu0.name"),
        ("nvapi", "gpu0.pci"),
        ("nvapi", "gpu0.bus_id"),
        ("nvapi", "gpu0.bus_slot_id"),
        ("nvapi", "gpu0.memory"),
        ("nvapi", "gpu0.temperature"),
        ("nvapi", "gpu0.clocks"),
        ("nvapi", "gpu0.utilization"),
        ("nvapi", "gpu0.fan_rpm"),
        ("nvapi", "gpu0.power"),
        ("nvml", "gpu0.pci"),
        ("nvml", "gpu0.memory"),
        ("nvml", "gpu0.temperature"),
        ("nvml", "gpu0.graphics_clock_mhz"),
        ("nvml", "gpu0.memory_clock_mhz"),
        ("nvml", "gpu0.utilization"),
        ("nvml", "gpu0.power_mw"),
        ("nvml", "gpu0.fan_percent"),
        ("wmi", "Win32_VideoController.AdapterRAM"),
    ];
    let comparisons: Vec<Value> = keys
        .iter()
        .map(|(c, t)| {
            json!({"component":c,"test":t,
        "before_x86":find(&reports[0],c,t),"before_x64":find(&reports[1],c,t),
        "after_x86":find(&reports[2],c,t),"after_x64":find(&reports[3],c,t)})
        })
        .collect();
    let query = "name,pci.bus_id,driver_version,temperature.gpu,clocks.gr,clocks.mem,utilization.gpu,memory.total,memory.used,power.draw,fan.speed";
    let linux = match Command::new("nvidia-smi")
        .args([
            format!("--query-gpu={query}"),
            "--format=csv,noheader,nounits".into(),
        ])
        .output()
    {
        Ok(o) if o.status.success() => json!(String::from_utf8_lossy(&o.stdout).trim()),
        Ok(o) => json!({"error":String::from_utf8_lossy(&o.stderr).trim()}),
        Err(e) => json!({"error":e.to_string()}),
    };
    println!(
        "{}",
        json!({"schema":1,"linux_nvidia_smi_columns":query.split(',').collect::<Vec<_>>(),"linux_nvidia_smi":linux,"comparisons":comparisons})
    );
}
