//! Opt-in Virtual Display Driver (`MttVDD`) auto-enable / auto-disable lifecycle helper.
//!
//! Enabling or disabling a PnP Display Adapter via `pnputil` requires an elevated
//! (Administrator) terminal on Windows.

use std::process::Command;
use std::time::{Duration, Instant};

use crate::parking::enumerate_monitors;

/// Parses `pnputil /enum-devices /class Display` output to locate MikeTheTech's `Virtual Display Driver` instance ID.
pub fn parse_vdd_instance_id(output: &str) -> Option<String> {
    let mut current_id: Option<String> = None;
    let mut is_vdd = false;
    let mut is_mikethetech = false;
    let mut fallback_vdd: Option<String> = None;

    let flush_block = |id: &Option<String>,
                       vdd: bool,
                       mtt: bool,
                       fallback: &mut Option<String>|
     -> Option<String> {
        if vdd {
            if let Some(inst) = id {
                if mtt {
                    return Some(inst.clone());
                }
                if fallback.is_none() {
                    *fallback = Some(inst.clone());
                }
            }
        }
        None
    };

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            if let Some(found) = flush_block(&current_id, is_vdd, is_mikethetech, &mut fallback_vdd)
            {
                return Some(found);
            }
            current_id = None;
            is_vdd = false;
            is_mikethetech = false;
            continue;
        }
        if let Some(rest) = line.strip_prefix("Instance ID:") {
            if let Some(found) = flush_block(&current_id, is_vdd, is_mikethetech, &mut fallback_vdd)
            {
                return Some(found);
            }
            current_id = Some(rest.trim().to_string());
            is_vdd = false;
            is_mikethetech = false;
        } else if let Some(rest) = line.strip_prefix("Device Description:") {
            let desc = rest.trim().to_ascii_lowercase();
            is_vdd = desc.contains("virtual display driver");
        } else if let Some(rest) = line.strip_prefix("Manufacturer Name:") {
            is_mikethetech = rest.trim().to_ascii_lowercase().contains("mikethetech");
        }
    }

    if let Some(found) = flush_block(&current_id, is_vdd, is_mikethetech, &mut fallback_vdd) {
        return Some(found);
    }
    fallback_vdd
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
    }
}
