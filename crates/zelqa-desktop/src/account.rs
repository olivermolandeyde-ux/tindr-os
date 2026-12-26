// SPDX-License-Identifier: Apache-2.0
//! The user of the machine, as the desktop holds it: what the settings app has handed
//! over, the record that is kept, and whether the screen is locked. The password is held
//! only from when it comes until it is used, and is written over with zeros then.

use crate::{Desktop, Key};
use alloc::string::String;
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
    pub const NOT_KEPT: u32 = 8;
    pub const NAME_LONG: u32 = 9;
}

#[derive(Clone)]
struct Secret {
    bytes: [u8; MOST_SAID],
    len: usize,
}

impl Secret {
    fn set(&mut self, text: &str) {
        self.wipe();
        if let Some(room) = self.bytes.get_mut(..text.len()) {
            room.copy_from_slice(text.as_bytes());
            self.len = text.len();
        }
    }

    fn push(&mut self, c: char) {
        let letters = core::str::from_utf8(&self.bytes[..self.len]);
        if letters.map_or(0, |p| p.chars().count()) >= zelqa_user::MOST_PASSWORD {
            return;
        }
        if let Some(room) = self.bytes.get_mut(self.len..self.len + c.len_utf8()) {
            c.encode_utf8(room);
            self.len += c.len_utf8();
        }
    }

    fn pop(&mut self) {
        let written = core::str::from_utf8(&self.bytes[..self.len]);
        let last = written.ok().and_then(|p| p.chars().next_back());
        let shorter = self.len - last.map_or(0, char::len_utf8);
        self.bytes[shorter..self.len].fill(0);
        self.len = shorter;
    }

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
    /// The password there is, handed over with a new one.
    old: Secret,
    salt: Option<[u8; zelqa_user::SALT]>,
    failures: u32,
    /// Seconds since start before which no password is tried.
    wait_until: u64,
    locked: bool,
    /// The sign-in screen is shown to be looked at; any key or click ends it.
    preview: bool,
    /// The page about a forgotten password is shown instead of the field.
    forgot: bool,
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
            old: Secret {
                bytes: [0; MOST_SAID],
                len: 0,
            },
            salt: None,
            failures: 0,
            wait_until: 0,
            locked: false,
            preview: false,
            forgot: false,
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

    /// Puts the sign-in screen over everything. What is open stays open behind it,
    /// and nothing of it is shown or reached.
    fn lock(&mut self) {
        self.close_overlays();
        self.dragging = None;
        // What was typed or pressed before, and not yet passed on, goes no further.
        self.hosted.forget_input();
        self.account.secret.wipe();
        self.account.answer = answer::NONE;
        self.account.locked = true;
    }

    /// True while the sign-in screen is what the screen shows.
    pub(crate) fn sign_in_shows(&self) -> bool {
        self.account.locked || self.account.preview
    }

    /// Shows the sign-in screen to somebody who is signed in, or takes it away again.
    pub(crate) fn preview_sign_in(&mut self, on: bool) {
        self.account.preview = on && !self.account.locked;
    }

    /// A key while the sign-in screen is up.
    pub(crate) fn sign_in_key(&mut self, key: Key) {
        if !self.account.locked {
            if matches!(key, Key::Enter | Key::Escape) {
                self.account.preview = false;
            }
            return;
        }
        if self.account.forgot {
            self.forgot_key(key);
            return;
        }
        // The keyboard's way to the link about a forgotten password.
        if key == Key::Tab && self.may_have_forgotten() {
            self.show_forgot(true);
            return;
        }
        let secret = &mut self.account.secret;
        match key {
            Key::Char(c) => secret.push(c),
            Key::Space => secret.push(' '),
            Key::Backspace => secret.pop(),
            Key::Escape => secret.wipe(),
            Key::Enter => {
                if secret.len > 0 {
                    self.log_in();
                }
                return;
            }
            _ => return,
        }
        // What was said about the last try is not said about the next.
        self.account.answer = answer::NONE;
    }

    /// After this many wrong passwords in a row, help for a forgotten one is offered.
    pub(crate) fn may_have_forgotten(&self) -> bool {
        self.account.locked && self.account.failures >= 3
    }

    pub(crate) fn forgot_shows(&self) -> bool {
        self.account.forgot
    }

    pub(crate) fn show_forgot(&mut self, on: bool) {
        self.account.forgot = on && self.may_have_forgotten();
        self.mail.code.clear();
        self.mail.word = crate::mail_word::NONE;
        self.account.secret.wipe();
        self.account.answer = answer::NONE;
    }

    /// Letters of the password written so far.
    pub(crate) fn password_letters(&self) -> usize {
        let written = &self.account.secret.bytes[..self.account.secret.len];
        core::str::from_utf8(written).map_or(0, |p| p.chars().count())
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

    /// The record could not be written: there is no user after all, and it is said.
    pub fn user_not_kept(&mut self) {
        self.account.user = None;
        self.account.locked = false;
        self.account.answer = answer::NOT_KEPT;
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
            field::PASSWORD => self.account.secret.set(text),
            field::OLD => self.account.old.set(text),
            field::EMAIL => self.mail.pending = text.chars().take(254).collect(),
            field::CODE => self.mail.code = text.chars().take(8).collect(),
            _ => {}
        }
    }

    /// Makes the user from the name and the password handed over. There is one user,
    /// and a second is not made over it.
    pub fn make_user(&mut self) -> u32 {
        let account = &mut self.account;
        let password = core::str::from_utf8(&account.secret.bytes[..account.secret.len]);
        if account.user.is_none() && account.name.trim().len() > zelqa_user::MOST_NAME {
            account.secret.wipe();
            account.answer = answer::NAME_LONG;
            return account.answer;
        }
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
        if account.answer == answer::DONE {
            account.locked = false;
        }
        account.answer
    }

    /// A code from the user's own address has been believed.
    pub(crate) fn let_in_by_code(&mut self) {
        self.account.secret.wipe();
        self.account.failures = 0;
        self.account.forgot = false;
        self.account.locked = false;
        self.mail.may_reset = true;
        self.mail.sent_to_lock = false;
        self.notify(
            "Du er logget inn",
            "Lag et nytt passord under Innstillinger → Bruker",
        );
    }

    /// Puts the password handed over in place of the old one. The old one is asked for,
    /// except right after signing in with a code.
    pub(crate) fn new_password(&mut self) {
        let account = &mut self.account;
        let old = core::str::from_utf8(&account.old.bytes[..account.old.len]);
        let allowed = self.mail.may_reset
            || account
                .user
                .as_ref()
                .is_some_and(|u| old.is_ok_and(|p| u.verify(p)));
        account.old.wipe();
        let password = core::str::from_utf8(&account.secret.bytes[..account.secret.len]);
        let made = match (&account.user, account.salt) {
            (Some(user), Some(salt)) if allowed => {
                User::new(user.name(), password.unwrap_or(""), salt)
            }
            _ => Err(Refused::NoRoom),
        };
        account.answer = match made {
            Ok(user) => {
                account.user = Some(user);
                account.salt = None;
                self.mail.may_reset = false;
                self.mail.word = crate::mail_word::PASSWORD_SET;
                answer::DONE
            }
            Err(Refused::TooShort) => answer::TOO_SHORT,
            Err(Refused::TooLong) => answer::TOO_LONG,
            Err(_) if !allowed => answer::WRONG,
            Err(_) => answer::NO_ROOM,
        };
        account.secret.wipe();
    }

    /// True when no password is held.
    #[cfg(test)]
    pub(crate) fn password_forgotten(&self) -> bool {
        let secret = &self.account.secret;
        secret.len == 0 && secret.bytes.iter().all(|&b| b == 0)
    }
}
