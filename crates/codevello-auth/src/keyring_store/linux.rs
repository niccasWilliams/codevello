//! Linux has two credential stores, and not every machine has both.
//!
//! The Secret Service of a desktop (GNOME Keyring, `KWallet`) keeps entries across a restart. The
//! kernel keyring works without a desktop session, but forgets them. So a secret goes to the
//! service, and to the kernel only where the service does not take it.

use keyring::keyutils::KeyutilsCredential;
use keyring::secret_service::SsCredential;
use keyring::{Entry, Error, Result};

pub struct LinuxEntry {
    /// `None` where the kernel keyring is out of reach, as in many containers. An entry in it
    /// is always the newest one: it goes away as soon as the service takes a later secret.
    kernel: Option<Entry>,
    service: Entry,
    /// The same entry of the service for reading and deleting. Without a target the search for
    /// it needs no default collection, which some systems lack.
    saved: Entry,
}

impl LinuxEntry {
    pub fn new(service: &str, account: &str) -> Result<Self> {
        let kernel = KeyutilsCredential::new_with_target(None, service, account).ok();
        let target = SsCredential::new_with_target(None, service, account)?;
        let saved = SsCredential::new_with_no_target(service, account)?;
        Ok(Self {
            kernel: kernel.map(|entry| Entry::new_with_credential(Box::new(entry))),
            service: Entry::new_with_credential(Box::new(target)),
            saved: Entry::new_with_credential(Box::new(saved)),
        })
    }

    pub fn get_password(&self) -> Result<String> {
        let missing = match self.kernel.as_ref().map(Entry::get_password) {
            Some(Ok(secret)) => return Ok(secret),
            Some(Err(error)) => Some(error),
            None => None,
        };
        match self.saved.get_password() {
            // No service on this machine: the kernel's answer is the only one. Any other error
            // is about an entry that exists, such as a keyring the user did not unlock.
            Err(Error::PlatformFailure(error)) => {
                Err(missing.unwrap_or(Error::PlatformFailure(error)))
            }
            answer => answer,
        }
    }

    pub fn set_password(&self, secret: &str) -> Result<()> {
        match (self.service.set_password(secret), &self.kernel) {
            (Ok(()), Some(kernel)) => {
                // Usually there is none; one that cannot be deleted cannot be read either.
                let _ = kernel.delete_credential();
                Ok(())
            }
            (Err(_), Some(kernel)) => kernel.set_password(secret),
            (saved, None) => saved,
        }
    }

    pub fn delete_credential(&self) -> Result<()> {
        if let Some(kernel) = &self.kernel {
            match kernel.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => {}
                Err(error) => return Err(error),
            }
        }
        match self.saved.delete_credential() {
            Err(Error::PlatformFailure(_)) => Ok(()),
            answer => answer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyring::mock::MockCredential;

    fn entry() -> Entry {
        Entry::new_with_credential(Box::new(MockCredential::default()))
    }

    fn fail_next(entry: &Entry, error: Error) {
        let mock = entry.get_credential().downcast_ref::<MockCredential>();
        mock.unwrap().set_error(error);
    }

    fn no_service() -> Error {
        Error::PlatformFailure("no D-Bus session".into())
    }

    fn locked() -> Error {
        Error::NoStorageAccess("the prompt was dismissed".into())
    }

    /// `service` and `saved` are one entry in reality and two here.
    fn stores() -> LinuxEntry {
        LinuxEntry {
            kernel: Some(entry()),
            service: entry(),
            saved: entry(),
        }
    }

    fn kernel(entry: &LinuxEntry) -> &Entry {
        entry.kernel.as_ref().unwrap()
    }

    #[test]
    fn a_secret_goes_to_the_service_and_replaces_the_kernels_copy() {
        let entry = stores();
        kernel(&entry).set_password("old").unwrap();

        entry.set_password("new").unwrap();

        assert_eq!(entry.service.get_password().unwrap(), "new");
        assert!(matches!(kernel(&entry).get_password(), Err(Error::NoEntry)));
    }

    #[test]
    fn a_secret_of_the_service_is_found_after_the_kernel_forgot_everything() {
        let entry = stores();
        entry.saved.set_password("kept").unwrap();
        assert_eq!(entry.get_password().unwrap(), "kept");
    }

    #[test]
    fn the_kernel_steps_in_for_a_service_that_is_missing_or_locked() {
        for error in [no_service(), locked()] {
            let entry = stores();
            entry.saved.set_password("before").unwrap();
            fail_next(&entry.service, error);

            entry.set_password("now").unwrap();

            assert_eq!(kernel(&entry).get_password().unwrap(), "now");
            assert_eq!(entry.get_password().unwrap(), "now", "the newer one wins");
        }
    }

    #[test]
    fn reading_tells_no_entry_from_one_that_stays_locked() {
        let entry = stores();
        fail_next(&entry.saved, no_service());
        assert!(matches!(entry.get_password(), Err(Error::NoEntry)));
        fail_next(&entry.saved, locked());
        assert!(matches!(
            entry.get_password(),
            Err(Error::NoStorageAccess(_))
        ));
    }

    #[test]
    fn deleting_removes_both_and_reports_what_it_could_not_remove() {
        let entry = stores();
        kernel(&entry).set_password("a").unwrap();
        entry.saved.set_password("b").unwrap();
        entry.delete_credential().unwrap();
        assert!(matches!(entry.get_password(), Err(Error::NoEntry)));

        fail_next(&entry.saved, no_service());
        entry.delete_credential().unwrap();
        fail_next(&entry.saved, locked());
        assert!(matches!(
            entry.delete_credential(),
            Err(Error::NoStorageAccess(_))
        ));
    }

    #[test]
    fn a_machine_without_any_store_says_so() {
        let entry = LinuxEntry {
            kernel: None,
            ..stores()
        };
        fail_next(&entry.service, no_service());
        fail_next(&entry.saved, no_service());
        assert!(matches!(
            entry.set_password("x"),
            Err(Error::PlatformFailure(_))
        ));
        assert!(matches!(
            entry.get_password(),
            Err(Error::PlatformFailure(_))
        ));
    }
}
