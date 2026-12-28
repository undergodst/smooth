//! A button for the VPN of Happ: says whether its tunnel is up, and a click switches it.
use crate::lang::t;
use crate::{sprite, Voice};
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW};

const ADAPTER: &str = "happ-";
/// How long a switch may take before the button tells the truth again.
const PATIENCE: Duration = Duration::from_secs(15);

fn up() -> bool {
    const ANY: u32 = 0;
    let mut len = 32 << 10;
    for _ in 0..3 {
        // Of eights, because the entries in it have to be aligned.
        let mut b = vec![0u64; len as usize / 8 + 1];
        let first = b.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        let r = unsafe { GetAdaptersAddresses(ANY, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER, None, Some(first), &mut len) };
        match r {
            0 => {
                let mut at = first as *const IP_ADAPTER_ADDRESSES_LH;
                while let Some(a) = unsafe { at.as_ref() } {
                    let name = unsafe { a.FriendlyName.to_string() }.unwrap_or_default();
                    if name.to_lowercase().starts_with(ADAPTER) && a.OperStatus == IfOperStatusUp {
                        return true;
                    }
                    at = a.Next;
                }
                return false;
            }
            // The list has grown; `len` says how much room it needs.
            111 => {}
            _ => return false,
        }
    }
    false
}

/// Explorer hands the address on, so Happ does not belong to us and stays when Smooth ends.
fn switch(on: bool) {
    let to = if on { "happ://connect" } else { "happ://disconnect" };
    let _ = Command::new("explorer.exe").arg(to).creation_flags(CREATE_BREAKAWAY_FROM_JOB.0 | CREATE_NO_WINDOW.0).spawn();
}

fn face(on: bool, busy: bool) -> Value {
    const SHIELD: [&str; 11] = ["....g....", "..ggggg..", "ggggggggg", "gggggggwg", "ggggggwwg", "gwgggwwgg", "gwwgwwggg", ".gwwwggg.", ".ggwgggg.", "..ggggg..", "....g...."];
    const OPEN: [&str; 11] = ["....g....", "..gg.gg..", "gg.....gg", "g.......g", "g.......g", "g.......g", "g.......g", ".g.....g.", ".gg...gg.", "..gg.gg..", "....g...."];
    let (rows, colour) = match (busy, on) {
        (true, _) => (&OPEN, "#e0a030"),
        (_, true) => (&SHIELD, "#3fb96a"),
        _ => (&OPEN, "#8a8a8a"),
    };
    let text = if busy {
        "VPN…"
    } else if on {
        "VPN"
    } else {
        t("VPN off", "VPN выкл")
    };
    json!({ "sprite": sprite(rows, &[("g", colour), ("w", "#ffffff")]), "text": text })
}

pub fn run() {
    let (tx, clicks) = channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lines().map_while(Result::ok) {
            if l.contains("click") && tx.send(()).is_err() {
                break;
            }
        }
    });
    let mut voice = Voice::default();
    // What was asked for, and when.
    let mut asked: Option<(bool, Instant)> = None;
    loop {
        let on = up();
        asked = asked.filter(|(want, at)| *want != on && at.elapsed() < PATIENCE);
        voice.say(&face(on, asked.is_some()));
        match clicks.recv_timeout(Duration::from_millis(if asked.is_some() { 300 } else { 2000 })) {
            // A second click while it is still switching would only confuse Happ.
            Ok(()) if asked.is_none() => {
                let want = !up();
                switch(want);
                asked = Some((want, Instant::now()));
            }
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
