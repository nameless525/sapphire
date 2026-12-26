//! A path as Windows' own calls take it.

/// `path` for a wide Windows call: NUL-terminated, and in the `\\?\` form once it's long. Without that form a call
/// reads at most 260 units, unless the app's manifest and the machine's registry both allow more. `std` gives its
/// own calls the same, so a file it made can be renamed here wherever it is.
#[cfg(windows)]
pub(crate) fn wide_path(path: &std::path::Path) -> std::io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt as _;

    // Where `std` stops writing a path plainly: a folder's limit, 260 less a short name's 12.
    const LONG: usize = 248;
    let whole: Vec<u16> = std::path::absolute(path)?.as_os_str().encode_wide().collect();
    let mut wide =
        if whole.len() < LONG { path.as_os_str().encode_wide().collect() } else { verbatim(whole) };
    wide.push(0);
    Ok(wide)
}

/// An absolute `path`, `.` and `..` already out of it, in the form Windows reads as it stands at any length:
/// `\\?\C:\…`, or `\\?\UNC\server\…` for `\\server\…`. One that has a prefix of its own (`\\?\`, `\\.\`) keeps it.
#[cfg(any(windows, test))]
fn verbatim(path: Vec<u16>) -> Vec<u16> {
    let starts = |with: &str| path.iter().copied().take(with.len()).eq(with.encode_utf16());
    if starts(r"\\?\") || starts(r"\\.\") {
        return path;
    }
    let (prefix, rest) = if starts(r"\\") { (r"\\?\UNC\", &path[2..]) } else { (r"\\?\", &path[..]) };
    prefix.encode_utf16().chain(rest.iter().copied()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_is_written_as_windows_reads_it_whole() {
        let of = |path: &str| {
            String::from_utf16(&verbatim(path.encode_utf16().collect())).expect("it was a string")
        };
        assert_eq!(of(r"C:\Users\user\画像\a.png"), r"\\?\C:\Users\user\画像\a.png");
        assert_eq!(of(r"\\server\home\Pictures"), r"\\?\UNC\server\home\Pictures");
        for own in [r"\\?\C:\a", r"\\?\UNC\server\a", r"\\.\pipe\a"] {
            assert_eq!(of(own), own);
        }
    }
}
