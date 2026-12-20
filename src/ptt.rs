//! Push-to-talk: a keyboard key, mouse button or joystick button that jarvis reads globally
//! (the game keeps the focus), and the capture of that binding from the admin page.
//! Windows only: GetAsyncKeyState for keys and mouse, winmm (joyGetPosEx) for joysticks,
//! which covers DirectInput sticks and HOTAS.

use std::time::{Duration, Instant};

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    Keyboard,
    Mouse,
    Joystick,
}

/// One button. `code`: the Windows virtual-key code (keyboard, mouse) or the button index
/// from 0 (joystick); `joy`: the joystick's winmm id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushToTalk {
    pub device: Device,
    pub code: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub joy: u32,
    /// Shown on the page, e.g. "V", "Souris : bouton 4", "T.16000M · bouton 3".
    #[serde(default)]
    pub label: String,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

impl PushToTalk {
    /// Whether the button is held now.
    pub fn is_down(&self) -> bool {
        match self.device {
            Device::Keyboard | Device::Mouse => sys::key_down(self.code),
            Device::Joystick => sys::joy_buttons(self.joy).is_some_and(|b| b & (1u32 << self.code.min(31)) != 0),
        }
    }
}

/// Mouse buttons a push-to-talk may use (the left button only clicks).
const MOUSE: &[u32] = &[0x02, 0x04, 0x05, 0x06];
const ESCAPE: u32 = 0x1B;

/// Waits for the next key or button pressed, up to `timeout`. `None` on Escape or timeout.
/// Keys held when it starts are ignored until released.
pub fn capture(timeout: Duration) -> Result<Option<PushToTalk>> {
    if !cfg!(windows) {
        anyhow::bail!("push-to-talk: Windows only");
    }
    let keys: Vec<u32> = (0x02..=0xFE)
        .filter(|&k| !matches!(k, 0x10..=0x12)) // generic Shift/Ctrl/Alt: the left/right ones say more
        .collect();
    let mut held: Vec<u32> = keys.iter().copied().filter(|&k| sys::key_down(k)).collect();
    let joys = sys::joysticks();
    let mut joy_held: Vec<(u32, u32)> = joys.iter().map(|&j| (j, sys::joy_buttons(j).unwrap_or(0))).collect();
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(15));
        for &k in &keys {
            let down = sys::key_down(k);
            if !down {
                held.retain(|&h| h != k);
                continue;
            }
            if held.contains(&k) {
                continue;
            }
            if k == ESCAPE {
                return Ok(None);
            }
            let device = if MOUSE.contains(&k) { Device::Mouse } else { Device::Keyboard };
            return Ok(Some(PushToTalk { device, code: k, joy: 0, label: key_label(k) }));
        }
        for (joy, before) in &mut joy_held {
            let now = sys::joy_buttons(*joy).unwrap_or(0);
            let new = now & !*before;
            *before = now;
            if new != 0 {
                let button = new.trailing_zeros();
                let name = sys::joy_name(*joy).unwrap_or_else(|| format!("Joystick {}", *joy + 1));
                let label = format!("{name} · {} {}", crate::i18n::tr("bouton", "button"), button + 1);
                return Ok(Some(PushToTalk { device: Device::Joystick, code: button, joy: *joy, label }));
            }
        }
    }
    Ok(None)
}

fn key_label(k: u32) -> String {
    use crate::i18n::tr;
    match k {
        0x02 => tr("Souris : bouton droit", "Mouse: right button").into(),
        0x04 => tr("Souris : bouton du milieu", "Mouse: middle button").into(),
        0x05 => tr("Souris : bouton 4", "Mouse: button 4").into(),
        0x06 => tr("Souris : bouton 5", "Mouse: button 5").into(),
        _ => sys::key_name(k).unwrap_or_else(|| format!("{} 0x{k:02X}", tr("Touche", "Key"))),
    }
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::Media::Multimedia::{joyGetDevCapsW, joyGetNumDevs, joyGetPosEx, JOYCAPSW, JOYINFOEX, JOY_RETURNBUTTONS};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyNameTextW, MapVirtualKeyW, MAPVK_VK_TO_VSC};

    pub fn key_down(vk: u32) -> bool {
        // SAFETY: plain query of the global key state.
        (unsafe { GetAsyncKeyState(vk as i32) } as u16) & 0x8000 != 0
    }

    pub fn key_name(vk: u32) -> Option<String> {
        // SAFETY: plain conversions; the buffer outlives the call and its length is passed.
        unsafe {
            let scan = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
            if scan == 0 {
                return None;
            }
            // Arrows, Insert/Delete, Home/End, Page up/down, right Ctrl/Alt: extended keys.
            let extended = matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0xA3 | 0xA5 | 0x6F | 0x90);
            let lparam = ((scan as i32) << 16) | if extended { 1 << 24 } else { 0 };
            let mut buf = [0u16; 64];
            let n = GetKeyNameTextW(lparam, buf.as_mut_ptr(), buf.len() as i32);
            (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
        }
    }

    fn info() -> JOYINFOEX {
        // SAFETY: JOYINFOEX is plain data; all-zero is a valid value.
        let mut i: JOYINFOEX = unsafe { std::mem::zeroed() };
        i.dwSize = std::mem::size_of::<JOYINFOEX>() as u32;
        i.dwFlags = JOY_RETURNBUTTONS as u32;
        i
    }

    /// Buttons held on joystick `id` (bit n = button n), or None if it isn't plugged in.
    pub fn joy_buttons(id: u32) -> Option<u32> {
        let mut i = info();
        // SAFETY: `i` is a properly sized JOYINFOEX.
        (unsafe { joyGetPosEx(id, &mut i) } == 0).then_some(i.dwButtons)
    }

    /// The ids of the joysticks plugged in.
    pub fn joysticks() -> Vec<u32> {
        // SAFETY: no arguments.
        let n = unsafe { joyGetNumDevs() };
        (0..n.min(16)).filter(|&id| joy_buttons(id).is_some()).collect()
    }

    pub fn joy_name(id: u32) -> Option<String> {
        // SAFETY: JOYCAPSW is plain data; its size is passed.
        unsafe {
            let mut caps: JOYCAPSW = std::mem::zeroed();
            if joyGetDevCapsW(id as usize, &mut caps, std::mem::size_of::<JOYCAPSW>() as u32) != 0 {
                return None;
            }
            // Packed struct: copy the field out before reading it.
            let name = caps.szPname;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            let s = String::from_utf16_lossy(&name[..len]).trim().to_owned();
            (!s.is_empty()).then_some(s)
        }
    }
}

#[cfg(not(windows))]
mod sys {
    pub fn key_down(_: u32) -> bool {
        false
    }
    pub fn key_name(_: u32) -> Option<String> {
        None
    }
    pub fn joy_buttons(_: u32) -> Option<u32> {
        None
    }
    pub fn joysticks() -> Vec<u32> {
        Vec::new()
    }
    pub fn joy_name(_: u32) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_round_trips_in_toml() {
        #[derive(Serialize, Deserialize)]
        struct T {
            push_to_talk: PushToTalk,
        }
        let t = T { push_to_talk: PushToTalk { device: Device::Joystick, code: 4, joy: 1, label: "Stick · bouton 5".into() } };
        let text = toml::to_string(&t).unwrap();
        assert!(text.contains("device = \"joystick\""));
        let back: T = toml::from_str(&text).unwrap();
        assert_eq!(back.push_to_talk, t.push_to_talk);
        let key: PushToTalk = toml::from_str("device = \"keyboard\"\ncode = 86").unwrap();
        assert_eq!((key.device, key.code, key.joy), (Device::Keyboard, 86, 0));
    }
}
