//! Windows Terminal: a tab with something in WSL, or the tab that is there already.
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::core::{w, Interface, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};

/// `program` in a login shell, in a new tab named `title`. It finds that name in `CLAWD_TAB`, and so can say later where it is.
/// Only for programs we wrote down ourselves, with nothing in them that is not `plain`.
pub fn open(distro: &str, dir: &str, title: &str, program: &str) {
    let title: String = title.chars().filter(|c| plain(&format!("x{c}"))).collect();
    let program = format!("CLAWD_TAB='{title}' exec {program}");
    let _ = Command::new("wt.exe")
        .args(["-w", "0", "new-tab", "-p", distro, "--suppressApplicationTitle", "--title", &title, "wsl.exe", "-d", distro, "--cd", dir, "--", "bash", "-lic", &program])
        // Terminal has a profile for each distribution, by its name; without one the tab would look like the default, PowerShell.
        // It has to stay when Smooth ends.
        .creation_flags(CREATE_BREAKAWAY_FROM_JOB.0 | CREATE_NO_WINDOW.0)
        .spawn();
}
/// Nothing that a shell or Terminal would take for more than a word.
pub fn plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.contains(|c: char| c.is_control() || ";\"'`$\\&|<>*?".contains(c))
}

/// Is it still Claude Code that has this number in WSL?
pub fn alive(distro: &str, pid: u32) -> bool {
    let out = Command::new("wsl.exe").args(["-d", distro, "--", "cat", &format!("/proc/{pid}/comm")]).creation_flags(CREATE_NO_WINDOW.0).output();
    pid > 0 && out.is_ok_and(|o| o.stdout.starts_with(b"claude"))
}

fn windows() -> Vec<HWND> {
    let (mut all, mut last) = (vec![], None);
    while let Ok(h) = unsafe { FindWindowExW(None, last, w!("CASCADIA_HOSTING_WINDOW_CLASS"), None) } {
        all.push(h);
        last = Some(h);
    }
    all
}
fn front(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

/// Goes to the tab with this in its name. Without one it only shows Terminal.
pub fn go(name: &str) -> bool {
    let all = windows();
    for h in &all {
        if tab(*h, name).unwrap_or(false) {
            front(*h);
            return true;
        }
    }
    if let Some(h) = all.first() {
        front(*h);
    }
    false
}
fn tab(h: HWND, name: &str) -> Result<bool> {
    if name.is_empty() {
        return Ok(false);
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let what = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_TabItemControlTypeId.0))?;
        let tabs = uia.ElementFromHandle(h)?.FindAll(TreeScope_Descendants, &what)?;
        for i in 0..tabs.Length()? {
            let t = tabs.GetElement(i)?;
            if t.CurrentName()?.to_string().contains(name) {
                t.GetCurrentPattern(UIA_SelectionItemPatternId)?.cast::<IUIAutomationSelectionItemPattern>()?.Select()?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_plain_words_reach_a_shell() {
        assert!(super::plain("/home/me/my project"));
        for bad in ["", "-x", "a;b", "$(x)", "a\"b", "a'b", "a&b", "a\nb"] {
            assert!(!super::plain(bad), "{bad}");
        }
    }
}
