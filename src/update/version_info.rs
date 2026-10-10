//! What a program file says about itself (its Windows version information).

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};

use super::Version;

/// The file version and description of the program at `path`.
pub struct VersionInfo {
    pub version: Version,
    pub description: String,
}

pub fn read(path: &Path) -> Option<VersionInfo> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `path` is NUL-terminated; `data` is as large as Windows asked for.
    let data = unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        data
    };
    let fixed = query(&data, "\\")?;
    if fixed.len() < size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: Windows put a VS_FIXEDFILEINFO there (checked for size above).
    let fixed: VS_FIXEDFILEINFO = unsafe { std::ptr::read_unaligned(fixed.as_ptr().cast()) };
    let version = Version([
        fixed.dwFileVersionMS >> 16,
        fixed.dwFileVersionMS & 0xffff,
        fixed.dwFileVersionLS >> 16,
        fixed.dwFileVersionLS & 0xffff,
    ]);
    Some(VersionInfo {
        version,
        description: string(&data, "FileDescription").unwrap_or_default(),
    })
}

/// One of the texts, in the first language the file has them in.
fn string(data: &[u8], name: &str) -> Option<String> {
    let languages = query(data, "\\VarFileInfo\\Translation")?;
    let (language, code_page) = (
        u16::from_le_bytes(languages.get(0..2)?.try_into().ok()?),
        u16::from_le_bytes(languages.get(2..4)?.try_into().ok()?),
    );
    let text = query(
        data,
        &format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\{name}"),
    )?;
    let wide: Vec<u16> = text
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&c| c != 0)
        .collect();
    Some(String::from_utf16_lossy(&wide))
}

/// The bytes of one entry of the version information in `data`.
fn query<'a>(data: &'a [u8], entry: &str) -> Option<&'a [u8]> {
    let is_text = entry.starts_with("\\StringFileInfo");
    let entry: Vec<u16> = entry.encode_utf16().chain([0]).collect();
    let mut ptr = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` came from GetFileVersionInfoW; on success `ptr` points
    // into it. `len` counts bytes, except for texts, where it counts
    // characters (two bytes each).
    unsafe {
        if VerQueryValueW(data.as_ptr().cast(), entry.as_ptr(), &mut ptr, &mut len) == 0
            || ptr.is_null()
        {
            return None;
        }
        let start = (ptr as *const u8).offset_from(data.as_ptr());
        let start = usize::try_from(start).ok()?;
        let bytes = if is_text {
            2 * len as usize
        } else {
            len as usize
        };
        data.get(start..start.checked_add(bytes)?.min(data.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_programs_name_their_version_and_purpose() {
        let kernel32 = Path::new(&std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("kernel32.dll");
        let info = read(&kernel32).expect("kernel32.dll has version information");
        assert!(info.version > Version::parse("5").unwrap());
        assert!(!info.description.is_empty());
    }

    #[test]
    fn a_file_without_version_information_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.exe");
        std::fs::write(&path, b"not a program").unwrap();
        assert!(read(&path).is_none());
    }
}
