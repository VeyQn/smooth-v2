//! The persistent task can only point at the installed copy of the small
//! helper. Never copy from a caller, the download cache or a user profile.
use super::*;
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::{fs::MetadataExt, io::FromRawHandle};
use std::path::Path;
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;

pub const FILE: &str = "desktop-bar-win-key.exe";

pub fn directory(sid: &str) -> Result<PathBuf> {
    // Use the native machine setting, never an environment variable or a
    // path from the requesting account. Require a real local Program Files.
    let root = desktop_bar_platform::util::reg_text(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion", "ProgramFilesDir").ok_or(E_ACCESSDENIED)?;
    ensure(sid.starts_with("S-1-") && sid[2..].bytes().all(|b| b == b'-' || b.is_ascii_digit()))?;
    let drive = root.get(..3).ok_or(E_ACCESSDENIED)?;
    ensure(drive.ends_with(":\\") && !root.contains(['%', '$', '"']) && Path::new(&root).components().count() == 3)?;
    ensure(unsafe { GetDriveTypeW(&HSTRING::from(drive)) } == 3 && desktop_bar_platform::clipboard::local_path(&root))?;
    Ok(Path::new(&root).join(format!("Desktop Bar Windows Key - {sid}")))
}

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0 .0)));
            }
        }
    }
}

impl Descriptor {
    fn new(sid: &str, directory: bool) -> Result<Self> {
        let flags = if directory { "OICI" } else { "" };
        let sddl = format!("O:BAG:BAD:P(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)(A;{flags};FRFX;;;{sid})");
        let mut sd = Self(PSECURITY_DESCRIPTOR::default());
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(sddl), SDDL_REVISION_1, &mut sd.0, None)? }
        Ok(sd)
    }
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.0 .0, bInheritHandle: false.into() }
    }
}

fn privileged(sid: PSID) -> bool {
    unsafe { !sid.is_invalid() && (IsWellKnownSid(sid, WinBuiltinAdministratorsSid).as_bool() || IsWellKnownSid(sid, WinLocalSystemSid).as_bool()) }
}

fn locked_acl(acl: *const ACL) -> Result<()> {
    // Reject unknown layouts, null ACLs, write permissions and any owner
    // outside Administrators/System. A split admin token still owns its SID.
    unsafe {
        ensure(!acl.is_null() && IsValidAcl(acl).as_bool() && (*acl).AceCount != 0)?;
        for i in 0..(*acl).AceCount {
            let mut ptr = std::ptr::null_mut();
            GetAce(acl, u32::from(i), &mut ptr)?;
            let header = &*ptr.cast::<ACE_HEADER>();
            ensure(u32::from(header.AceType) == ACCESS_ALLOWED_ACE_TYPE && usize::from(header.AceSize) >= size_of::<ACCESS_ALLOWED_ACE>())?;
            let ace = &*ptr.cast::<ACCESS_ALLOWED_ACE>();
            let sid = PSID((&raw const ace.SidStart).cast_mut().cast());
            // FR | FX, including read-control and synchronize. In particular
            // never accept write-DACL, delete-child, generic write or owner.
            ensure(privileged(sid) || ace.Mask & !0x0012_00a9 == 0)?;
        }
    }
    Ok(())
}

fn check(path: &Path, directory: bool) -> Result<()> {
    ensure(path.to_str().is_some_and(desktop_bar_platform::clipboard::local_path))?;
    let m = fs::symlink_metadata(path)?;
    ensure(m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 && m.is_dir() == directory)?;
    let mut owner = PSID::default();
    let mut dacl = std::ptr::null_mut();
    let mut sd = Descriptor(PSECURITY_DESCRIPTOR::default());
    unsafe {
        GetNamedSecurityInfoW(&HSTRING::from(path.as_os_str()), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, Some(&mut owner), None, Some(&mut dacl), None, &mut sd.0)
            .ok()?;
    }
    ensure(privileged(owner))?;
    locked_acl(dacl)
}

pub fn verify(dir: &Path, hash: &str) -> Result<File> {
    check(dir, true)?;
    let path = dir.join(FILE);
    check(&path, false)?;
    let (lock, bytes) = crate::guard::open_image(&path)?;
    ensure(crate::guard::digest(&bytes)? == hash)?;
    Ok(lock)
}

/// Only a newly created, protected directory or one we can fully verify.
/// Never overwrite an existing path. An interrupted setup can reuse identical bytes.
pub fn install(dir: &Path, sid: &str, hash: &str) -> Result<bool> {
    let sd = Descriptor::new(sid, true)?;
    match unsafe { CreateDirectoryW(&HSTRING::from(dir.as_os_str()), Some(&sd.attributes())) } {
        Ok(()) => {}
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => {}
        Err(e) => return Err(e),
    }
    check(dir, true)?;
    let path = dir.join(FILE);
    let sd = Descriptor::new(sid, false)?;
    let h = unsafe { CreateFileW(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0, FILE_SHARE_NONE, Some(&sd.attributes()), CREATE_NEW, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, None) };
    let mut f = match h {
        Ok(h) => unsafe { File::from_raw_handle(h.0) },
        Err(e) if e.code() == ERROR_FILE_EXISTS.to_hresult() => {
            verify(dir, hash)?;
            return Ok(false);
        }
        Err(e) => return Err(e),
    };
    let written = f.write_all(crate::guard::key_image()).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = written {
        let _ = fs::remove_file(&path);
        return Err(e.into());
    }
    verify(dir, hash)?;
    Ok(true)
}

pub fn remove(dir: &Path, hash: &str) -> Result<()> {
    drop(verify(dir, hash)?);
    fs::remove_file(dir.join(FILE))?;
    // No recursive deletion. Preserve anything unrelated that an
    // administrator may have put in this directory.
    let _ = fs::remove_dir(dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_protected_helper_descriptors() {
        let sid = crate::signin::current_user().unwrap();
        for dir in [false, true] {
            let sd = Descriptor::new(&sid, dir).unwrap();
            unsafe {
                let (mut present, mut defaulted) = (false.into(), false.into());
                let mut dacl = std::ptr::null_mut();
                GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted).unwrap();
                assert!(present.as_bool());
                locked_acl(dacl).unwrap();
                let mut ptr = std::ptr::null_mut();
                GetAce(dacl, 2, &mut ptr).unwrap();
                (*ptr.cast::<ACCESS_ALLOWED_ACE>()).Mask |= 2;
                assert!(locked_acl(dacl).is_err());
            }
        }
        assert!(locked_acl(std::ptr::null()).is_err());
        assert!(directory(&sid).unwrap().is_absolute());
        assert!(directory(r"S-1-5-22\..\temp").is_err());
    }
}
