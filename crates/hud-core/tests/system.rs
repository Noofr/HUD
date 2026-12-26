use hud_core::features::system::{pick_temps, Sensor, SystemSampler};
use std::time::Duration;

fn s(name: &str, parent: &str, v: f64) -> Sensor {
    Sensor { name: name.into(), parent: parent.into(), value: Some(v) }
}

#[test]
fn pick_temps_prefers_package_and_gpu_core() {
    let sensors = vec![
        s("Core #1", "/intelcpu/0", 50.0),
        s("CPU Package", "/intelcpu/0", 61.0),
        s("GPU Hot Spot", "/gpu-nvidia/0", 70.0),
        s("GPU Core", "/gpu-nvidia/0", 65.0),
        s("Core", "/intelcpu/0", -3.0),
        Sensor { name: "Core".into(), parent: "/intelcpu/0".into(), value: None },
    ];
    assert_eq!(pick_temps(&sensors), (Some(61.0), Some(65.0)));
    assert_eq!(pick_temps(&[]), (None, None));
}

#[test]
fn snapshot_shape() {
    let sampler = SystemSampler::start(Duration::from_secs(60));
    let v = sampler.snapshot();
    for k in ["cpu", "mem_used", "mem_total", "cpu_temp", "gpu_temp"] {
        assert!(v.get(k).is_some(), "missing {k}");
    }
    assert!(v["mem_total"].as_u64().unwrap() > 0);
}
