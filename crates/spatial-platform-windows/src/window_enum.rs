//! Win32 visible desktop window discovery and productivity app ranking (`P4-01`).

use windows::Win32::Foundation::{BOOL, ERROR_ACCESS_DENIED, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW,
};

/// Metadata discovered for a capturable top-level Win32 application window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Win32WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub app_identifier: String,
    pub pixel_size: [u32; 2],
    pub is_elevated_or_protected: bool,
}

const EXCLUDED_TITLES: &[&str] = &[
    "Program Manager",
    "Windows Input Experience",
    "Microsoft Text Input Application",
    "Default IME",
    "MSCTFIME UI",
    "Setup",
];

const PREFERRED_APP_SUBSTRINGS: &[&str] = &[
    "Visual Studio Code",
    "Vivaldi",
    "Chrome",
    "Edge",
    "Firefox",
    "Windows Terminal",
    "PowerShell",
    "pwsh",
    "File Explorer",
    "Discord",
    "Notepad",
];

/// Returns `true` if `title` belongs to an invisible shell helper or our own CLI launcher window.
pub fn should_exclude_title(title: &str) -> bool {
    let trimmed = title.trim();
    if trimmed.is_empty() || EXCLUDED_TITLES.iter().any(|&ex| trimmed.eq_ignore_ascii_case(ex)) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("spatial-app") && (lower.contains("cargo") || lower.contains("--filter"))
}

/// Extracts a clean lowercase executable basename from a full Win32 image path.
pub fn process_basename_from_path(full_path: &str) -> String {
    full_path
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("win32.exe")
        .to_string()
}

fn query_process_image_basename(hwnd: HWND) -> (String, bool) {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return ("win32.exe".to_string(), false);
    }

    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let ok = unsafe {
                QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_FORMAT(0),
                    windows::core::PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
            };
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(handle) };
            if ok.is_ok() && len > 0 {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                return (process_basename_from_path(&path), false);
            }
            ("win32.exe".to_string(), false)
        }
        Err(err) => {
            let elevated = err.code() == ERROR_ACCESS_DENIED.to_hresult();
            ("protected.exe".to_string(), elevated)
        }
    }
}

struct EnumContext {
    exclude_hwnd: Option<isize>,
    windows: Vec<Win32WindowInfo>,
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumContext);
    if ctx.exclude_hwnd == Some(hwnd.0) {
        return BOOL(1);
    }

    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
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
    if should_exclude_title(&title) {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return BOOL(1);
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width < 160 || height < 100 {
        return BOOL(1);
    }

    let (app_identifier, is_elevated_or_protected) = query_process_image_basename(hwnd);
    ctx.windows.push(Win32WindowInfo {
        hwnd: hwnd.0,
        title,
        app_identifier,
        pixel_size: [width as u32, height as u32],
        is_elevated_or_protected,
    });
    BOOL(1)
}

/// Applies optional substring filtering, ranks productivity apps first, and truncates to `max_windows`.
pub fn rank_and_filter_windows(
    mut windows: Vec<Win32WindowInfo>,
    title_filter: Option<&str>,
    max_windows: usize,
) -> Vec<Win32WindowInfo> {
    if let Some(filter) = title_filter.map(str::trim).filter(|s| !s.is_empty()) {
        let needle = filter.to_ascii_lowercase();
        windows.retain(|w| {
            w.title.to_ascii_lowercase().contains(&needle)
                || w.app_identifier.to_ascii_lowercase().contains(&needle)
        });
    }

    windows.sort_by_key(|w| {
        let lower_title = w.title.to_ascii_lowercase();
        let lower_app = w.app_identifier.to_ascii_lowercase();
        let pref_tier = PREFERRED_APP_SUBSTRINGS
            .iter()
            .position(|p| {
                let pl = p.to_ascii_lowercase();
                lower_title.contains(&pl) || lower_app.contains(&pl)
            })
            .unwrap_or(usize::MAX);
        let area = (w.pixel_size[0] as u64).saturating_mul(w.pixel_size[1] as u64);
        (pref_tier, std::cmp::Reverse(area))
    });

    if windows.len() > max_windows {
        windows.truncate(max_windows);
    }
    windows
}

/// Enumerates visible, non-minimized, non-cloaked top-level Win32 windows eligible for 3D capture.
pub fn enumerate_capturable_windows(
    exclude_hwnd: Option<isize>,
    title_filter: Option<&str>,
    max_windows: usize,
) -> Vec<Win32WindowInfo> {
    let mut ctx = EnumContext {
        exclude_hwnd,
        windows: Vec::new(),
    };
    let ptr = &mut ctx as *mut EnumContext as isize;
    unsafe {
        let _ = EnumWindows(Some(enum_window_proc), LPARAM(ptr));
    }
    rank_and_filter_windows(ctx.windows, title_filter, max_windows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_shell_helpers_and_self_launcher_console() {
        assert!(should_exclude_title("Program Manager"));
        assert!(should_exclude_title("Microsoft Text Input Application"));
        assert!(should_exclude_title("   "));
        assert!(should_exclude_title("cmd.exe - cargo run -p spatial-app"));
        assert!(!should_exclude_title("main.rs - Visual Studio Code"));
        assert!(!should_exclude_title("YouTube - Vivaldi"));
    }

    #[test]
    fn extracts_process_basename_cleanly() {
        assert_eq!(
            process_basename_from_path(r"C:\Program Files\Vivaldi\Application\vivaldi.exe"),
            "vivaldi.exe"
        );
        assert_eq!(process_basename_from_path("code.exe"), "code.exe");
        assert_eq!(process_basename_from_path(""), "win32.exe");
    }

    #[test]
    fn ranks_preferred_apps_and_applies_filter_and_cap() {
        let input = vec![
            Win32WindowInfo {
                hwnd: 1,
                title: "Calculator".into(),
                app_identifier: "calc.exe".into(),
                pixel_size: [600, 700],
                is_elevated_or_protected: false,
            },
            Win32WindowInfo {
                hwnd: 2,
                title: "YouTube - Vivaldi".into(),
                app_identifier: "vivaldi.exe".into(),
                pixel_size: [1920, 1080],
                is_elevated_or_protected: false,
            },
            Win32WindowInfo {
                hwnd: 3,
                title: "spatial-desktop - Visual Studio Code".into(),
                app_identifier: "code.exe".into(),
                pixel_size: [1600, 900],
                is_elevated_or_protected: false,
            },
        ];

        let ranked = rank_and_filter_windows(input.clone(), None, 2);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].hwnd, 3);
        assert_eq!(ranked[1].hwnd, 2);

        let filtered = rank_and_filter_windows(input, Some("vivaldi"), 6);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].hwnd, 2);
    }
}
