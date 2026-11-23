//! Atomic window-park recovery journal (`active_windows.json`) and watchdog restoration (`P4-02`).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};

use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, WAIT_OBJECT_0};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsIconic, IsWindow, IsZoomed, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOP,
    SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MAXIMIZE, SW_RESTORE,
};

/// Original OS geometry and state of a parked Win32 window before moving it into 3D hosting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParkedWindowRecord {
    pub hwnd: isize,
    pub orig_left: i32,
    pub orig_top: i32,
    pub orig_width: i32,
    pub orig_height: i32,
    pub was_maximized: bool,
    pub title: String,
}

static RECOVERY_JOURNAL_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static INSTALL_HOOKS_ONCE: Once = Once::new();

/// Returns the default per-user recovery journal path (`%LOCALAPPDATA%\spatial-desktop\active_windows.json`).
pub fn default_journal_path() -> PathBuf {
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join("spatial-desktop")
                .join("active_windows.json");
        }
    }
    std::env::temp_dir()
        .join("spatial-desktop")
        .join("active_windows.json")
}

/// Atomically persists the parked window journal (`active_windows.json`), or removes it if empty.
pub fn write_journal_atomic(path: &Path, records: &[ParkedWindowRecord]) -> Result<(), String> {
    if records.is_empty() {
        if path.exists() {
            fs::remove_file(path)
                .map_err(|e| format!("remove empty journal {}: {e}", path.display()))?;
        }
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create journal dir {}: {e}", parent.display()))?;
    }

    let tmp_path = path.with_extension("json.tmp");
    let json = serialize_journal(records);
    {
        let mut file = File::create(&tmp_path)
            .map_err(|e| format!("create temp journal {}: {e}", tmp_path.display()))?;
        file.write_all(json.as_bytes())
            .map_err(|e| format!("write temp journal {}: {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("fsync temp journal {}: {e}", tmp_path.display()))?;
    }

    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp_path, path)
        .map_err(|e| format!("rename temp journal -> {}: {e}", path.display()))?;
    Ok(())
}

/// Reads all parked window records from `path` if it exists.
pub fn read_journal(path: &Path) -> Result<Vec<ParkedWindowRecord>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let contents =
        fs::read_to_string(path).map_err(|e| format!("read journal {}: {e}", path.display()))?;
    parse_journal(&contents)
}

/// Restores a single Win32 window to its pre-parked monitor coordinates and state.
pub fn restore_window_record(rec: &ParkedWindowRecord, bring_to_front: bool) -> bool {
    let hwnd = HWND(rec.hwnd);
    if !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }

    if unsafe { IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() } {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }

    // For previously maximized windows, restore the normal frame strictly inside the primary
    // monitor bounds (avoiding `-8, -8` border overlap) before re-maximizing so DWM/Win32
    // unequivocally places the maximized window back on Monitor 1.
    let (target_left, target_top, target_w, target_h) = if rec.was_maximized {
        (
            rec.orig_left.max(0) + 40,
            rec.orig_top.max(0) + 40,
            rec.orig_width.clamp(640, 1280),
            rec.orig_height.clamp(480, 800),
        )
    } else {
        (
            rec.orig_left,
            rec.orig_top,
            rec.orig_width.max(160),
            rec.orig_height.max(100),
        )
    };

    let mut flags = SWP_SHOWWINDOW;
    let insert_after = if bring_to_front {
        HWND_TOP
    } else {
        flags |= SWP_NOZORDER | SWP_NOACTIVATE;
        HWND::default()
    };

    let ok = unsafe {
        SetWindowPos(
            hwnd,
            insert_after,
            target_left,
            target_top,
            target_w,
            target_h,
            flags,
        )
    }
    .is_ok();

    // Two-pass SetWindowPos handles cross-monitor DPI scaling transitions reliably.
    if ok {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                insert_after,
                target_left,
                target_top,
                target_w,
                target_h,
                flags,
            );
        }
    }

    if rec.was_maximized {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }

    if bring_to_front {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }

    ok
}

/// Restores all windows recorded in `path` back onto Monitor 1 and clears the journal file.
pub fn restore_all_from_journal(path: &Path) -> usize {
    let Ok(records) = read_journal(path) else {
        return 0;
    };
    let mut restored = 0usize;
    for rec in &records {
        if restore_window_record(rec, false) {
            restored += 1;
        }
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    let tmp = path.with_extension("json.tmp");
    if tmp.exists() {
        let _ = fs::remove_file(tmp);
    }
    restored
}

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
    if let Ok(guard) = RECOVERY_JOURNAL_PATH.lock() {
        if let Some(ref path) = *guard {
            let count = restore_all_from_journal(path);
            if count > 0 {
                eprintln!("[spatial-platform-windows] Ctrl handler restored {count} window(s).");
            }
        }
    }
    // Return FALSE (0) so Windows continues normal process shutdown after restoring windows.
    BOOL(0)
}

/// Installs panic and console-control hooks so crashes or Ctrl+C restore parked windows immediately.
pub fn install_inprocess_recovery_hooks(journal_path: PathBuf) {
    if let Ok(mut guard) = RECOVERY_JOURNAL_PATH.lock() {
        *guard = Some(journal_path);
    }

    INSTALL_HOOKS_ONCE.call_once(|| {
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic_info| {
            if let Ok(guard) = RECOVERY_JOURNAL_PATH.lock() {
                if let Some(ref path) = *guard {
                    let count = restore_all_from_journal(path);
                    if count > 0 {
                        eprintln!(
                            "[spatial-platform-windows] Panic hook restored {count} parked window(s)."
                        );
                    }
                }
            }
            prev_hook(panic_info);
        }));

        unsafe {
            let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
        }
    });
}

/// Out-of-process watchdog entry point: blocks at 0% CPU until `parent_pid` terminates,
/// then restores any windows still remaining in `journal_path` (e.g. after Task Manager kill).
pub fn run_watchdog_until_parent_exits(parent_pid: u32, journal_path: &Path) -> usize {
    if let Ok(handle) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) } {
        let wait_res = unsafe { WaitForSingleObject(handle, INFINITE) };
        unsafe {
            let _ = CloseHandle(handle);
        }
        let _ = wait_res == WAIT_OBJECT_0;
    }
    restore_all_from_journal(journal_path)
}

/// Serializes parked window records to clean JSON without external crate dependencies.
pub fn serialize_journal(records: &[ParkedWindowRecord]) -> String {
    let mut out = String::from("{\n  \"version\": 1,\n  \"windows\": [\n");
    for (idx, rec) in records.iter().enumerate() {
        out.push_str("    {\n");
        out.push_str(&format!("      \"hwnd\": {},\n", rec.hwnd));
        out.push_str(&format!("      \"orig_left\": {},\n", rec.orig_left));
        out.push_str(&format!("      \"orig_top\": {},\n", rec.orig_top));
        out.push_str(&format!("      \"orig_width\": {},\n", rec.orig_width));
        out.push_str(&format!("      \"orig_height\": {},\n", rec.orig_height));
        out.push_str(&format!("      \"was_maximized\": {},\n", rec.was_maximized));
        out.push_str("      \"title\": \"");
        push_json_escaped(&mut out, &rec.title);
        out.push_str("\"\n    }");
        if idx + 1 < records.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ]\n}\n");
    out
}

/// Parses a recovery journal JSON string emitted by [`serialize_journal`].
pub fn parse_journal(input: &str) -> Result<Vec<ParkedWindowRecord>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let arr_start = trimmed
        .find("\"windows\"")
        .and_then(|pos| trimmed[pos..].find('[').map(|rel| pos + rel))
        .ok_or_else(|| "journal missing \"windows\" array".to_string())?;

    let bytes = trimmed.as_bytes();
    let mut idx = arr_start + 1;
    let mut records = Vec::new();

    while idx < bytes.len() {
        skip_ws(bytes, &mut idx);
        if idx >= bytes.len() {
            break;
        }
        match bytes[idx] {
            b']' => break,
            b',' => {
                idx += 1;
            }
            b'{' => {
                let obj_end = find_object_end(trimmed, idx)?;
                let obj_slice = &trimmed[idx..=obj_end];
                records.push(parse_record_object(obj_slice)?);
                idx = obj_end + 1;
            }
            other => {
                return Err(format!(
                    "unexpected byte '{}' in windows array",
                    other as char
                ));
            }
        }
    }

    Ok(records)
}

fn push_json_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
}

fn skip_ws(bytes: &[u8], idx: &mut usize) {
    while *idx < bytes.len() && bytes[*idx].is_ascii_whitespace() {
        *idx += 1;
    }
}

fn find_object_end(s: &str, start: usize) -> Result<usize, String> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;

    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(i);
                }
            }
            _ => {}
        }
    }
    Err("unterminated JSON object in journal".to_string())
}

fn parse_record_object(obj: &str) -> Result<ParkedWindowRecord, String> {
    let mut hwnd: Option<isize> = None;
    let mut orig_left: Option<i32> = None;
    let mut orig_top: Option<i32> = None;
    let mut orig_width: Option<i32> = None;
    let mut orig_height: Option<i32> = None;
    let mut was_maximized: Option<bool> = None;
    let mut title: Option<String> = None;

    let bytes = obj.as_bytes();
    let mut idx = 1usize; // skip '{'

    while idx < bytes.len() {
        skip_ws(bytes, &mut idx);
        if idx >= bytes.len() || bytes[idx] == b'}' {
            break;
        }
        if bytes[idx] == b',' {
            idx += 1;
            continue;
        }
        let (key, next_idx) = parse_json_string(obj, idx)?;
        idx = next_idx;
        skip_ws(bytes, &mut idx);
        if idx >= bytes.len() || bytes[idx] != b':' {
            return Err(format!("expected ':' after key '{key}'"));
        }
        idx += 1;
        skip_ws(bytes, &mut idx);

        match key.as_str() {
            "hwnd" => {
                let (v, n) = parse_json_int(obj, idx)?;
                hwnd = Some(v as isize);
                idx = n;
            }
            "orig_left" => {
                let (v, n) = parse_json_int(obj, idx)?;
                orig_left = Some(v as i32);
                idx = n;
            }
            "orig_top" => {
                let (v, n) = parse_json_int(obj, idx)?;
                orig_top = Some(v as i32);
                idx = n;
            }
            "orig_width" => {
                let (v, n) = parse_json_int(obj, idx)?;
                orig_width = Some(v as i32);
                idx = n;
            }
            "orig_height" => {
                let (v, n) = parse_json_int(obj, idx)?;
                orig_height = Some(v as i32);
                idx = n;
            }
            "was_maximized" => {
                if obj[idx..].starts_with("true") {
                    was_maximized = Some(true);
                    idx += 4;
                } else if obj[idx..].starts_with("false") {
                    was_maximized = Some(false);
                    idx += 5;
                } else {
                    return Err("invalid boolean for was_maximized".to_string());
                }
            }
            "title" => {
                let (s, n) = parse_json_string(obj, idx)?;
                title = Some(s);
                idx = n;
            }
            other => {
                return Err(format!("unknown field '{other}' in journal record"));
            }
        }
    }

    Ok(ParkedWindowRecord {
        hwnd: hwnd.ok_or_else(|| "missing hwnd".to_string())?,
        orig_left: orig_left.ok_or_else(|| "missing orig_left".to_string())?,
        orig_top: orig_top.ok_or_else(|| "missing orig_top".to_string())?,
        orig_width: orig_width.ok_or_else(|| "missing orig_width".to_string())?,
        orig_height: orig_height.ok_or_else(|| "missing orig_height".to_string())?,
        was_maximized: was_maximized.unwrap_or(false),
        title: title.unwrap_or_default(),
    })
}

fn parse_json_int(s: &str, start: usize) -> Result<(i64, usize), String> {
    let bytes = s.as_bytes();
    let mut end = start;
    if end < bytes.len() && bytes[end] == b'-' {
        end += 1;
    }
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    let val = s[start..end]
        .parse::<i64>()
        .map_err(|e| format!("parse integer '{}': {e}", &s[start..end]))?;
    Ok((val, end))
}

fn parse_json_string(s: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = s.as_bytes();
    if start >= bytes.len() || bytes[start] != b'"' {
        return Err("expected opening quote for string".to_string());
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < s.len() {
        let ch = s[i..].chars().next().ok_or_else(|| "EOF in string".to_string())?;
        i += ch.len_utf8();
        match ch {
            '"' => return Ok((out, i)),
            '\\' => {
                let esc = s[i..]
                    .chars()
                    .next()
                    .ok_or_else(|| "unterminated escape".to_string())?;
                i += esc.len_utf8();
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        if i + 4 > s.len() {
                            return Err("short \\uXXXX escape".to_string());
                        }
                        let hex = &s[i..i + 4];
                        let code = u32::from_str_radix(hex, 16)
                            .map_err(|_| format!("invalid hex \\u{hex}"))?;
                        if let Some(decoded) = char::from_u32(code) {
                            out.push(decoded);
                        }
                        i += 4;
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    Err("unterminated JSON string".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_serialization_roundtrips_special_titles_and_geometry() {
        let records = vec![
            ParkedWindowRecord {
                hwnd: 0x0012_34AB,
                orig_left: -1920,
                orig_top: 40,
                orig_width: 1280,
                orig_height: 720,
                was_maximized: true,
                title: "main.rs — \"spatial\\desktop\"\nLine2".to_string(),
            },
            ParkedWindowRecord {
                hwnd: 987654,
                orig_left: 120,
                orig_top: 80,
                orig_width: 1600,
                orig_height: 900,
                was_maximized: false,
                title: "YouTube - Vivaldi".to_string(),
            },
        ];

        let json = serialize_journal(&records);
        let parsed = parse_journal(&json).expect("journal JSON must parse cleanly");
        assert_eq!(parsed, records);
    }

    #[test]
    fn atomic_journal_write_read_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("spatial_journal_test_{}", std::process::id()));
        let path = dir.join("active_windows.json");
        let _ = fs::remove_dir_all(&dir);

        let rec = vec![ParkedWindowRecord {
            hwnd: 42,
            orig_left: 10,
            orig_top: 20,
            orig_width: 1280,
            orig_height: 720,
            was_maximized: false,
            title: "Test Window".to_string(),
        }];

        write_journal_atomic(&path, &rec).expect("write atomic journal");
        assert!(path.exists());
        assert!(!path.with_extension("json.tmp").exists());

        let loaded = read_journal(&path).expect("read back journal");
        assert_eq!(loaded, rec);

        // Writing empty slice removes the journal file cleanly.
        write_journal_atomic(&path, &[]).expect("empty journal cleanup");
        assert!(!path.exists());
        let empty = read_journal(&path).expect("missing journal reads as empty");
        assert!(empty.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
