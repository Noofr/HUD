//! Temperatures from LibreHardwareMonitor, when it runs.

use crate::features::system::{pick_temps, Sensor};
use serde::Deserialize;
use sysinfo::{ProcessesToUpdate, System};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Row {
    name: Option<String>,
    value: Option<f32>,
    parent: Option<String>,
}

fn running(sys: &mut System) -> bool {
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| p.name().to_string_lossy().to_lowercase().starts_with("librehardwaremonitor"))
}

/// Must run on the thread that owns the COM apartment (the sampler thread).
fn read() -> (Option<f64>, Option<f64>) {
    let go = || -> Result<(Option<f64>, Option<f64>), wmi::WMIError> {
        let con = wmi::WMIConnection::with_namespace_path("root\\LibreHardwareMonitor")?;
        let rows: Vec<Row> = con.raw_query("SELECT Name, Value, Parent FROM Sensor WHERE SensorType = 'Temperature'")?;
        let sensors: Vec<Sensor> = rows
            .into_iter()
            .map(|r| Sensor { name: r.name.unwrap_or_default(), parent: r.parent.unwrap_or_default(), value: r.value.map(f64::from) })
            .collect();
        Ok(pick_temps(&sensors))
    };
    go().unwrap_or((None, None))
}

/// Processor and graphics temperature.
pub fn temperatures() -> (Option<f64>, Option<f64>) {
    let Ok(mut sys) = System::new() else { return (None, None) };
    if running(&mut sys) {
        read()
    } else {
        (None, None)
    }
}
