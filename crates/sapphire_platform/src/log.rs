//! A log sink that writes straight to the OS's native log.

use std::cell::RefCell;
use std::fmt::Write as _;

use sapphire_core::log::{LogLevel, LogRecord, LogSink};
use tracing::Level;

/// Writes one line to the platform's native log: logcat on Android (tag `sapphire`, at
/// the matching priority, in as many entries as a long message needs), the unified log
/// through `NSLog` on Apple platforms (which also echoes to stderr when a console is
/// attached), and stderr elsewhere.
///
/// Intended as the sink of the app's `tracing` subscriber on mobile, where stderr goes
/// nowhere. Filtering is the subscriber's job: every level is written. Despite the name,
/// it doesn't go through SDL, so it is safe from any thread at any time: before
/// [`run`](crate::run), during it, and after SDL has shut down.
pub fn sdl_log(level: Level, message: &str) {
    native::write(level, message);
}

/// Forwards log records to the platform logger (logcat, the Apple unified log), prefixed
/// with their target.
pub struct PlatformLogSink;

impl LogSink for PlatformLogSink {
    fn log(&self, record: &LogRecord<'_>) {
        thread_local! {
            // Reused per thread to keep line building cheap.
            static LINE: RefCell<String> = const { RefCell::new(String::new()) };
        }
        let level = tracing_level(record.level);
        // Never panic in a log call: if the buffer is unavailable (logging from inside this
        // sink, or during thread-local teardown), build the line on the spot.
        let written = LINE.try_with(|line| {
            let Ok(mut line) = line.try_borrow_mut() else { return false };
            line.clear();
            let _ = write!(line, "[{}] {}", record.target, record.message);
            sdl_log(level, &line);
            true
        });
        if written != Ok(true) {
            sdl_log(level, &format!("[{}] {}", record.target, record.message));
        }
    }
}

fn tracing_level(level: LogLevel) -> Level {
    match level {
        LogLevel::Error => Level::ERROR,
        LogLevel::Warn => Level::WARN,
        LogLevel::Info => Level::INFO,
        LogLevel::Debug => Level::DEBUG,
        LogLevel::Trace => Level::TRACE,
    }
}

#[cfg(any(not(target_os = "android"), test))]
fn level_name(level: Level) -> &'static str {
    match level {
        Level::TRACE => "TRACE",
        Level::DEBUG => "DEBUG",
        Level::INFO => "INFO",
        Level::WARN => "WARN",
        // `Level` is a struct of constants, so the compiler can't see that ERROR is
        // the only remaining value.
        _ => "ERROR",
    }
}

/// The most of a message one logcat entry is given, in bytes: `logd` cuts an entry at 4068 (`LOGGER_ENTRY_MAX_PAYLOAD`
/// in `<log/log.h>`), its priority, tag and two NULs among them.
#[cfg(target_os = "android")]
const ENTRY: usize = 4000;

/// `text` in pieces of at most `most` bytes (4 or more, a character's), each cut at the last line's end within reach,
/// which is left out, else between two characters. A text that fits is one piece.
#[cfg(any(target_os = "android", test))]
fn pieces(text: &str, most: usize) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        if text.len() <= most {
            rest = None;
            return Some(text);
        }
        let reach = &text[..text.floor_char_boundary(most)];
        let (piece, after) = match reach.rfind('\n').filter(|&at| at > 0) {
            Some(at) => (&text[..at], &text[at + 1..]),
            None => (reach, &text[reach.len()..]),
        };
        rest = Some(after);
        Some(piece)
    })
}

#[cfg(target_os = "android")]
mod native {
    use std::ffi::{c_char, c_int};

    use tracing::Level;

    // Priorities from <android/log.h>.
    const ANDROID_LOG_VERBOSE: c_int = 2;
    const ANDROID_LOG_DEBUG: c_int = 3;
    const ANDROID_LOG_INFO: c_int = 4;
    const ANDROID_LOG_WARN: c_int = 5;
    const ANDROID_LOG_ERROR: c_int = 6;

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    pub(super) fn write(level: Level, message: &str) {
        let priority = match level {
            Level::TRACE => ANDROID_LOG_VERBOSE,
            Level::DEBUG => ANDROID_LOG_DEBUG,
            Level::INFO => ANDROID_LOG_INFO,
            Level::WARN => ANDROID_LOG_WARN,
            _ => ANDROID_LOG_ERROR,
        };
        // A shader's errors or a panic's backtrace run past one entry, and their end says the most.
        for piece in super::pieces(message, super::ENTRY) {
            let text = crate::sdl::c_string_lossy(piece);
            // SAFETY: tag and text are valid C strings; liblog is thread-safe and needs no
            // initialization.
            unsafe { __android_log_write(priority, c"sapphire".as_ptr(), text.as_ptr()) };
        }
    }
}

#[cfg(target_vendor = "apple")]
mod native {
    //! `NSLog` called with CoreFoundation strings (toll-free bridged to `NSString`), so
    //! no Objective-C runtime calls are needed.

    use std::ffi::c_void;
    use std::ptr;

    use tracing::Level;

    type CFStringRef = *const c_void;
    const UTF8: u32 = 0x0800_0100; // kCFStringEncodingUTF8

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(
            allocator: *const c_void,
            bytes: *const u8,
            len: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> CFStringRef;
        fn CFRelease(object: *const c_void);
    }

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {
        fn NSLog(format: CFStringRef, ...);
    }

    /// A CoreFoundation string released on drop.
    struct CfString(CFStringRef);

    impl CfString {
        fn new(text: &str) -> Option<Self> {
            let len = isize::try_from(text.len()).ok()?;
            // SAFETY: `text` is valid UTF-8 of `len` bytes, which CoreFoundation copies.
            let string = unsafe { CFStringCreateWithBytes(ptr::null(), text.as_ptr(), len, UTF8, 0) };
            (!string.is_null()).then_some(Self(string))
        }
    }

    impl Drop for CfString {
        fn drop(&mut self) {
            // SAFETY: we own the one reference `CFStringCreateWithBytes` returned.
            unsafe { CFRelease(self.0) };
        }
    }

    pub(super) fn write(level: Level, message: &str) {
        let mut line = format!("{} {message}", super::level_name(level));
        if line.contains('\0') {
            // The unified log would cut the line at the NUL.
            line = line.replace('\0', "\u{FFFD}");
        }
        let (Some(format), Some(line)) = (CfString::new("%@"), CfString::new(&line)) else { return };
        // SAFETY: the format consumes exactly one object argument, a live CFString;
        // NSLog is thread-safe.
        unsafe { NSLog(format.0, line.0) };
    }
}

#[cfg(not(any(target_os = "android", target_vendor = "apple")))]
mod native {
    use std::io::Write as _;

    use tracing::Level;

    pub(super) fn write(level: Level, message: &str) {
        // A log line that can't be written has nowhere else to go.
        let _ = writeln!(std::io::stderr().lock(), "{} {message}", super::level_name(level));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_without_sdl_and_tolerates_nul() {
        sdl_log(Level::DEBUG, "sapphire_platform log test");
        sdl_log(Level::WARN, "embedded \0 nul");
        assert_eq!(level_name(Level::ERROR), "ERROR");
    }

    #[test]
    fn a_long_message_goes_whole_in_entries_that_fit() {
        let of = |text, most| pieces(text, most).collect::<Vec<_>>();
        assert_eq!(of("", 8), [""]);
        assert_eq!(of("one\ntwo\n", 8), ["one\ntwo\n"], "it fits");
        assert_eq!(of("one\ntwo\nthree", 8), ["one\ntwo", "three"], "at the last line in reach");
        assert_eq!(of("\nabcdefghij", 8), ["\nabcdefg", "hij"], "no empty entry for a line's start");
        assert_eq!(of("あいう", 8), ["あい", "う"], "between characters");
        let long = "x".repeat(10_001);
        assert_eq!(of(&long, 4000).iter().map(|piece| piece.len()).collect::<Vec<_>>(), [4000, 4000, 2001]);
    }

    #[test]
    fn logs_from_other_threads() {
        std::thread::spawn(|| sdl_log(Level::INFO, "sapphire_platform log test from a worker"))
            .join()
            .expect("logging thread");
    }
}
