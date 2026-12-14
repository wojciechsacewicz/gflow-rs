use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

fn open_pipe() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "stdin pipe still open, send the entire job as JSON or close stdin for a positional prompt",
    )
}

pub fn stdin_ready(require_closed: bool) -> io::Result<bool> {
    #[cfg(unix)]
    {
        let mut fd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut fd, 1, 0) };
        if ready < 0 {
            return Err(io::Error::last_os_error());
        }
        if ready == 0 {
            return if require_closed {
                Err(open_pipe())
            } else {
                Ok(false)
            };
        }
        Ok(fd.revents & libc::POLLIN != 0)
    }
    #[cfg(windows)]
    {
        use std::{os::windows::io::AsRawHandle, ptr::null_mut};
        use windows_sys::Win32::{
            Storage::FileSystem::{FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType},
            System::Pipes::PeekNamedPipe,
        };
        let handle = io::stdin().as_raw_handle();
        match unsafe { GetFileType(handle) } {
            FILE_TYPE_DISK => Ok(true),
            FILE_TYPE_PIPE => {
                let mut available = 0;
                if unsafe {
                    PeekNamedPipe(
                        handle,
                        null_mut(),
                        0,
                        null_mut(),
                        &mut available,
                        null_mut(),
                    )
                } == 0
                {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::BrokenPipe {
                        return Ok(false);
                    }
                    return Err(error);
                }
                if available == 0 {
                    return if require_closed {
                        Err(open_pipe())
                    } else {
                        Ok(false)
                    };
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

pub fn directory() -> fs::DirBuilder {
    #[cfg(unix)]
    {
        let mut builder = fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
    }
    #[cfg(windows)]
    {
        fs::DirBuilder::new()
    }
}

pub fn file() -> fs::OpenOptions {
    let mut options = fs::File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options
}

#[cfg(target_os = "macos")]
pub fn clone_copy(source: &Path, dest: &Path) -> bool {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let (Ok(src), Ok(dst)) = (
        CString::new(source.as_os_str().as_bytes()),
        CString::new(dest.as_os_str().as_bytes()),
    ) else {
        return false;
    };
    unsafe { libc::clonefile(src.as_ptr(), dst.as_ptr(), 0) == 0 }
}

#[cfg(not(target_os = "macos"))]
pub fn clone_copy(_: &Path, _: &Path) -> bool {
    false
}

pub fn sync_dir(path: impl AsRef<Path>) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::File::open(path)?.sync_all()
    }
    #[cfg(windows)]
    {
        fs::metadata(path).map(|_| ())
    }
}

pub fn private(path: &Path) -> io::Result<bool> {
    let metadata = path.symlink_metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(metadata.is_dir() && metadata.permissions().mode() & 0o077 == 0)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Ok(metadata.is_dir()
            && metadata.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                == 0)
    }
}

#[cfg(windows)]
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let mut v: Vec<_> = path.as_os_str().encode_wide().collect();
    if v.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    v.push(0);
    Ok(v)
}

#[cfg(windows)]
pub fn protect(path: &Path) -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SetFileSecurityW,
        },
    };
    if !private(path)? {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let path = wide(path)?;
    let policy = windows_sys::core::w!("D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)");
    let mut descriptor = std::ptr::null_mut();
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            policy,
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let ok = SetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        );
        let err = io::Error::last_os_error();
        LocalFree(descriptor);
        if ok == 0 {
            return Err(err);
        }
    }
    Ok(())
}

pub fn publish(src: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(unix)]
    let ok = {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let src = CString::new(src.as_os_str().as_bytes())?;
        let dst = CString::new(dst.as_os_str().as_bytes())?;
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                src.as_ptr(),
                libc::AT_FDCWD,
                dst.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(target_os = "macos")]
        let result = unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_EXCL) };
        result == 0
    };
    #[cfg(windows)]
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileW(wide(src)?.as_ptr(), wide(dst)?.as_ptr())
            != 0
    };
    if ok {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn background(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
}

pub fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(windows)]
    {
        meta.is_file()
    }
}
pub fn available(name: &str) -> bool {
    let name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .any(|dir| executable(&dir.join(&name)))
}
pub fn browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GFLOW_RS_CHROME") {
        let path = PathBuf::from(path);
        return (path.is_absolute() && executable(&path)).then_some(path);
    }
    #[cfg(target_os = "linux")]
    let paths = [
        "/opt/google/chrome/chrome",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ]
    .map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let paths = [
        "Google Chrome",
        "Chromium",
        "Helium",
        "Microsoft Edge",
        "Brave Browser",
    ]
    .map(|name| PathBuf::from(format!("/Applications/{name}.app/Contents/MacOS/{name}")));
    #[cfg(windows)]
    let paths = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .flat_map(|base| {
            [
                "Google/Chrome/Application/chrome.exe",
                "Microsoft/Edge/Application/msedge.exe",
                "Chromium/Application/chrome.exe",
            ]
            .map(|p| PathBuf::from(&base).join(p))
        });
    paths.into_iter().find(|p| executable(p))
}

#[cfg(windows)]
pub fn private_stdio() -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    // A background batch inheriting the caller's stdout keeps the client's read open.
    for handle in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        if !handle.is_null()
            && handle != INVALID_HANDLE_VALUE
            && unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
