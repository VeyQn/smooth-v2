//! Exercise real windows on a private desktop. This test never displays or switches desktops.
use desktop_bar_platform::{util::id, wins};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus, SetActiveWindow};
use windows::Win32::UI::WindowsAndMessaging::*;

#[test]
fn switches_restores_and_skips_a_hidden_dialog() {
    unsafe {
        let name = HSTRING::from(format!("DesktopBar-Test-{}", std::process::id()));
        let access = DESKTOP_READOBJECTS.0 | DESKTOP_CREATEWINDOW.0 | DESKTOP_ENUMERATE.0 | DESKTOP_WRITEOBJECTS.0;
        let desktop = CreateDesktopW(&name, PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), access, None).unwrap();
        // USER objects are destroyed on thread exit, before we close the desktop.
        let handle = desktop.0 as usize;
        let result = std::thread::spawn(move || {
            SetThreadDesktop(HDESK(handle as _)).unwrap();
            let window = |owner: Option<HWND>| {
                let style = if owner.is_some() { WS_POPUP | WS_CAPTION } else { WS_OVERLAPPEDWINDOW };
                let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("Test"), style, 0, 0, 300, 160, owner, None, None, None).unwrap();
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                h
            };
            let (a, b) = (window(None), window(None));
            let _ = SetActiveWindow(a);
            for target in [b, a, b, a] {
                check_activation(target);
            }
            let _ = ShowWindow(a, SW_MINIMIZE);
            assert!(IsIconic(a).as_bool());
            check_activation(a);

            let dialog = window(Some(a));
            let _ = SetActiveWindow(dialog);
            let _ = SetActiveWindow(b);
            let _ = ShowWindow(dialog, SW_HIDE);
            check_activation(a);
            assert!(!IsWindowVisible(dialog).as_bool());
        })
        .join();
        CloseDesktop(desktop).unwrap();
        result.unwrap();
    }
}

fn check_activation(target: HWND) {
    wins::activate(id(target));
    // Foreground is global to the input desktop. Check the private thread's
    // active and focused windows and allow time for a queued restore.
    unsafe {
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if GetActiveWindow() == target && GetFocus() == target && !IsIconic(target).as_bool() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(GetActiveWindow(), target);
        assert_eq!(GetFocus(), target);
        assert!(!IsIconic(target).as_bool());
    }
}
