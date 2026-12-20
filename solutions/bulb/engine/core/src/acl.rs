pub const USERS_SID: &str = "S-1-5-32-545";

const READ_CONTROL: u32 = 0x0002_0000;
const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;
const KEY_ENUMERATE_SUB_KEYS: u32 = 0x0008;
const KEY_NOTIFY: u32 = 0x0010;
const FILE_MODIFY: u32 = 0x0013_01BF;
const OBJECT_INHERIT_ACE: u32 = 0x1;
const CONTAINER_INHERIT_ACE: u32 = 0x2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    RegistryKey,
    Directory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    pub rights: u32,
    pub inheritance: u32,
}

#[must_use]
pub const fn users_grant(object: Object) -> Grant {
    match object {
        Object::RegistryKey => Grant {
            rights: READ_CONTROL
                | KEY_QUERY_VALUE
                | KEY_SET_VALUE
                | KEY_ENUMERATE_SUB_KEYS
                | KEY_NOTIFY,
            inheritance: 0,
        },
        Object::Directory => Grant {
            rights: FILE_MODIFY,
            inheritance: OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
        },
    }
}

#[must_use]
pub fn hklm_object_name(subkey: &str) -> String {
    format!("MACHINE\\{}", subkey.trim_start_matches('\\'))
}

#[cfg(windows)]
pub mod windows_acl {
    use super::{Grant, Object, USERS_SID};
    use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree, WIN32_ERROR};
    use windows::Win32::Security::Authorization::{
        ACCESS_MODE, ConvertStringSidToSidW, EXPLICIT_ACCESS_W, GetNamedSecurityInfoW,
        NO_MULTIPLE_TRUSTEE, REVOKE_ACCESS, SE_FILE_OBJECT, SE_OBJECT_TYPE, SE_REGISTRY_KEY,
        SET_ACCESS, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID,
        TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
    };
    use windows::Win32::Security::{
        ACE_FLAGS, ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    };
    use windows::core::{HSTRING, PWSTR};

    struct Local(*mut core::ffi::c_void);

    impl Drop for Local {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = LocalFree(Some(HLOCAL(self.0)));
                }
            }
        }
    }

    fn check(status: WIN32_ERROR, what: &str) -> anyhow::Result<()> {
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(anyhow::anyhow!(
                "{what}: {}",
                windows::core::Error::from(status.to_hresult())
            ))
        }
    }

    fn object_type(object: Object) -> SE_OBJECT_TYPE {
        match object {
            Object::RegistryKey => SE_REGISTRY_KEY,
            Object::Directory => SE_FILE_OBJECT,
        }
    }

    fn apply(name: &str, object: Object, mode: ACCESS_MODE, grant: Grant) -> anyhow::Result<()> {
        let name = HSTRING::from(name);
        let kind = object_type(object);
        let mut sid = PSID::default();
        unsafe { ConvertStringSidToSidW(&HSTRING::from(USERS_SID), &mut sid) }?;
        let _sid = Local(sid.0);
        let mut dacl: *mut ACL = core::ptr::null_mut();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        check(
            unsafe {
                GetNamedSecurityInfoW(
                    &name,
                    kind,
                    DACL_SECURITY_INFORMATION,
                    None,
                    None,
                    Some(&mut dacl),
                    None,
                    &mut descriptor,
                )
            },
            "reading the access list",
        )?;
        let _descriptor = Local(descriptor.0);
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: grant.rights,
            grfAccessMode: mode,
            grfInheritance: ACE_FLAGS(grant.inheritance),
            Trustee: TRUSTEE_W {
                pMultipleTrustee: core::ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                ptstrName: PWSTR(sid.0.cast()),
            },
        };
        let mut updated: *mut ACL = core::ptr::null_mut();
        check(
            unsafe { SetEntriesInAclW(Some(&[entry]), Some(dacl), &mut updated) },
            "building the access list",
        )?;
        let _updated = Local(updated.cast());
        check(
            unsafe {
                SetNamedSecurityInfoW(
                    &name,
                    kind,
                    DACL_SECURITY_INFORMATION,
                    None,
                    None,
                    Some(updated),
                    None,
                )
            },
            "writing the access list",
        )
    }

    pub fn grant_users(name: &str, object: Object) -> anyhow::Result<()> {
        apply(name, object, SET_ACCESS, super::users_grant(object))
    }

    pub fn revoke_users(name: &str, object: Object) -> anyhow::Result<()> {
        apply(name, object, REVOKE_ACCESS, super::users_grant(object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_grant_matches_query_set_and_read_key() {
        let g = users_grant(Object::RegistryKey);
        assert_eq!(g.rights, 0x0002_001B);
        assert_eq!(g.inheritance, 0);
    }

    #[test]
    fn directory_grant_is_inherited_modify() {
        let g = users_grant(Object::Directory);
        assert_eq!(g.rights, 0x0013_01BF);
        assert_eq!(g.inheritance, 0x3);
    }

    #[test]
    fn users_sid_is_the_builtin_alias() {
        assert_eq!(USERS_SID, "S-1-5-32-545");
    }

    #[test]
    fn hklm_names_use_the_machine_prefix() {
        assert_eq!(
            hklm_object_name("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\PersonalizationCSP"),
            "MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\PersonalizationCSP"
        );
        assert_eq!(hklm_object_name("\\SOFTWARE"), "MACHINE\\SOFTWARE");
    }
}
