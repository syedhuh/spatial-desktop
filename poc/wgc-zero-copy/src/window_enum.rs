use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindowVisible,
};

/// Metadata describing a visible top-level Win32 window eligible for WGC capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedWindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub width: i32,
    pub height: i32,
}

const EXCLUDED_TITLES: &[&str] = &[
    "Program Manager",
    "Windows Input Experience",
    "Default IME",
    "MSCTFIME UI",
];

const PREFERRED_APP_SUBSTRINGS: &[&str] = &[
    "Visual Studio Code",
    "Vivaldi",
    "Chrome",
    "Edge",
    "Firefox",
    "Windows Terminal",
    "PowerShell",
    "Notepad",
];

/// Detects terminal/console windows whose title echoes our own launch command (e.g. `cmd.exe - cargo run -- --window "Vivaldi"`).
fn is_launcher_console_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    lower.contains("poc-wgc-zero-copy")
        || lower.contains("--window")
        || lower.contains("--backend")
}

/// Enumerates visible, non-minimized, non-cloaked top-level desktop windows with size >= 120x80.
pub fn enumerate_capturable_windows() -> Vec<CapturedWindowInfo> {
    let mut results: Vec<CapturedWindowInfo> = Vec::new();
    let ptr = &mut results as *mut Vec<CapturedWindowInfo> as isize;
    unsafe {
        let _ = EnumWindows(Some(enum_window_proc), LPARAM(ptr));
    }
    results
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<CapturedWindowInfo>);

    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }

    let mut cloaked: u32 = 0;
    let hr_cloak = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    if hr_cloak.is_ok() && cloaked != 0 {
        return BOOL(1);
    }

    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }

    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..copied as usize])
        .trim()
        .to_string();
    if title.is_empty() || EXCLUDED_TITLES.iter().any(|&ex| title == ex) {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return BOOL(1);
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width < 120 || height < 80 {
        return BOOL(1);
    }

    out.push(CapturedWindowInfo {
        hwnd: hwnd.0,
        title,
        width,
        height,
    });
    BOOL(1)
}

/// Picks the best window to capture, excluding `exclude_hwnd` (e.g. our own POC window).
///
/// If `query` is provided, returns the first case-insensitive substring match on `title`.
/// Otherwise prefers well-known desktop apps before falling back to the largest-area window.
pub fn select_window(
    windows: &[CapturedWindowInfo],
    query: Option<&str>,
    exclude_hwnd: Option<isize>,
) -> Option<CapturedWindowInfo> {
    let candidates: Vec<&CapturedWindowInfo> = windows
        .iter()
        .filter(|w| Some(w.hwnd) != exclude_hwnd)
        .collect();

    if let Some(q) = query {
        let q_lower = q.to_ascii_lowercase();
        if let Some(found) = candidates
            .iter()
            .find(|w| !is_launcher_console_title(&w.title) && w.title.to_ascii_lowercase().contains(&q_lower))
        {
            return Some((*found).clone());
        }
        if let Some(found) = candidates
            .iter()
            .find(|w| w.title.to_ascii_lowercase().contains(&q_lower))
        {
            return Some((*found).clone());
        }
        return None;
    }

    for preferred in PREFERRED_APP_SUBSTRINGS {
        let pref_lower = preferred.to_ascii_lowercase();
        if let Some(found) = candidates.iter().find(|w| {
            !is_launcher_console_title(&w.title) && w.title.to_ascii_lowercase().contains(&pref_lower)
        }) {
            return Some((*found).clone());
        }
    }

    candidates
        .iter()
        .filter(|w| !is_launcher_console_title(&w.title))
        .max_by_key(|w| (w.width.max(0) as i64) * (w.height.max(0) as i64))
        .or_else(|| {
            candidates
                .iter()
                .max_by_key(|w| (w.width.max(0) as i64) * (w.height.max(0) as i64))
        })
        .map(|w| (*w).clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_win(hwnd: isize, title: &str, width: i32, height: i32) -> CapturedWindowInfo {
        CapturedWindowInfo {
            hwnd,
            title: title.to_string(),
            width,
            height,
        }
    }

    #[test]
    fn select_window_excludes_self_and_matches_case_insensitively() {
        let wins = vec![
            mock_win(10, "POC-01 Zero-Copy WGC Benchmark", 1280, 720),
            mock_win(20, "main.rs - spatial-desktop - Visual Studio Code", 1920, 1080),
            mock_win(30, "YouTube - Google Chrome", 1600, 900),
        ];

        let picked = select_window(&wins, Some("chrome"), Some(10));
        assert_eq!(picked.as_ref().map(|w| w.hwnd), Some(30));

        // Searching for our own window when excluded must return None.
        let excluded = select_window(&wins, Some("poc-01"), Some(10));
        assert!(excluded.is_none());
    }

    #[test]
    fn select_window_prefers_known_app_or_largest() {
        let with_preferred = vec![
            mock_win(1, "Background Utility", 1920, 1080),
            mock_win(2, "Untitled - Notepad", 800, 600),
        ];
        assert_eq!(
            select_window(&with_preferred, None, None).map(|w| w.hwnd),
            Some(2)
        );

        let fallback_only = vec![
            mock_win(1, "Small Tool", 400, 300),
            mock_win(2, "Large Viewport", 1600, 900),
        ];
        assert_eq!(
            select_window(&fallback_only, None, None).map(|w| w.hwnd),
            Some(2)
        );
    }

    #[test]
    fn select_window_skips_launcher_cmd_matching_query() {
        let wins = vec![
            mock_win(1, r#"C:\Windows\System32\cmd.exe - cargo run --release -- --backend dx12 --window "Vivaldi""#, 1115, 628),
            mock_win(2, "YouTube - Vivaldi", 1920, 1080),
        ];
        let picked = select_window(&wins, Some("Vivaldi"), Some(99));
        assert_eq!(picked.as_ref().map(|w| w.hwnd), Some(2));
    }
}
