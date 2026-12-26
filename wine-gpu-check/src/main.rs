#![allow(non_snake_case, non_camel_case_types)]
use serde_json::{Value, json};
use std::{env, process::Command};
mod dx;
mod nvapi;
mod nvml;
mod win;
mod wmi;

fn row(
    component: &str,
    test: &str,
    status: &str,
    value: Value,
    code: Option<i64>,
    detail: &str,
) -> Value {
    json!({"component":component,"test":test,"status":status,"value":value,"code":code,"detail":detail})
}
fn main() {
    let args: Vec<String> = env::args().collect();
    let json_mode = args.iter().any(|a| a == "--json");
    let child = args
        .iter()
        .position(|a| a == "--child")
        .and_then(|i| args.get(i + 1));
    let mut tests = Vec::new();
    if let Some(c) = child {
        run(c, &mut tests);
    } else {
        let exe = env::current_exe().unwrap();
        for c in ["wine", "nvapi", "nvml", "dx", "wmi"] {
            match Command::new(&exe).args(["--child", c, "--json"]).output() {
                Ok(o) if o.status.success() => match serde_json::from_slice::<Value>(&o.stdout) {
                    Ok(v) => {
                        if let Some(a) = v["tests"].as_array() {
                            tests.extend(a.iter().cloned())
                        }
                    }
                    Err(e) => tests.push(row(
                        c,
                        "child",
                        "FAIL",
                        Value::Null,
                        None,
                        &format!("invalid child JSON: {e}"),
                    )),
                },
                Ok(o) => tests.push(row(
                    c,
                    "child",
                    "FAIL",
                    Value::Null,
                    o.status.code().map(i64::from),
                    "child exited abnormally; possible API crash",
                )),
                Err(e) => tests.push(row(
                    c,
                    "child",
                    "FAIL",
                    Value::Null,
                    e.raw_os_error().map(i64::from),
                    &e.to_string(),
                )),
            }
        }
    }
    let report = json!({"schema":1,"architecture":if cfg!(target_pointer_width="64"){"x64"}else{"x86"},"tests":tests});
    if json_mode {
        println!("{}", report);
    } else {
        println!(
            "wine-gpu-check {}",
            report["architecture"].as_str().unwrap_or("?")
        );
        for t in report["tests"].as_array().unwrap() {
            println!(
                "{:<14} {:<34} {:<14} {}{}",
                t["component"].as_str().unwrap_or(""),
                t["test"].as_str().unwrap_or(""),
                t["status"].as_str().unwrap_or(""),
                if t["value"].is_null() {
                    String::new()
                } else {
                    t["value"].to_string()
                },
                t["code"]
                    .as_i64()
                    .map(|x| format!(" code={x}"))
                    .unwrap_or_default()
            );
            if let Some(s) = t["detail"].as_str() {
                if !s.is_empty() {
                    println!("  {s}")
                }
            }
        }
    }
}
fn run(c: &str, out: &mut Vec<Value>) {
    match c {
        "wine" => win::run(out),
        "nvapi" => nvapi::run(out),
        "nvml" => nvml::run(out),
        "dx" => dx::run(out),
        "wmi" => wmi::run(out),
        _ => out.push(row(
            c,
            "dispatch",
            "SKIPPED",
            Value::Null,
            None,
            "unknown component",
        )),
    }
}
