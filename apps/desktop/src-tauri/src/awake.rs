//! Keeps the Mac awake while someone watches or streams from it. Other systems follow their own
//! power settings.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// The computer may turn its display off but not go to sleep by itself.
    Computer,
    /// The display stays on too.
    Display,
}

/// Lasts until it is dropped. Closing the lid or choosing Sleep still works.
#[derive(Debug)]
pub struct Awake {
    #[cfg(target_os = "macos")]
    assertion: u32,
}

#[cfg(target_os = "macos")]
mod iokit {
    use objc2_core_foundation::CFString;

    pub const LEVEL_ON: u32 = 255;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        pub fn IOPMAssertionCreateWithName(
            kind: &CFString,
            level: u32,
            reason: &CFString,
            assertion: &mut u32,
        ) -> i32;
        pub fn IOPMAssertionRelease(assertion: u32) -> i32;
    }
}

impl Awake {
    /// `reason` shows up in `pmset -g assertions`.
    #[cfg(target_os = "macos")]
    pub fn hold(keep: Keep, reason: &str) -> Option<Self> {
        use objc2_core_foundation::CFString;

        let kind = CFString::from_str(match keep {
            Keep::Computer => "PreventUserIdleSystemSleep",
            Keep::Display => "PreventUserIdleDisplaySleep",
        });
        let mut assertion = 0;
        let result = unsafe {
            iokit::IOPMAssertionCreateWithName(
                &kind,
                iokit::LEVEL_ON,
                &CFString::from_str(reason),
                &mut assertion,
            )
        };
        if result != 0 {
            tracing::warn!(result, ?keep, "macOS did not agree to stay awake");
            return None;
        }
        Some(Self { assertion })
    }

    #[cfg(not(target_os = "macos"))]
    pub fn hold(_keep: Keep, _reason: &str) -> Option<Self> {
        None
    }
}

#[cfg(target_os = "macos")]
impl Drop for Awake {
    fn drop(&mut self) {
        unsafe { iokit::IOPMAssertionRelease(self.assertion) };
    }
}
