use crate::{now, store::*};
use serde::{Deserialize, Serialize};
use std::{
    os::windows::process::CommandExt, process::Command, ptr, sync::mpsc, thread, time::Duration,
};
use windows_sys::Win32::{
    Foundation::FILETIME,
    NetworkManagement::IpHelper::*,
    System::{SystemInformation::*, Threading::GetSystemTimes},
};

pub const NAMES: [&str; 6] = [
    "CPU 사용률",
    "CPU 온도",
    "GPU 사용률",
    "GPU 온도",
    "RAM 사용률",
    "VRAM 사용률",
];
pub const KEYS: [&str; 6] = [
    "cpuUsage",
    "cpuTemp",
    "gpuUsage",
    "gpuTemp",
    "ramUsage",
    "vramUsage",
];
pub fn max(i: usize) -> i32 {
    if matches!(i, 1 | 3) {
        130
    } else {
        100
    }
}
pub fn unit(i: usize) -> &'static str {
    if max(i) > 100 {
        "°C"
    } else {
        "%"
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Sample {
    pub at: i64,
    pub values: [Option<f32>; 8],
    pub rates: [f64; 2],
    pub ram: [f32; 2],
    pub vram: [f32; 2],
}
impl Sample {
    pub fn val(&self, i: usize) -> Option<f32> {
        if (-2000..=15000).contains(&(now() - self.at)) {
            self.values[i]
        } else {
            None
        }
    }
    pub fn fmt(&self, i: usize) -> String {
        self.val(i).map_or("—".into(), |v| {
            format!("{v:.0}{}", if i >= 6 { "°C" } else { unit(i) })
        })
    }
}
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Metrics {
    pub samples: Vec<Sample>,
    pub active: [bool; 6],
    last: [i64; 6],
    pub events: Vec<String>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Rule {
    pub threshold: i32,
    pub enabled: bool,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub metrics: std::collections::BTreeMap<String, Rule>,
    pub cooldown_seconds: i32,
    pub hysteresis: i32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            metrics: KEYS
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    (
                        k.to_string(),
                        Rule {
                            enabled: false,
                            threshold: if max(i) > 100 { 85 } else { 90 },
                        },
                    )
                })
                .collect(),
            cooldown_seconds: 300,
            hysteresis: 5,
        }
    }
}
impl Metrics {
    pub fn push(&mut self, s: Sample, rules: &Settings) {
        self.samples
            .retain(|x| (0..=600000).contains(&(s.at - x.at)));
        for (i, k) in KEYS.iter().enumerate() {
            let r = &rules.metrics[*k];
            if !r.enabled {
                self.active[i] = false;
                continue;
            }
            let Some(v) = s.values[i] else { continue };
            if v <= (r.threshold - rules.hysteresis).max(0) as f32 {
                self.active[i] = false
            }
            if !self.active[i] && v >= r.threshold as f32 {
                self.active[i] = true;
                if s.at - self.last[i] >= rules.cooldown_seconds as i64 * 1000
                    || s.at < self.last[i]
                {
                    self.last[i] = s.at;
                    self.events.insert(
                        0,
                        format!(
                            "{}    {}    {v:.0}{}    ·    기준 {}{}",
                            crate::time(s.at),
                            NAMES[i],
                            unit(i),
                            r.threshold,
                            unit(i)
                        ),
                    );
                    self.events.truncate(30);
                }
            }
        }
        self.samples.push(s);
        if self.samples.len() > 201 {
            self.samples.remove(0);
        }
    }
}
pub(crate) fn raw() -> [u64; 4] {
    unsafe {
        let mut idle = FILETIME::default();
        let mut k = idle;
        let mut u = idle;
        GetSystemTimes(&mut idle, &mut k, &mut u);
        let num = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64;
        let mut a = [num(idle), num(k) + num(u), 0, 0];
        let mut table = ptr::null_mut();
        if GetIfTable2(&mut table) == 0 {
            for row in
                std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
            {
                if row.Type != 24 {
                    a[2] += row.InOctets;
                    a[3] += row.OutOctets;
                }
            }
            FreeMibTable(table.cast());
        }
        a
    }
}
pub fn rate(v: f64) -> String {
    if v >= 1048576. {
        format!("{:.1} MB/s", v / 1048576.)
    } else if v >= 1024. {
        format!("{:.0} KB/s", v / 1024.)
    } else {
        format!("{v:.0} B/s")
    }
}
fn gpu() -> Option<[f32; 4]> {
    let output = Command::new(crate::sys("nvidia-smi.exe"))
        .creation_flags(0x08000000)
        .args([
            "--id=0",
            "--query-gpu=utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    let csv = String::from_utf8(output.stdout).ok()?;
    csv.trim()
        .split(',')
        .map(|n| n.trim().parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}
pub fn start() -> mpsc::Receiver<Sample> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut prev = raw();
        let mut last = now();
        thread::sleep(Duration::from_millis(240));
        loop {
            let g = gpu();
            let at = now();
            let mut s = Sample {
                at,
                ..Default::default()
            };
            let a = raw();
            let d = |i: usize| a[i].saturating_sub(prev[i]) as f64;
            if d(1) > 0. {
                s.values[0] = Some((100. * (1. - d(0) / d(1))).clamp(0., 100.) as f32)
            }
            if at > last {
                s.rates = [d(2), d(3)].map(|v| v * 1000. / (at - last) as f64)
            }
            prev = a;
            last = at;
            let mut mem = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
                s.ram = [mem.ullTotalPhys - mem.ullAvailPhys, mem.ullTotalPhys]
                    .map(|v| v as f32 / 1073741824.);
                s.values[4] = Some(s.ram[0] * 100. / s.ram[1]);
            }
            if let Some(data) = get::<serde_json::Value>(legacy().join("hardware.json")) {
                if (-2000..=15000).contains(&(at - data["sampledAt"].as_i64().unwrap_or(0))) {
                    for h in data["Children"].as_array().into_iter().flatten() {
                        let idx = match h["Text"].as_str().unwrap_or("") {
                            "Core (Tctl/Tdie)" | "CPU Package" => 1,
                            "GPU Core" => 3,
                            "GPU Hot Spot" => 6,
                            "GPU Memory Junction" => 7,
                            _ => continue,
                        };
                        s.values[idx] = h["RawValue"]
                            .as_f64()
                            .filter(|v| (0.0..=130.0).contains(v))
                            .map(|v| v as f32);
                    }
                }
            }
            if let Some([u, m, t, c]) = g {
                s.vram = [m / 1024., t / 1024.];
                s.values[2] = Some(u.clamp(0., 100.));
                if t > 0. {
                    s.values[5] = Some((m * 100. / t).clamp(0., 100.))
                }
                if (0.0..=130.).contains(&c) {
                    s.values[3] = Some(c)
                }
            }
            if tx.send(s).is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(2950));
        }
    });
    rx
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latch() {
        let mut cfg = Settings::default();
        cfg.metrics.get_mut("cpuUsage").unwrap().enabled = true;
        let mut m = Metrics::default();
        for (i, v) in [92., 87., 91., 83., 91.].into_iter().enumerate() {
            let mut s = Sample {
                at: 500000 + i as i64 * 3000,
                ..Default::default()
            };
            s.values[0] = Some(v);
            m.push(s, &cfg);
        }
        assert!(m.active[0]);
        assert_eq!(m.events.len(), 1);
        m.push(
            Sample {
                at: 1200000,
                ..Default::default()
            },
            &cfg,
        );
        assert_eq!(m.samples.len(), 1);
    }
}
