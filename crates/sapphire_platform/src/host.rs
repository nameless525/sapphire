//! What a program knows of where it runs without the platform's loop.

use std::path::Path;

use crate::content::ContentFs;
use crate::system::SystemInfo;

/// Where content comes from on this device, and the device's facts: all [`Platform`](crate::Platform) gives
/// that doesn't need its loop, its window or `SDL_Init`. An app on the loop reads
/// [`Platform::host`](crate::Platform::host). A tool or a test with no loop, such as an editor's viewport,
/// names its own content with [`Self::with_content_at`], on any thread.
#[derive(Clone, Debug)]
pub struct Host {
    content: ContentFs,
    system_info: SystemInfo,
}

impl Host {
    pub(crate) fn new(content: ContentFs, system_info: SystemInfo) -> Self {
        Self { content, system_info }
    }

    /// This device, with content read from the directory `root`. SDL opens the files and answers for the device,
    /// neither of which needs it initialized on a desktop. A phone's content is in its package, and comes
    /// through `Platform`. An empty path selects the current directory.
    #[must_use]
    pub fn with_content_at(root: &Path) -> Self {
        Self::new(ContentFs::new(root), SystemInfo::query())
    }

    /// The read-only content root.
    #[must_use]
    pub fn content(&self) -> &ContentFs {
        &self.content
    }

    /// This device with `content` in place of its own: the same content with a patch's files placed over it
    /// ([`ContentFs::with_files_over`], M4 P4).
    #[must_use]
    pub fn with_content(&self, content: ContentFs) -> Self {
        Self { content, system_info: self.system_info }
    }

    /// This content on a device described by `system_info` in place of this one: a test's phone on a desktop's
    /// GPU, whose class chooses a phone's tiers (M4 H9's ladder from Mobile-High).
    #[must_use]
    pub fn as_device(&self, system_info: SystemInfo) -> Self {
        Self { content: self.content.clone(), system_info }
    }

    /// Static facts about the device.
    #[must_use]
    pub fn system_info(&self) -> &SystemInfo {
        &self.system_info
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_content_path_is_the_current_directory() {
        let host = Host::with_content_at(Path::new(""));
        assert_eq!(host.content(), Host::with_content_at(Path::new(".")).content());
        assert_eq!(host.content().root(), "./");
    }

    #[cfg(unix)]
    #[test]
    fn native_content_paths_never_open_the_replacement_character_sibling() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = std::env::temp_dir().join(format!("sapphire_native_{}", std::process::id()));
        let native = dir.join(OsStr::from_bytes(b"data_\xff"));
        let other = dir.join("data_\u{fffd}");
        std::fs::create_dir_all(&other).expect("sibling");
        std::fs::write(other.join("data.bin"), b"other").expect("sibling's data");
        let host = Host::with_content_at(&native);
        assert_eq!(host.content().root_path(), native);
        assert!(host.content().open_reader("data.bin").is_err());
        assert!(host.content().read("data.bin").is_err());
        assert_eq!(Host::with_content_at(&other).content().read("data.bin").expect("sibling"), b"other");
        // Linux permits arbitrary non-NUL bytes, while some macOS volumes require Unicode.
        #[cfg(target_os = "linux")]
        {
            std::fs::create_dir(&native).expect("native directory");
            std::fs::write(native.join("data.bin"), b"right").expect("native data");
            assert_eq!(host.content().read("data.bin").expect("stream"), b"right");
            let mut bytes = [0; 5];
            host.content()
                .open_reader("data.bin")
                .expect("file")
                .read_exact_at(0, &mut bytes)
                .expect("positioned");
            assert_eq!(&bytes, b"right");
        }
        std::fs::remove_dir_all(dir).expect("cleaned");
    }

    /// With nothing initialized, as a test's own thread is: it reads a file, and knows the device.
    #[test]
    fn a_host_needs_no_loop() {
        let dir = std::env::temp_dir().join(format!("sapphire_host_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("made");
        std::fs::write(dir.join("a.txt"), "read").expect("written");
        let host = Host::with_content_at(&dir);
        assert_eq!(host.content().read("a.txt").expect("reads"), b"read");
        assert!(host.content().read("b.txt").is_err());
        assert!(host.system_info().logical_cores >= 1);
        std::fs::remove_dir_all(&dir).expect("cleaned");
    }
}
