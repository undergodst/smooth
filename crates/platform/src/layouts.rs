//! The keyboard layout of the window being typed in, and changing it.
use crate::util::hwnd;
use crate::Post;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Layout {
    /// `EN`, `RU`...
    pub code: String,
    /// The language as Windows calls it.
    pub name: String,
}
impl Layout {
    fn of(layout: isize) -> Layout {
        let code: String = locale(layout, LOCALE_SISO639LANGNAME).to_uppercase().chars().take(3).collect();
        Layout { code, name: locale(layout, LOCALE_SLOCALIZEDDISPLAYNAME) }
    }
}

/// The low word of a layout is its language.
fn locale(layout: isize, what: u32) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetLocaleInfoW(layout as u32 & 0xFFFF, what, Some(&mut b)) };
    String::from_utf16_lossy(&b[..(n - 1).max(0) as usize])
}

fn installed() -> Vec<isize> {
    unsafe {
        let mut v = vec![HKL::default(); GetKeyboardLayoutList(None).max(0) as usize];
        let n = GetKeyboardLayoutList(Some(&mut v));
        v.iter().take(n.max(0) as usize).map(|l| l.0 as isize).collect()
    }
}

/// The window with the keyboard and its layout, or `None` while that is one of ours.
fn active() -> Option<(isize, isize)> {
    unsafe {
        let front = GetForegroundWindow();
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(front, Some(&mut pid));
        if thread == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        // The frame of a Store app belongs to another program than what is typed in.
        let mut i = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let h = if GetGUIThreadInfo(thread, &mut i).is_ok() && !i.hwndFocus.is_invalid() { i.hwndFocus } else { front };
        layout(h).map(|l| (h.0 as isize, l))
    }
}

fn layout(h: HWND) -> Option<isize> {
    unsafe {
        let mut b = [0u16; 32];
        let n = GetClassNameW(h, &mut b);
        // A console window claims to belong to the program in it, which knows nothing of the layout.
        let console = String::from_utf16_lossy(&b[..n.max(0) as usize]) == "ConsoleWindowClass";
        let ime = if console { ImmGetDefaultIMEWnd(h) } else { HWND::default() };
        let l = GetKeyboardLayout(GetWindowThreadProcessId(if ime.is_invalid() { h } else { ime }, None)).0 as isize;
        (l != 0).then_some(l)
    }
}

fn after(all: &[isize], now: isize) -> Option<isize> {
    let at = all.iter().position(|l| *l == now).map_or(0, |i| i + 1);
    all.get(at % all.len().max(1)).copied().filter(|l| *l != now)
}

/// Give the window being typed in its next layout. Windows does not allow it for programs run as administrator.
pub fn next() {
    if let Some((h, to)) = active().and_then(|(h, now)| Some((h, after(&installed(), now)?))) {
        ask(h, to);
    }
}
fn ask(h: isize, to: isize) {
    let _ = unsafe { PostMessageW(Some(hwnd(h)), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(to)) };
}

/// Reports now and on every change; `None` with only one layout. Windows tells nobody but the window itself
/// about a new layout, so this has to look, and does so rarely while there is nothing to choose from.
pub fn watch(post: Post<Option<Layout>>) {
    crate::util::thread("layouts", move || {
        let mut last = None;
        loop {
            let several = installed().len() > 1;
            let now = if several { active().map(|a| a.1).or(last) } else { None };
            if now != last {
                last = now;
                post(now.map(Layout::of));
            }
            std::thread::sleep(Duration::from_millis(if several { 100 } else { 5000 }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use windows::core::w;

    #[test]
    fn layouts_have_the_code_of_their_language() {
        assert_eq!(Layout::of(0x0409_0409).code, "EN");
        // A layout of one's own keeps the language in the low word.
        assert_eq!(Layout::of(0xF0A0_0419_u32 as i32 as isize).code, "RU");
    }

    #[test]
    fn next_goes_round() {
        assert_eq!((after(&[1, 2], 1), after(&[1, 2], 2), after(&[1, 2], 9)), (Some(2), Some(1), Some(1)));
        assert_eq!((after(&[1], 1), after(&[], 1)), (None, None));
    }

    /// A hidden window on a thread of its own stands for another program.
    #[test]
    fn a_window_takes_the_layout() {
        let all = installed();
        if all.len() < 2 {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let h = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap();
            tx.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        });
        let h = rx.recv().unwrap();
        for _ in 0..all.len() {
            let to = after(&all, layout(hwnd(h)).unwrap()).unwrap();
            ask(h, to);
            let start = Instant::now();
            while layout(hwnd(h)) != Some(to) {
                assert!(start.elapsed() < Duration::from_secs(2));
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}
