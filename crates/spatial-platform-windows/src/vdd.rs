//! Virtual Display Driver (`MttVDD`) discovery, zero-Admin display extend/collapse,
//! and opt-in PnP device enable/disable lifecycle helpers.

use std::process::Command;
use std::time::{Duration, Instant};

use crate::parking::enumerate_monitors;

const DISPLAY_SWITCH_EXE: &str = r"C:\Windows\System32\DisplaySwitch.exe";

#[derive(Debug, Default)]
struct DisplayDeviceBlock {
    instance_id: Option<String>,
    is_vdd: bool,
    is_mikethetech: bool,
    is_started: bool,
}

fn scan_pnputil_display_blocks(output: &str) -> Vec<DisplayDeviceBlock> {
    let mut blocks = Vec::new();
    let mut cur = DisplayDeviceBlock::default();

    let flush = |b: &mut DisplayDeviceBlock, out: &mut Vec<DisplayDeviceBlock>| {
        if b.instance_id.is_some() || b.is_vdd {
            out.push(std::mem::take(b));
        }
    };

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            flush(&mut cur, &mut blocks);
            continue;
        }
        if let Some(rest) = line.strip_prefix("Instance ID:") {
            flush(&mut cur, &mut blocks);
            cur.instance_id = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("Device Description:") {
            cur.is_vdd = rest.trim().to_ascii_lowercase().contains("virtual display driver");
        } else if let Some(rest) = line.strip_prefix("Manufacturer Name:") {
            cur.is_mikethetech = rest.trim().to_ascii_lowercase().contains("mikethetech");
        } else if let Some(rest) = line.strip_prefix("Status:") {
            cur.is_started = rest.trim().eq_ignore_ascii_case("started");
        }
    }
    flush(&mut cur, &mut blocks);
    blocks
}

/// Parses `pnputil /enum-devices /class Display` output to locate MikeTheTech's `Virtual Display Driver` instance ID.
pub fn parse_vdd_instance_id(output: &str) -> Option<String> {
    let blocks = scan_pnputil_display_blocks(output);
    blocks
        .iter()
        .find(|b| b.is_vdd && b.is_mikethetech)
        .or_else(|| blocks.iter().find(|b| b.is_vdd))
        .and_then(|b| b.instance_id.clone())
}

/// Returns `true` if `pnputil /enum-devices /class Display` reports a started `Virtual Display Driver`.
pub fn has_started_vdd_in_pnputil_output(output: &str) -> bool {
    scan_pnputil_display_blocks(output)
        .into_iter()
        .any(|b| b.is_vdd && b.is_started)
}

/// Returns `true` when the OS currently has a `Virtual Display Driver` PnP device in `Started` state.
pub fn has_started_virtual_display_driver() -> bool {
    let Ok(output) = Command::new("pnputil")
        .args(["/enum-devices", "/class", "Display"])
        .output()
    else {
        return false;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    has_started_vdd_in_pnputil_output(&stdout)
}

/// Automatically extends Windows onto an installed/Started Virtual Display Driver via
/// `DisplaySwitch.exe /extend` (requires NO Administrator privileges).
///
/// Returns `Ok(true)` if this call switched Windows from 1 monitor to >= 2 monitors (meaning
/// `spatial-app` should collapse back to primary on exit), or `Ok(false)` if already multi-monitor
/// or no started VDD is present.
pub fn extend_to_virtual_display() -> Result<bool, String> {
    if enumerate_monitors().len() >= 2 {
        return Ok(false);
    }
    if !has_started_virtual_display_driver() {
        return Ok(false);
    }

    let status = Command::new(DISPLAY_SWITCH_EXE)
        .arg("/extend")
        .status()
        .map_err(|e| format!("Failed to invoke DisplaySwitch.exe /extend: {e}"))?;
    if !status.success() {
        return Err(format!("DisplaySwitch.exe /extend exited with {status}"));
    }

    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if enumerate_monitors().len() >= 2 {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(false)
}

/// Collapses the Windows desktop back to Primary Monitor 1 (`PC screen only`) via
/// `DisplaySwitch.exe /internal` (requires NO Administrator privileges).
pub fn collapse_to_primary_display() -> Result<(), String> {
    let status = Command::new(DISPLAY_SWITCH_EXE)
        .arg("/internal")
        .status()
        .map_err(|e| format!("Failed to invoke DisplaySwitch.exe /internal: {e}"))?;
    if !status.success() {
        return Err(format!("DisplaySwitch.exe /internal exited with {status}"));
    }
    Ok(())
}

/// Discovers the installed `Virtual Display Driver` PnP instance ID via `pnputil`.
pub fn find_vdd_instance_id() -> Result<String, String> {
    let output = Command::new("pnputil")
        .args(["/enum-devices", "/class", "Display"])
        .output()
        .map_err(|e| format!("Failed to invoke pnputil: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_vdd_instance_id(&stdout).ok_or_else(|| {
        "No 'Virtual Display Driver' PnP device found via pnputil /enum-devices /class Display"
            .to_string()
    })
}

/// Enables the Virtual Display Driver via `pnputil /enable-device` (requires Admin privileges)
/// and waits up to 2.5 seconds for a non-primary monitor to become active.
pub fn enable_virtual_display() -> Result<String, String> {
    let instance_id = find_vdd_instance_id()?;
    let output = Command::new("pnputil")
        .args(["/enable-device", &instance_id])
        .output()
        .map_err(|e| format!("Failed to invoke pnputil /enable-device: {e}"))?;

    if !output.status.success() {
        let msg = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "pnputil /enable-device {} failed (run from an Administrator terminal): {} {}",
            instance_id,
            msg.trim(),
            err.trim()
        ));
    }

    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if enumerate_monitors().iter().any(|m| !m.is_primary) {
            return Ok(instance_id);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(instance_id)
}

/// Disables the Virtual Display Driver via `pnputil /disable-device` (requires Admin privileges).
pub fn disable_virtual_display(instance_id: &str) -> Result<(), String> {
    if instance_id.trim().is_empty() {
        return Ok(());
    }
    let output = Command::new("pnputil")
        .args(["/disable-device", instance_id.trim()])
        .output()
        .map_err(|e| format!("Failed to invoke pnputil /disable-device: {e}"))?;
    if !output.status.success() {
        let msg = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "pnputil /disable-device {} failed: {} {}",
            instance_id,
            msg.trim(),
            err.trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mikethetech_vdd_instance_id_from_pnputil_output() {
        let sample = "\
Microsoft PnP Utility

Instance ID:                ROOT\\DISPLAY\\0000
Device Description:         Parsec Virtual Display Adapter
Class Name:                 Display
Manufacturer Name:          Parsec Cloud, Inc.
Status:                     Started

Instance ID:                ROOT\\DISPLAY\\0001
Device Description:         Virtual Display Driver
Class Name:                 Display
Manufacturer Name:          MikeTheTech
Status:                     Disabled

Instance ID:                PCI\\VEN_10DE&DEV_1F15\\4&1039f2f3
Device Description:         NVIDIA GeForce RTX 2060
Manufacturer Name:          NVIDIA
Status:                     Started
";
        assert_eq!(
            parse_vdd_instance_id(sample),
            Some(r"ROOT\DISPLAY\0001".to_string())
        );
        assert!(!has_started_vdd_in_pnputil_output(sample));

        let started_sample = sample.replace("Status:                     Disabled", "Status:                     Started");
        assert!(has_started_vdd_in_pnputil_output(&started_sample));
    }
}
