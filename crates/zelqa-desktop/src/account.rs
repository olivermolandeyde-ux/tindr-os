// SPDX-License-Identifier: Apache-2.0
//! The user of the machine, as the desktop holds it: what the settings app has handed
//! over, the record that is kept, and whether the screen is locked. The password is held
//! only from when it comes until it is used, and is written over with zeros then.

use crate::{AppId, Desktop, SIGN_IN_PREVIEW, Workspace};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_user::{Refused, User, wait_after};
use zelqa_window::{MOST_SAID, field};

/// What came of the last thing asked for, as the settings app is told.
pub mod answer {
    pub const NONE: u32 = 0;
    pub const DONE: u32 = 1;
    pub const NAME: u32 = 2;
    pub const TOO_SHORT: u32 = 3;
    pub const TOO_LONG: u32 = 4;
    pub const WRONG: u32 = 5;
    pub const WAIT: u32 = 6;
    pub const NO_ROOM: u32 = 7;
}

#[derive(Clone)]
struct Secret {
    bytes: [u8; MOST_SAID],
    len: usize,
}

impl Secret {
    fn wipe(&mut self) {
        self.bytes = [0; MOST_SAID];
        // Black box, so that the writing is not left out as being for nothing.
        core::hint::black_box(&self.bytes);
        self.len = 0;
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[derive(Clone)]
pub(crate) struct Account {
    user: Option<User>,
    name: String,
    secret: Secret,
    salt: Option<[u8; zelqa_user::SALT]>,
    failures: u32,
    /// Seconds since start before which no password is tried.
    wait_until: u64,
    locked: bool,
    /// The windows there were when the screen was locked, and which workspace.
    behind: Option<(Vec<Workspace>, usize)>,
    answer: u32,
    /// Seconds since start, as last told.
    now: u64,
}

/// What it holds is never printed.
impl core::fmt::Debug for Account {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Account(locked: {})", self.locked)
    }
}

impl Default for Account {
    fn default() -> Self {
        Account {
            user: None,
            name: String::new(),
            secret: Secret {
                bytes: [0; MOST_SAID],
                len: 0,
            },
            salt: None,
            failures: 0,
            wait_until: 0,
            locked: false,
            behind: None,
            answer: answer::NONE,
            now: 0,
        }
    }
}

impl Desktop {
    /// The record kept from before. A user in it locks the screen. What is no record
    /// is no user.
    pub fn load_user(&mut self, record: &str) {
        self.account.user = User::read(record);
        if self.account.user.is_some() {
            self.lock();
        }
    }

    /// Puts everything away behind the sign-in screen, which the settings app draws.
    fn lock(&mut self) {
        if self.account.locked {
            return;
        }
        self.account.behind = Some((self.workspaces.clone(), self.current));
        self.workspaces = vec![Workspace::new("Hoved")];
        self.current = 0;
        self.close_overlays();
        self.dragging = None;
        self.account.locked = true;
        self.show_sign_in();
    }

    /// Opens the sign-in screen, also again when its app has stopped.
    pub(crate) fn show_sign_in(&mut self) {
        self.open_app(AppId::Settings);
        self.welcome = SIGN_IN_PREVIEW;
    }

    fn unlock(&mut self) {
        self.close_active();
        self.welcome = 0;
        self.account.locked = false;
        if let Some((workspaces, current)) = self.account.behind.take() {
            self.workspaces = workspaces;
            self.current = current;
        }
    }

    /// The record to keep, when there is a user.
    pub fn user_record(&self) -> Option<String> {
        self.account.user.as_ref().map(User::record)
    }

    pub fn user_name(&self) -> Option<&str> {
        self.account.user.as_ref().map(User::name)
    }

    pub fn locked(&self) -> bool {
        self.account.locked
    }

    /// What came of the last [`Desktop::make_user`] or [`Desktop::log_in`].
    pub fn account_answer(&self) -> u32 {
        self.account.answer
    }

    /// Seconds since start, which the wait after wrong passwords is counted in.
    pub fn set_uptime_seconds(&mut self, seconds: u64) {
        self.account.now = seconds;
    }

    /// Salt drawn at random, for the next user that is made. It is used once.
    pub fn offer_salt(&mut self, salt: [u8; zelqa_user::SALT]) {
        self.account.salt = Some(salt);
    }

    /// A name or a password the settings app handed over, by [`field`].
    pub fn said(&mut self, which: u8, text: &str) {
        match which {
            field::NAME => self.account.name = text.into(),
            field::PASSWORD => {
                let secret = &mut self.account.secret;
                secret.wipe();
                if let Some(room) = secret.bytes.get_mut(..text.len()) {
                    room.copy_from_slice(text.as_bytes());
                    secret.len = text.len();
                }
            }
            _ => {}
        }
    }

    /// Makes the user from the name and the password handed over. There is one user,
    /// and a second is not made over it.
    pub fn make_user(&mut self) -> u32 {
        let account = &mut self.account;
        let password = core::str::from_utf8(&account.secret.bytes[..account.secret.len]);
        let made = match (&account.user, account.salt) {
            (None, Some(salt)) => User::new(&account.name, password.unwrap_or(""), salt),
            _ => Err(Refused::NoRoom),
        };
        account.answer = match made {
            Ok(user) => {
                account.user = Some(user);
                account.salt = None;
                answer::DONE
            }
            Err(Refused::Name) => answer::NAME,
            Err(Refused::TooShort) => answer::TOO_SHORT,
            Err(Refused::TooLong) => answer::TOO_LONG,
            Err(Refused::NoRoom) => answer::NO_ROOM,
        };
        account.secret.wipe();
        account.answer
    }

    /// Tries the password handed over. After wrong ones in a row there is a wait in
    /// which none is looked at.
    pub fn log_in(&mut self) -> u32 {
        let account = &mut self.account;
        let now = account.now;
        let password = core::str::from_utf8(&account.secret.bytes[..account.secret.len]);
        account.answer = match &account.user {
            None => answer::NONE,
            Some(_) if now < account.wait_until => answer::WAIT,
            Some(user) if password.is_ok_and(|p| user.verify(p)) => {
                account.failures = 0;
                answer::DONE
            }
            Some(_) => {
                account.failures = account.failures.saturating_add(1);
                account.wait_until = now.saturating_add(wait_after(account.failures));
                answer::WRONG
            }
        };
        account.secret.wipe();
        let answer = account.answer;
        if answer == answer::DONE && self.account.locked {
            self.unlock();
        }
        answer
    }

    /// True when no password is held.
    #[cfg(test)]
    pub(crate) fn password_forgotten(&self) -> bool {
        let secret = &self.account.secret;
        secret.len == 0 && secret.bytes.iter().all(|&b| b == 0)
    }
}
