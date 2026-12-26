//! Runs the HUD core without a window and serves the dashboard pages in `ui/`.
//! `hud-headless [--dev] [--ui <dir>]`, `--install-hook`, `--uninstall-hook`.

use hud_core::{find_ui_dir, hook_setup, run, RunOptions, Started};
use std::path::PathBuf;

const USAGE: &str = "usage: hud-headless [--dev] [--ui <dir>] | --install-hook | --uninstall-hook";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Some((code, said)) = hook_setup::cli(&argv) {
        if code == 0 {
            println!("{said}");
        } else {
            eprintln!("{said}");
        }
        std::process::exit(code);
    }
    let (mut dev, mut ui) = (false, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dev" => dev = true,
            "--ui" => ui = Some(PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!(USAGE))?)),
            _ => anyhow::bail!(USAGE),
        }
    }
    let ui_dir = ui
        .or_else(|| find_ui_dir(&std::env::current_exe().unwrap_or_default()))
        .ok_or_else(|| anyhow::anyhow!("cannot find the ui folder; pass --ui <dir> or set HUD_UI"))?;
    match run(RunOptions { dev, home: hud_core::machine::home()?, ui_dir, host: None }).await? {
        Started::AlreadyRunning => println!("HUD is already running."),
        Started::Running(h) => {
            println!("HUD{} listening on http://127.0.0.1:{}/ (token in {})", if dev { " (dev)" } else { "" }, h.port, h.paths.server_info.display());
            tokio::signal::ctrl_c().await?;
            h.shutdown().await;
        }
    }
    Ok(())
}
