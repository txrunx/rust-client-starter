//! Asks Windows which window is in front, and when someone last used the mouse or keyboard.

/// What is on the screen right now.
#[derive(Debug, Clone, PartialEq)]
pub enum Seen {
    Window { app: String, title: String },
    /// Nobody has used the computer since this moment.
    Away { since: u64 },
    /// The system doesn't say.
    Nothing,
}

pub const WORKS_HERE: bool = cfg!(windows);

#[cfg(not(windows))]
#[derive(Default)]
pub struct Eyes;

#[cfg(not(windows))]
impl Eyes {
    pub fn look(&mut self, _now: u64, _away_ms: u64) -> Seen {
        Seen::Nothing
    }
}

#[cfg(windows)]
pub use windows::Eyes;

#[cfg(windows)]
mod windows {
    use super::Seen;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::path::Path;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};

    /// Remembers the names of programs, so their files are read once.
    #[derive(Default)]
    pub struct Eyes(HashMap<String, String>);

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn idle_ms() -> u64 {
        let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: `last` is a valid structure that knows its own size.
        let now = unsafe { if GetLastInputInfo(&mut last) == 0 { return 0 } else { GetTickCount() } };
        // Both count from the start of the computer and begin again after 49 days.
        u64::from(now.wrapping_sub(last.dwTime))
    }

    /// The program file and the title of the window in front.
    fn front() -> Option<(String, String)> {
        let mut title = [0u16; 512];
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        // SAFETY: every buffer is passed with its real length, and the process handle is closed again.
        unsafe {
            let window = GetForegroundWindow();
            if window.is_null() { return None }
            let title_length = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32).max(0) as usize;
            let mut id = 0;
            GetWindowThreadProcessId(window, &mut id);
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
            if process.is_null() {
                length = 0;
            } else {
                if QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) == 0 { length = 0; }
                CloseHandle(process);
            }
            Some((String::from_utf16_lossy(&path[..length as usize]), String::from_utf16_lossy(&title[..title_length])))
        }
    }

    /// The name that the maker wrote into the file, like "Google Chrome" for chrome.exe.
    fn written_name(path: &str) -> Option<String> {
        let path = wide(path);
        // SAFETY: the pointers that Windows returns point into `data`, which lives until the end.
        unsafe {
            let size = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
            if size == 0 { return None }
            let mut data = vec![0u8; size as usize];
            if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 { return None }
            let ask = |what: &str| -> Option<(*const u16, usize)> {
                let (mut at, mut length): (*mut c_void, u32) = (std::ptr::null_mut(), 0);
                let found = VerQueryValueW(data.as_ptr().cast(), wide(what).as_ptr(), &mut at, &mut length);
                (found != 0 && !at.is_null() && length > 0).then_some((at.cast_const().cast(), length as usize))
            };
            // For this one, the length is in bytes.
            let (language, bytes) = ask("\\VarFileInfo\\Translation")?;
            if bytes < 4 { return None }
            let (language, letters) = (language.read_unaligned(), language.add(1).read_unaligned());
            let (text, length) = ask(&format!("\\StringFileInfo\\{language:04x}{letters:04x}\\FileDescription"))?;
            let letters: Vec<u16> = (0..length).map(|i| text.add(i).read_unaligned()).take_while(|c| *c != 0).collect();
            let name = String::from_utf16_lossy(&letters).trim().to_owned();
            (!name.is_empty() && name.chars().count() <= 60).then_some(name)
        }
    }

    impl Eyes {
        pub fn look(&mut self, now: u64, away_ms: u64) -> Seen {
            let idle = idle_ms();
            if idle >= away_ms { return Seen::Away { since: now.saturating_sub(idle) } }
            let Some((path, title)) = front() else { return Seen::Nothing };
            let file = Path::new(&path).file_stem().map_or(String::new(), |f| f.to_string_lossy().into_owned());
            match file.to_lowercase().as_str() {
                "lockapp" | "logonui" => return Seen::Away { since: now },
                // Windows shows its own small apps inside this one, and only the title says which.
                "applicationframehost" => return Seen::Window { app: super::super::last_part(&title).to_owned(), title },
                "" => return Seen::Window { app: "Unknown program".into(), title },
                _ => {}
            }
            let app = self.0.entry(path).or_insert_with_key(|path| written_name(path).unwrap_or(file)).clone();
            Seen::Window { app, title }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn programs_are_called_by_their_written_name() {
            let folder = std::env::var("WINDIR").unwrap();
            assert_eq!(written_name(&format!("{folder}\\explorer.exe")).as_deref(), Some("Windows Explorer"));
        }

        #[test]
        fn files_without_a_written_name_are_no_problem() {
            assert_eq!(written_name("C:\\no such file.exe"), None);
        }
    }
}
