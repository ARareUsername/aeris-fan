use crate::ipc;
use fan_core::{IpcRequest, IpcResponse};

pub fn print_usage() {
    println!(
        "aeris-fan — lightweight Acer Aspire A715-42G fan control

USAGE:
    aeris-fan status [--json]
    aeris-fan profile <name>
    aeris-fan <auto|quiet|gaming|max>
    aeris-fan set <cpu_pct> [gpu_pct]
    aeris-fan clear
    aeris-fan update
    aeris-fan install | uninstall
    aeris-fan --tray | --ui | --run-console | --service"
    );
}

fn expect_state(resp: IpcResponse) -> Result<fan_core::ServiceState, String> {
    match resp {
        IpcResponse::Ok {
            state: Some(st), ..
        } => Ok(st),
        IpcResponse::Ok { state: None, .. } => Err("service returned no state".into()),
        IpcResponse::Error { message } => Err(message),
    }
}

pub fn run_cli(cmd: &str, args: &[String]) -> Result<(), String> {
    match cmd {
        "status" => {
            let st = expect_state(ipc::send_request(&IpcRequest::GetState)?)?;
            if args.iter().any(|a| a == "--json") {
                let json = serde_json::to_string_pretty(&st)
                    .map_err(|e| format!("json format error: {e}"))?;
                println!("{json}");
            } else {
                let manual = if st.manual_override { " (manual)" } else { "" };
                let game = st
                    .active_game
                    .as_deref()
                    .map(|g| format!(" | game={g}"))
                    .unwrap_or_default();
                let cd = if st.cooldown_remaining_secs > 0 {
                    format!(" | cooldown={}s", st.cooldown_remaining_secs)
                } else {
                    String::new()
                };
                println!(
                    "profile={}{} | mode={:?} | target={}%/{}% | cpu={}C/{}rpm | gpu={}C/{}rpm | sys={}C | power={:?}{}{}",
                    st.active_profile,
                    manual,
                    st.mode,
                    st.target_cpu_pct,
                    st.target_gpu_pct,
                    st.sensors.cpu_temp_c,
                    st.sensors.cpu_rpm,
                    st.sensors.gpu_temp_c,
                    st.sensors.gpu_rpm,
                    st.sensors.sys_temp_c,
                    st.power_source,
                    game,
                    cd,
                );
            }
            Ok(())
        }
        "profile" => {
            let name = args
                .first()
                .ok_or_else(|| "missing profile name (e.g. aeris-fan profile gaming)".to_string())?;
            let st = expect_state(ipc::send_request(&IpcRequest::SetProfile {
                name: name.clone(),
                manual: true,
            })?)?;
            println!("active profile set to '{}' (manual)", st.active_profile);
            Ok(())
        }
        "auto" | "quiet" | "gaming" | "max" => {
            let st = expect_state(ipc::send_request(&IpcRequest::SetProfile {
                name: cmd.to_string(),
                manual: true,
            })?)?;
            println!("active profile set to '{}' (manual)", st.active_profile);
            Ok(())
        }
        "set" => {
            let cpu: u8 = args
                .first()
                .ok_or_else(|| "missing cpu_pct (e.g. aeris-fan set 60 [65])".to_string())?
                .parse()
                .map_err(|_| "cpu_pct must be 0..=100".to_string())?;
            let gpu: u8 = match args.get(1) {
                Some(s) => s
                    .parse()
                    .map_err(|_| "gpu_pct must be 0..=100".to_string())?,
                None => cpu,
            };
            if cpu > 100 || gpu > 100 {
                return Err("fan percentages must be 0..=100".into());
            }
            let _ = expect_state(ipc::send_request(&IpcRequest::SetManualSpeed {
                cpu_pct: cpu,
                gpu_pct: gpu,
            })?)?;
            println!("manual speed set to CPU={cpu}% GPU={gpu}%");
            Ok(())
        }
        "clear" => {
            let _ = expect_state(ipc::send_request(&IpcRequest::ClearManualOverride)?)?;
            println!("manual override cleared");
            Ok(())
        }
        "update" => {
            println!("Checking for updates (current: v{})...", crate::updater::CURRENT_VERSION);
            match crate::updater::check_latest()? {
                crate::updater::UpdateCheck::UpToDate => {
                    println!("aeris-fan is up to date.");
                    Ok(())
                }
                crate::updater::UpdateCheck::Available(rel) => {
                    println!("Downloading {}...", rel.tag);
                    crate::updater::download_and_install(&rel)?;
                    println!("Updated to {}.", rel.tag);
                    Ok(())
                }
            }
        }
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown command '{other}' (run with --help)")),
    }
}
