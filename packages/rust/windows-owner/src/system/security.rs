use std::io;
use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_OBJECT_TYPE,
};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce, GetLengthSid,
    IsValidSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
};
use windows::core::HSTRING;

use super::error::failure;
use super::handle::raw;
use crate::sid::{MAX_BYTES, Sid};

const ALLOWED: u8 = 0;
const DENIED: u8 = 1;

pub struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    pub fn parse(text: &str) -> io::Result<Self> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the text ends with a zero and the result goes to a live local.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(text),
                SDDL_REVISION_1,
                &raw mut descriptor,
                None,
            )
        }
        .map_err(|error| failure(&error))?;
        Ok(Self(descriptor))
    }

    pub fn attributes(&self) -> io::Result<SECURITY_ATTRIBUTES> {
        Ok(SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).map_err(io::Error::other)?,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        })
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: Windows allocated the descriptor for this value, which frees it once.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

pub struct Protection {
    pub owner: Sid,
    pub accounts_with_access: Option<Vec<Sid>>,
}

pub fn protection(object: &impl AsRawHandle, kind: SE_OBJECT_TYPE) -> io::Result<Protection> {
    let mut owner = PSID::default();
    let mut access: *mut ACL = std::ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle is open and all results go to live locals.
    unsafe {
        GetSecurityInfo(
            raw(object),
            kind,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&raw mut owner),
            None,
            Some(&raw mut access),
            None,
            Some(&raw mut descriptor),
        )
    }
    .ok()
    .map_err(|error| failure(&error))?;
    let _descriptor = Descriptor(descriptor);
    // SAFETY: the owner and the list point into the descriptor, which lives until the end of this function.
    unsafe {
        Ok(Protection {
            owner: sid(owner)?,
            accounts_with_access: accounts_with_access(access)?,
        })
    }
}

unsafe fn accounts_with_access(list: *const ACL) -> io::Result<Option<Vec<Sid>>> {
    if list.is_null() {
        return Ok(None);
    }
    let mut accounts = Vec::new();
    // SAFETY: the caller passes a list that stays alive.
    for index in 0..u32::from(unsafe { (*list).AceCount }) {
        let mut entry = std::ptr::null_mut();
        // SAFETY: the index is below the number of entries and the result goes to a live local.
        unsafe { GetAce(list, index, &raw mut entry) }.map_err(|error| failure(&error))?;
        // SAFETY: every entry starts with this header.
        match unsafe { (*entry.cast::<ACE_HEADER>()).AceType } {
            DENIED => {}
            ALLOWED => {
                let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
                // SAFETY: an entry of this type has this layout and ends with the identifier.
                accounts.push(unsafe { sid(PSID((&raw mut (*entry).SidStart).cast())) }?);
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(accounts))
}

pub unsafe fn sid(pointer: PSID) -> io::Result<Sid> {
    // SAFETY: the caller passes a pointer to an identifier that stays alive.
    let length = unsafe {
        if !IsValidSid(pointer).as_bool() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        GetLengthSid(pointer)
    } as usize;
    if length > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // SAFETY: a valid identifier has this many bytes.
    let bytes = unsafe { std::slice::from_raw_parts(pointer.0.cast::<u8>(), length) };
    Sid::from_bytes(bytes).map_err(io::Error::other)
}
