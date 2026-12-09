//! Windows directory creation with an explicit protected, inheritable DACL.
//! No installation-parent ACL is modified. A filesystem that cannot preserve
//! the current user's exclusive ACL is not suitable for automatic updates.
use super::{is_plain_dir, WORKSPACE_PREFIX};
use anyhow::{ensure, Context, Result};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io,
    mem::{offset_of, size_of, size_of_val},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr::{addr_of, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, HANDLE},
    Security::{
        AddAccessAllowedAceEx,
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        EqualSid, GetAce, GetSecurityDescriptorControl, GetTokenInformation, InitializeAcl,
        InitializeSecurityDescriptor, IsValidAcl, IsValidSid, SetSecurityDescriptorControl,
        SetSecurityDescriptorDacl, SetSecurityDescriptorOwner, TokenUser, ACCESS_ALLOWED_ACE, ACL,
        ACL_REVISION, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
        SECURITY_DESCRIPTOR, SE_DACL_PRESENT, SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateDirectoryW, FILE_ALL_ACCESS, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        FILE_SHARE_WRITE, READ_CONTROL,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

const INHERIT_CHILDREN: u32 = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;

fn checked(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

struct Token(HANDLE);
impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: OpenProcessToken returned this owned handle.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// The token user SID is stored inside an aligned, fixed-size heap buffer.
/// Moving the Vec does not invalidate the pointer supplied by Windows.
struct UserSid(Vec<usize>);
impl UserSid {
    fn current() -> Result<Self> {
        // SAFETY: GetCurrentProcess is a valid pseudo-handle. The output is
        // an owned token only after OpenProcessToken succeeds.
        let mut raw = null_mut();
        checked(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) })?;
        let token = Token(raw);
        // TOKEN_USER plus SECURITY_MAX_SID_SIZE (68 bytes) fits well within
        // this bound. usize alignment covers both TOKEN_USER and its SID.
        let mut buffer = vec![0usize; 64];
        let mut length = 0;
        checked(unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                size_of_val(buffer.as_slice()) as u32,
                &mut length,
            )
        })?;
        ensure!(
            (size_of::<TOKEN_USER>()..=size_of_val(buffer.as_slice())).contains(&(length as usize)),
            "invalid current-user token information"
        );
        let result = Self(buffer);
        let sid = result.sid();
        let start = result.0.as_ptr() as usize;
        let end = start + length as usize;
        let address = sid as usize;
        ensure!(
            address >= start && address.checked_add(8).is_some_and(|value| value <= end),
            "invalid token SID pointer"
        );
        // SAFETY: the SID header's 8 bytes are within the returned buffer.
        let count = unsafe { *((sid as *const u8).add(1)) } as usize;
        ensure!(
            count <= 15
                && address
                    .checked_add(8 + count * 4)
                    .is_some_and(|value| value <= end)
                && unsafe { IsValidSid(sid) } != 0,
            "invalid token SID"
        );
        Ok(result)
    }

    fn sid(&self) -> PSID {
        // SAFETY: a successful TokenUser call populated this aligned buffer.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
}

pub(super) fn create(parent: &Path) -> Result<PathBuf> {
    let user = UserSid::current().context("identify update workspace owner")?;
    let sid = user.sid();
    // A bounded, aligned ACL buffer. There is only one access-allowed ACE
    // with a SID of at most 68 bytes.
    let mut acl_data = [0u32; 128];
    let acl = acl_data.as_mut_ptr().cast::<ACL>();
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let sd = (&mut descriptor as *mut SECURITY_DESCRIPTOR).cast::<c_void>();
    // SAFETY: all output buffers are valid, aligned, and live through
    // CreateDirectoryW. The OS copies the descriptor during that call.
    unsafe {
        checked(InitializeAcl(
            acl,
            size_of_val(&acl_data) as u32,
            ACL_REVISION,
        ))?;
        checked(AddAccessAllowedAceEx(
            acl,
            ACL_REVISION,
            INHERIT_CHILDREN,
            FILE_ALL_ACCESS,
            sid,
        ))?;
        checked(InitializeSecurityDescriptor(sd, 1))?;
        checked(SetSecurityDescriptorOwner(sd, sid, 0))?;
        checked(SetSecurityDescriptorDacl(sd, 1, acl, 0))?;
        checked(SetSecurityDescriptorControl(
            sd,
            SE_DACL_PROTECTED,
            SE_DACL_PROTECTED,
        ))?;
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };

    for _ in 0..16 {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random)
            .map_err(|e| anyhow::anyhow!("generate workspace name: {e}"))?;
        let path = parent.join(format!(
            "{WORKSPACE_PREFIX}{}",
            super::super::release::hex(&random)
        ));
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        ensure!(!wide.contains(&0), "invalid Windows workspace path");
        wide.push(0);
        // SAFETY: the path is NUL-terminated and the descriptor's ACL and
        // SID storage are still alive. Creation applies the ACL atomically.
        if unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) } != 0 {
            return Ok(path);
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(code) if code == ERROR_ALREADY_EXISTS as i32 || code == ERROR_FILE_EXISTS as i32)
        {
            return Err(error).context("cannot create private Windows update workspace");
        }
    }
    anyhow::bail!("cannot allocate unique update workspace")
}

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: GetSecurityInfo allocates its descriptor with LocalAlloc.
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

pub(super) fn verified_handle(path: &Path) -> Result<File> {
    // Open the exact directory, not a junction/reparse target, and retain
    // a handle with no delete sharing for the lifetime of staging/working.
    // Request directory-data access to enforce the sharing mode: a handle
    // opened only for metadata and security information does not suffice.
    let file = OpenOptions::new()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .context("open update workspace for ACL verification")?;
    ensure!(
        is_plain_dir(&file.metadata()?),
        "invalid update workspace directory"
    );
    let user = UserSid::current()?;
    let mut owner = null_mut();
    let mut dacl = null_mut();
    let mut descriptor = Descriptor(null_mut());
    // SAFETY: the directory handle and output pointers are valid;
    // descriptor owns all returned ACE/owner memory until validation ends.
    let error = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor.0,
        )
    };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error as i32))
            .context("read update workspace ACL");
    }
    ensure!(
        !descriptor.0.is_null() && !owner.is_null() && !dacl.is_null(),
        "missing update workspace security descriptor"
    );
    // Only our exact owner-only DACL qualifies. This deliberately rejects
    // broad, inherited, null, object-specific or otherwise ambiguous ACLs.
    let mut control = 0;
    let mut revision = 0;
    unsafe {
        checked(GetSecurityDescriptorControl(
            descriptor.0,
            &mut control,
            &mut revision,
        ))?;
        ensure!(
            control & SE_DACL_PRESENT != 0,
            "update workspace has no DACL"
        );
        ensure!(
            IsValidAcl(dacl) != 0,
            "update workspace has an invalid DACL"
        );
        ensure!(
            control & SE_DACL_PROTECTED != 0,
            "update workspace DACL is not protected (control=0x{control:04x}, ACEs={})",
            (*dacl).AceCount
        );
        ensure!(
            IsValidSid(owner) != 0 && EqualSid(owner, user.sid()) != 0,
            "update workspace owner is not the current user"
        );
        ensure!(
            (*dacl).AceCount == 1,
            "update workspace DACL is not owner-only (ACEs={})",
            (*dacl).AceCount
        );
        let mut ace = null_mut();
        checked(GetAce(dacl, 0, &mut ace))?;
        ensure!(!ace.is_null(), "invalid update workspace ACE");
        let header = &*ace.cast::<windows_sys::Win32::Security::ACE_HEADER>();
        let sid_offset = offset_of!(ACCESS_ALLOWED_ACE, SidStart);
        let ace_size = usize::from(header.AceSize);
        ensure!(
            header.AceType == 0 // ACCESS_ALLOWED_ACE_TYPE
            && header.AceFlags == INHERIT_CHILDREN as u8
            && ace_size >= sid_offset + 8,
            "invalid update workspace ACE"
        );
        let entry = &*ace.cast::<ACCESS_ALLOWED_ACE>();
        let sid = addr_of!(entry.SidStart) as PSID;
        let count = *((sid as *const u8).add(1)) as usize;
        ensure!(
            entry.Mask == FILE_ALL_ACCESS
                && count <= 15
                && ace_size >= sid_offset + 8 + count * 4
                && IsValidSid(sid) != 0
                && EqualSid(sid, user.sid()) != 0,
            "update workspace allows another principal"
        );
    }
    Ok(file)
}
