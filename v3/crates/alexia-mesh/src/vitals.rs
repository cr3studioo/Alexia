// SPDX-License-Identifier: AGPL-3.0-only
//! This device's vitals for the Devices page: battery, CPU, memory, disk and GPU, read with the
//! OS's own commands (no new crates). Every field is optional: what can't be read is left out.

use serde_json::{json, Map, Value};

use crate::presence::run;

/// This device's vitals as a JSON object: `cpuPct`, `memUsed`, `memTotal`, `diskFree`,
/// `diskTotal` (bytes), `battery` {percent, charging}, `gpu` {name, utilPct, memUsed, memTotal}.
pub async fn now() -> Value {
    let mut v = Map::new();
    #[cfg(windows)]
    {
        if let Some(out) = run(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", WIN_PS],
        )
        .await
        {
            windows_into(&out, &mut v);
        }
        if let Some(out) = run(
            "nvidia-smi",
            &[
                "--query-gpu=name,utilization.gpu,memory.used,memory.total",
                "--format=csv,noheader,nounits",
            ],
        )
        .await
        {
            if let Some(gpu) = nvidia(&out) {
                v.insert("gpu".into(), gpu);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let (batt, top, mem, page, df) = tokio::join!(
            run("pmset", &["-g", "batt"]),
            run("top", &["-l", "2", "-n", "0", "-s", "1"]),
            run("sysctl", &["-n", "hw.memsize"]),
            run("vm_stat", &[]),
            run("df", &["-k", "/System/Volumes/Data"]),
        );
        if let Some(b) = batt.as_deref().and_then(pmset) {
            v.insert("battery".into(), b);
        }
        if let Some(cpu) = top.as_deref().and_then(top_cpu) {
            v.insert("cpuPct".into(), json!(cpu));
        }
        if let (Some(total), Some(free)) = (
            mem.and_then(|m| m.trim().parse::<u64>().ok()),
            page.as_deref().and_then(vm_free),
        ) {
            v.insert("memTotal".into(), json!(total));
            v.insert("memUsed".into(), json!(total.saturating_sub(free)));
        }
        if let Some((total, free)) = df.as_deref().and_then(df_k) {
            v.insert("diskTotal".into(), json!(total));
            v.insert("diskFree".into(), json!(free));
        }
    }
    Value::Object(v)
}

/// One line of JSON. BatteryStatus 2 is "on AC power"; 6 to 9 are charging states.
#[cfg(windows)]
const WIN_PS: &str = r#"$o=Get-CimInstance Win32_OperatingSystem; $c=(Get-CimInstance Win32_Processor|Measure-Object LoadPercentage -Average).Average; $d=Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='$env:SystemDrive'"; $b=Get-CimInstance Win32_Battery|Select-Object -First 1; [pscustomobject]@{cpu=$c;memTotalKb=$o.TotalVisibleMemorySize;memFreeKb=$o.FreePhysicalMemory;diskTotal=$d.Size;diskFree=$d.FreeSpace;battery=$b.EstimatedChargeRemaining;status=$b.BatteryStatus}|ConvertTo-Json -Compress"#;

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_into(out: &str, v: &mut Map<String, Value>) {
    let Ok(w) = serde_json::from_str::<Value>(out.trim()) else {
        return;
    };
    let n = |k: &str| w[k].as_f64();
    if let Some(cpu) = n("cpu") {
        v.insert("cpuPct".into(), json!(cpu.round() as u64));
    }
    if let (Some(total), Some(free)) = (n("memTotalKb"), n("memFreeKb")) {
        v.insert("memTotal".into(), json!(total as u64 * 1024));
        v.insert(
            "memUsed".into(),
            json!((total - free).max(0.0) as u64 * 1024),
        );
    }
    if let (Some(total), Some(free)) = (n("diskTotal"), n("diskFree")) {
        v.insert("diskTotal".into(), json!(total as u64));
        v.insert("diskFree".into(), json!(free as u64));
    }
    if let Some(p) = n("battery") {
        let charging = matches!(n("status").map(|s| s as u64), Some(2 | 6..=9));
        v.insert(
            "battery".into(),
            json!({ "percent": p as u64, "charging": charging }),
        );
    }
}

/// `nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total` (MiB), first GPU.
#[cfg_attr(not(windows), allow(dead_code))]
fn nvidia(out: &str) -> Option<Value> {
    let f: Vec<&str> = out.lines().next()?.split(',').map(str::trim).collect();
    let [name, util, used, total] = f.as_slice() else {
        return None;
    };
    let mib = |s: &str| s.parse::<u64>().ok().map(|m| m * 1024 * 1024);
    Some(json!({
        "name": name,
        "utilPct": util.parse::<u64>().ok()?,
        "memUsed": mib(used)?,
        "memTotal": mib(total)?,
    }))
}

/// `pmset -g batt`: "... 87%; charging; ..." (or "discharging", "charged", "AC attached").
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn pmset(out: &str) -> Option<Value> {
    let line = out.lines().find(|l| l.contains("InternalBattery"))?;
    let pct = line.split('%').next()?.rsplit(char::is_whitespace).next()?;
    let state = line.split(';').nth(1).map(str::trim).unwrap_or("");
    let on_ac = out.contains("'AC Power'");
    Some(json!({
        "percent": pct.parse::<u64>().ok()?,
        "charging": state == "charging" || (on_ac && state != "discharging"),
    }))
}

/// The last "CPU usage: 5.1% user, 3.4% sys, 91.5% idle" line of `top -l 2`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn top_cpu(out: &str) -> Option<u64> {
    let line = out.lines().rev().find(|l| l.starts_with("CPU usage:"))?;
    let idle: f64 = line
        .split(',')
        .find(|p| p.contains("idle"))?
        .trim()
        .split('%')
        .next()?
        .parse()
        .ok()?;
    Some((100.0 - idle).clamp(0.0, 100.0).round() as u64)
}

/// Bytes free and reclaimable by `vm_stat`: free, inactive and speculative pages.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn vm_free(out: &str) -> Option<u64> {
    let page: u64 = out
        .lines()
        .next()?
        .split("page size of ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages = |key: &str| -> u64 {
        out.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.rsplit(':').next())
            .and_then(|n| n.trim().trim_end_matches('.').parse().ok())
            .unwrap_or(0)
    };
    Some((pages("Pages free") + pages("Pages inactive") + pages("Pages speculative")) * page)
}

/// `df -k <path>`: (total, available) in bytes from the second line.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn df_k(out: &str) -> Option<(u64, u64)> {
    let f: Vec<&str> = out.lines().nth(1)?.split_whitespace().collect();
    let total: u64 = f.get(1)?.parse().ok()?;
    let avail: u64 = f.get(3)?.parse().ok()?;
    Some((total * 1024, avail * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_line_becomes_vitals() {
        let mut v = Map::new();
        windows_into(
            r#"{"cpu":12.4,"memTotalKb":33554432,"memFreeKb":16777216,"diskTotal":1000,"diskFree":400,"battery":null,"status":null}"#,
            &mut v,
        );
        assert_eq!(v["cpuPct"], 12);
        assert_eq!(v["memTotal"], 34_359_738_368u64);
        assert_eq!(v["memUsed"], 17_179_869_184u64);
        assert_eq!(v["diskFree"], 400);
        assert!(!v.contains_key("battery"), "a desktop has no battery");
    }

    #[test]
    fn nvidia_first_gpu() {
        let g = nvidia("NVIDIA GeForce RTX 4060 Ti, 7, 1200, 8188\n").unwrap();
        assert_eq!(g["utilPct"], 7);
        assert_eq!(g["memTotal"], 8188u64 * 1024 * 1024);
        assert!(nvidia("garbage").is_none());
    }

    #[test]
    fn mac_outputs_parse() {
        let batt = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=123)\t87%; discharging; 4:10 remaining present: true\n";
        assert_eq!(
            pmset(batt).unwrap(),
            json!({ "percent": 87, "charging": false })
        );
        let ac = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true\n";
        assert_eq!(pmset(ac).unwrap()["charging"], true);
        let top = "CPU usage: 50.0% user, 0.0% sys, 50.0% idle\nCPU usage: 5.1% user, 3.4% sys, 91.5% idle\n";
        assert_eq!(top_cpu(top), Some(9));
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               10.\nPages active:                             99.\nPages inactive:                           5.\nPages speculative:                        1.\n";
        assert_eq!(vm_free(vm), Some(16 * 16384));
        let df = "Filesystem 1024-blocks Used Available Capacity iused ifree %iused Mounted on\n/dev/disk3s5 488245288 300000000 150000000 67% 1 2 0% /System/Volumes/Data\n";
        assert_eq!(df_k(df), Some((488_245_288 * 1024, 150_000_000 * 1024)));
    }
}
