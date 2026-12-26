//! Processor, memory and (when LibreHardwareMonitor is running, Windows only) temperatures,
//! sampled on a background thread.

use super::Keep::{self, Only, Whole};
use super::{whole, Ask, Feature, Form, Reply, Topic};
use crate::api::AppState;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use sysinfo::System;

#[derive(Debug, Clone)]
pub struct Sensor {
    pub name: String,
    pub parent: String,
    pub value: Option<f64>,
}

/// Processor and graphics temperature from LibreHardwareMonitor's sensor list.
pub fn pick_temps(sensors: &[Sensor]) -> (Option<f64>, Option<f64>) {
    let (mut cpu, mut gpu) = (None, None);
    for s in sensors {
        let (name, parent) = (s.name.to_lowercase(), s.parent.to_lowercase());
        let Some(v) = s.value.filter(|v| *v > 0.0) else { continue };
        if parent.contains("gpu") {
            if gpu.is_none() || name.contains("core") {
                gpu = Some(v);
            }
        } else if parent.contains("cpu") && ["package", "tctl", "tdie", "core"].iter().any(|k| name.contains(k)) && (cpu.is_none() || name.contains("package") || name.contains("tctl")) {
            cpu = Some(v);
        }
    }
    (cpu, gpu)
}

pub struct SystemSampler {
    snap: Mutex<Value>,
}

fn empty() -> Value {
    json!({"cpu": 0.0, "mem_used": 0, "mem_total": 0, "cpu_temp": null, "gpu_temp": null})
}

impl SystemSampler {
    /// Take one sample now, then keep sampling every `every` on a background thread.
    pub fn start(every: Duration) -> Arc<SystemSampler> {
        let me = Arc::new(SystemSampler { snap: Mutex::new(empty()) });
        let first = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let (worker, gate) = (Arc::downgrade(&me), first.clone());
        std::thread::spawn(move || {
            let mut sys = System::new().ok();
            let mut temps: (Option<f64>, Option<f64>) = (None, None);
            let mut temps_at: Option<std::time::Instant> = None;
            if let Some(s) = sys.as_mut() {
                s.refresh_cpu_usage(); // psutil's first call is the baseline too
            }
            loop {
                let Some(me) = worker.upgrade() else { return };
                if let Some(s) = sys.as_mut() {
                    s.refresh_cpu_usage();
                    s.refresh_memory();
                    if temps_at.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
                        temps_at = Some(std::time::Instant::now());
                        temps = crate::platform::temperatures();
                    }
                    let total = s.total_memory();
                    *me.snap.lock().unwrap_or_else(|e| e.into_inner()) = json!({
                        "cpu": f64::from(s.global_cpu_usage()),
                        "mem_used": total.saturating_sub(s.available_memory()),
                        "mem_total": total,
                        "cpu_temp": temps.0,
                        "gpu_temp": temps.1,
                    });
                }
                drop(me);
                *gate.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
                gate.1.notify_all();
                std::thread::sleep(every);
            }
        });
        let (lock, cv) = &*first;
        let _ = cv.wait_timeout_while(lock.lock().unwrap_or_else(|e| e.into_inner()), Duration::from_secs(5), |done| !*done);
        me
    }

    pub fn snapshot(&self) -> Value {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The processor, memory and temperatures.
pub struct Load(pub Option<Arc<SystemSampler>>);

const FOR_WEB: Keep =
    Only(&[("cpu", Whole), ("mem_used", Whole), ("mem_total", Whole), ("cpu_temp", Whole), ("gpu_temp", Whole)]);

#[async_trait]
impl Feature for Load {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic {
            for_modules: whole("this machine's load and temperature"),
            for_web: Some(Form { about: "this machine's load and temperature", reduce: |v| FOR_WEB.of(&v) }),
            live: Some(Duration::from_secs(2)),
            ..Topic::new("system", "system", Duration::from_secs(3))
        }] }
    }

    async fn read(&self, _topic: &str, _ask: &Ask<'_>, _core: &Arc<AppState>) -> Reply {
        Reply::found(self.0.as_ref().map(|s| s.snapshot()))
    }
}
