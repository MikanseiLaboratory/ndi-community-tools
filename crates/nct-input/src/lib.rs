//! Remote-input validation and OS injection.
//!
//! The transport only carries pointer coordinates, two pointer buttons, and
//! ASCII key press/release events. This crate validates those events, tracks
//! held inputs, and releases them when a session ends.

use std::collections::BTreeSet;
use std::fmt;

use nct_media::KvmEvent;

/// Errors returned while injecting remote input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    Unsupported(String),
    Invalid(String),
    Os(String),
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(f, "unsupported: {what}"),
            Self::Invalid(what) => write!(f, "invalid remote input: {what}"),
            Self::Os(message) => write!(f, "input injection failed: {message}"),
        }
    }
}

impl std::error::Error for InputError {}

/// Which of the two observed pointer buttons changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    First,
    Second,
}

/// Raw OS operations. The generic tracker below owns validation and held-state
/// bookkeeping so every backend releases the same set of inputs.
pub trait RawInput {
    fn key(&mut self, code: u8, pressed: bool) -> Result<(), InputError>;
    fn pointer(&mut self, x: u16, y: u16) -> Result<(), InputError>;
    fn pointer_button(&mut self, button: PointerButton, pressed: bool) -> Result<(), InputError>;
}

/// Validating, stateful KVM injector.
pub struct KvmInjector<S: RawInput> {
    sink: S,
    held_keys: BTreeSet<u8>,
    first_button: bool,
    second_button: bool,
}

impl<S: RawInput> KvmInjector<S> {
    pub fn new(sink: S) -> Self {
        Self {
            sink,
            held_keys: BTreeSet::new(),
            first_button: false,
            second_button: false,
        }
    }

    pub fn inject(&mut self, event: KvmEvent) -> Result<(), InputError> {
        match event {
            KvmEvent::Key { code, pressed } => {
                if !code.is_ascii() {
                    return Err(InputError::Invalid(format!("non-ASCII key code {code:#x}")));
                }
                if pressed {
                    if !self.held_keys.insert(code) {
                        return Ok(());
                    }
                } else if !self.held_keys.remove(&code) {
                    return Ok(());
                }
                if let Err(error) = self.sink.key(code, pressed) {
                    if pressed {
                        self.held_keys.remove(&code);
                    }
                    return Err(error);
                }
            }
            KvmEvent::Pointer {
                x,
                y,
                first_button,
                second_button,
            } => {
                let x = x.min(0x7fff);
                let y = y.min(0x7fff);
                if first_button != self.first_button {
                    self.first_button = first_button;
                    self.sink
                        .pointer_button(PointerButton::First, first_button)?;
                }
                if second_button != self.second_button {
                    self.second_button = second_button;
                    self.sink
                        .pointer_button(PointerButton::Second, second_button)?;
                }
                self.sink.pointer(x, y)?;
            }
        }
        Ok(())
    }

    /// Release every key and button this injector pressed.
    pub fn release_all(&mut self) {
        let held: Vec<u8> = self.held_keys.iter().copied().collect();
        self.held_keys.clear();
        for code in held {
            let _ = self.sink.key(code, false);
        }
        if self.first_button {
            self.first_button = false;
            let _ = self.sink.pointer_button(PointerButton::First, false);
        }
        if self.second_button {
            self.second_button = false;
            let _ = self.sink.pointer_button(PointerButton::Second, false);
        }
    }
}

impl<S: RawInput> Drop for KvmInjector<S> {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// Platform injector used by Screen Capture.
pub struct Injector {
    inner: Option<KvmInjector<PlatformSink>>,
    unavailable: Option<String>,
}

impl Injector {
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            match PlatformSink::new() {
                Ok(sink) => Self {
                    inner: Some(KvmInjector::new(sink)),
                    unavailable: None,
                },
                Err(error) => Self {
                    inner: None,
                    unavailable: Some(error.to_string()),
                },
            }
        }
        #[cfg(not(windows))]
        {
            Self {
                inner: None,
                unavailable: Some(
                    "KVM input injection is available on Windows only in this release".into(),
                ),
            }
        }
    }

    pub fn is_available(&self) -> bool {
        self.inner.is_some()
    }

    pub fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }

    pub fn inject(&mut self, event: KvmEvent) -> Result<(), InputError> {
        match self.inner.as_mut() {
            Some(injector) => injector.inject(event),
            None => Err(InputError::Unsupported(
                self.unavailable.clone().unwrap_or_default(),
            )),
        }
    }

    pub fn release_all(&mut self) {
        if let Some(injector) = self.inner.as_mut() {
            injector.release_all();
        }
    }
}

impl Default for Injector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
type PlatformSink = windows_sink::SendInputSink;
#[cfg(not(windows))]
type PlatformSink = UnsupportedSink;

#[cfg(not(windows))]
struct UnsupportedSink;

#[cfg(not(windows))]
impl RawInput for UnsupportedSink {
    fn key(&mut self, _code: u8, _pressed: bool) -> Result<(), InputError> {
        Err(InputError::Unsupported("input injection".into()))
    }
    fn pointer(&mut self, _x: u16, _y: u16) -> Result<(), InputError> {
        Err(InputError::Unsupported("input injection".into()))
    }
    fn pointer_button(&mut self, _button: PointerButton, _pressed: bool) -> Result<(), InputError> {
        Err(InputError::Unsupported("input injection".into()))
    }
}

#[cfg(windows)]
mod windows_sink {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE,
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
        MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_BACK,
        VK_DELETE, VK_ESCAPE, VK_RETURN, VK_TAB,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };

    pub struct SendInputSink;

    impl SendInputSink {
        pub fn new() -> Result<Self, InputError> {
            let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) } as f64;
            let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) } as f64;
            let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) } as f64;
            let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) } as f64;
            if width <= 0.0 || height <= 0.0 {
                return Err(InputError::Os("no interactive desktop is available".into()));
            }
            let _ = (left, top);
            Ok(Self)
        }

        fn send(input: INPUT) -> Result<(), InputError> {
            let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
            if sent == 0 {
                return Err(InputError::Os(
                    "SendInput was refused (the desktop may be locked or the target elevated)"
                        .into(),
                ));
            }
            Ok(())
        }

        fn mouse_input(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32) -> INPUT {
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dy,
                        mouseData: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }
        }
    }

    impl RawInput for SendInputSink {
        fn key(&mut self, code: u8, pressed: bool) -> Result<(), InputError> {
            // Control characters use their virtual-key meaning; printable ASCII is
            // injected as a Unicode character so the remote layout does not matter.
            let vk = match code {
                0x08 => Some(VK_BACK),
                0x09 => Some(VK_TAB),
                0x0d => Some(VK_RETURN),
                0x1b => Some(VK_ESCAPE),
                0x7f => Some(VK_DELETE),
                _ => None,
            };
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if !pressed {
                flags |= KEYEVENTF_KEYUP;
            }
            let ki = match vk {
                Some(vk) => KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
                None => KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: code as u16,
                    dwFlags: flags | KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            };
            Self::send(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 { ki },
            })
        }

        fn pointer(&mut self, x: u16, y: u16) -> Result<(), InputError> {
            let nx = ((x as f64 / 32767.0) * 65535.0).round() as i32;
            let ny = ((y as f64 / 32767.0) * 65535.0).round() as i32;
            Self::send(Self::mouse_input(
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                nx,
                ny,
            ))
        }

        fn pointer_button(
            &mut self,
            button: PointerButton,
            pressed: bool,
        ) -> Result<(), InputError> {
            let flags = match (button, pressed) {
                (PointerButton::First, true) => MOUSEEVENTF_LEFTDOWN,
                (PointerButton::First, false) => MOUSEEVENTF_LEFTUP,
                (PointerButton::Second, true) => MOUSEEVENTF_RIGHTDOWN,
                (PointerButton::Second, false) => MOUSEEVENTF_RIGHTUP,
            };
            Self::send(Self::mouse_input(flags, 0, 0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder {
        calls: Vec<String>,
    }

    impl RawInput for Recorder {
        fn key(&mut self, code: u8, pressed: bool) -> Result<(), InputError> {
            self.calls.push(format!("key:{code}:{pressed}"));
            Ok(())
        }
        fn pointer(&mut self, x: u16, y: u16) -> Result<(), InputError> {
            self.calls.push(format!("move:{x}:{y}"));
            Ok(())
        }
        fn pointer_button(
            &mut self,
            button: PointerButton,
            pressed: bool,
        ) -> Result<(), InputError> {
            self.calls.push(format!("button:{button:?}:{pressed}"));
            Ok(())
        }
    }

    #[test]
    fn releases_held_keys_and_buttons() {
        let mut injector = KvmInjector::new(Recorder::default());
        injector.inject(KvmEvent::key(b'a', true)).unwrap();
        injector
            .inject(KvmEvent::pointer(10, 20, true, true))
            .unwrap();
        injector.release_all();
        let calls = &injector.sink.calls;
        assert!(calls.contains(&"key:97:false".to_string()));
        assert!(calls.contains(&"button:First:false".to_string()));
        assert!(calls.contains(&"button:Second:false".to_string()));
    }

    #[test]
    fn duplicate_press_and_orphan_release_do_not_flood_the_os() {
        let mut injector = KvmInjector::new(Recorder::default());
        injector.inject(KvmEvent::key(b'a', true)).unwrap();
        injector.inject(KvmEvent::key(b'a', true)).unwrap();
        injector.inject(KvmEvent::key(b'b', false)).unwrap();
        assert_eq!(injector.sink.calls, vec!["key:97:true".to_string()]);
    }

    #[test]
    fn non_ascii_keys_are_refused() {
        let mut injector = KvmInjector::new(Recorder::default());
        assert!(matches!(
            injector.inject(KvmEvent::key(0x80, true)),
            Err(InputError::Invalid(_))
        ));
    }
}
