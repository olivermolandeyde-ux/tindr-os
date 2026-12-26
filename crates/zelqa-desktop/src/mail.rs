// SPDX-License-Identifier: Apache-2.0
//! The user's e-mail address at the account service, and the way back in with a code
//! mailed there. The desktop only says what is to be sent and reads what came back:
//! somebody else carries it, and nothing that carrier says is believed. What lets in is
//! the service's signature over a challenge drawn here (`zelqa-konto`).

use crate::Desktop;
use alloc::format;
use alloc::string::String;
use zelqa_konto::{ADDRESS, Ask, SERVICE_KEY, email, hex32, is_code, is_hex32, signed_in};

/// What the settings app is told about the address, and the lock screen says.
pub mod word {
    pub const NONE: u32 = 0;
    pub const SENDING: u32 = 1;
    /// A code has been asked for. Whether it was sent is not said by the service.
    pub const SENT: u32 = 2;
    pub const CONFIRMED: u32 = 3;
    pub const BAD_ADDRESS: u32 = 4;
    pub const WRONG_CODE: u32 = 5;
    pub const NO_ANSWER: u32 = 6;
    pub const TOO_MANY: u32 = 7;
    /// The new password is in place.
    pub const PASSWORD_SET: u32 = 8;
    /// The address may only be changed with the user's password: it was wrong, or there
    /// is a wait after wrong ones.
    pub const WRONG_PASSWORD: u32 = 9;
    pub const WAIT: u32 = 10;
}

/// Which question is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Register,
    Confirm,
    Forgot,
    SignIn,
}

#[derive(Debug, Clone)]
pub(crate) struct Mail {
    /// This machine's name for itself at the service.
    machine: Option<String>,
    /// The address, once a code has shown that it is the user's.
    address: Option<String>,
    /// What is written, and the address a code was asked for with the password: only
    /// that one can be confirmed.
    pub(crate) pending: String,
    asked: Option<String>,
    /// Digits written: of a confirmation, or on the lock screen.
    pub(crate) code: String,
    challenge: String,
    random: Option<[u8; 16]>,
    outbox: Option<(Step, &'static str, String)>,
    waiting: Option<Step>,
    pub(crate) word: u32,
    /// A code has been asked for on the lock screen, so there is a field for it.
    pub(crate) sent_to_lock: bool,
    /// Signed in by a code: a new password may be chosen without the old one.
    pub(crate) may_reset: bool,
    key: [u8; 32],
}

impl Default for Mail {
    fn default() -> Self {
        Mail {
            machine: None,
            address: None,
            pending: String::new(),
            asked: None,
            code: String::new(),
            challenge: String::new(),
            random: None,
            outbox: None,
            waiting: None,
            word: word::NONE,
            sent_to_lock: false,
            may_reset: false,
            key: SERVICE_KEY,
        }
    }
}

impl Desktop {
    /// Random bytes drawn for the next name of the machine or the next challenge.
    pub fn offer_random(&mut self, random: [u8; 16]) {
        self.mail.random = Some(random);
    }

    /// True when the random bytes offered have been used and more are wanted.
    pub fn wants_random(&self) -> bool {
        self.mail.random.is_none()
    }

    /// What was kept about the address. What is no such record is none.
    pub fn load_mail(&mut self, record: &str) {
        let line = |name: &str| record.lines().find_map(|l| l.strip_prefix(name));
        let machine = line("maskin=").filter(|m| is_hex32(m));
        let address = line("epost=").and_then(email);
        if let (Some(machine), Some(address)) = (machine, address) {
            self.mail.machine = Some(machine.into());
            self.mail.address = Some(address);
        }
    }

    /// What to keep, once an address is confirmed.
    pub fn mail_record(&self) -> Option<String> {
        let (machine, address) = (self.mail.machine.as_ref()?, self.mail.address.as_ref()?);
        Some(format!("maskin={machine}\nepost={address}\n"))
    }

    /// The address registered, for its owner to see.
    pub fn mail_address(&self) -> Option<&str> {
        self.mail.address.as_deref()
    }

    pub fn mail_confirmed(&self) -> bool {
        self.mail.address.is_some()
    }

    pub fn mail_word(&self) -> u32 {
        self.mail.word
    }

    /// The next question for the service: the address to post to, and what. Its answer
    /// is owed with [`Desktop::account_reply`].
    pub fn account_request(&mut self) -> Option<(String, String)> {
        let (step, path, body) = self.mail.outbox.take()?;
        self.mail.waiting = Some(step);
        Some((format!("{ADDRESS}{path}"), body))
    }

    /// One question at a time: another is on its way.
    fn mail_busy(&self) -> bool {
        self.mail.waiting.is_some() || self.mail.outbox.is_some()
    }

    fn put(&mut self, step: Step, ask: Ask<'_>) -> bool {
        if self.mail_busy() {
            return false;
        }
        match ask.request() {
            Some((path, body)) => {
                self.mail.outbox = Some((step, path, body));
                self.mail.word = word::SENDING;
                true
            }
            None => false,
        }
    }

    /// Asks for a code to the address written, to show that it is the user's. Who has
    /// that address can let themselves in, so the password is asked for first.
    pub(crate) fn mail_register(&mut self) {
        if self.mail_busy() {
            return;
        }
        let Some(address) = email(&self.mail.pending) else {
            self.mail.word = word::BAD_ADDRESS;
            return;
        };
        if let Some(why) = self.old_password_refused() {
            self.mail.word = match why {
                crate::account_answer::WAIT => word::WAIT,
                _ => word::WRONG_PASSWORD,
            };
            return;
        }
        self.mail.asked = Some(address.clone());
        self.put(Step::Register, Ask::Register { email: &address });
    }

    /// Hands the code of that mail back, and with it the machine's name.
    pub(crate) fn mail_confirm(&mut self) {
        if self.mail_busy() {
            return;
        }
        let Some(address) = self.mail.asked.clone() else {
            return;
        };
        if self.mail.machine.is_none() {
            let Some(random) = self.mail.random.take() else {
                return;
            };
            self.mail.machine = Some(hex32(random));
        }
        let code = self.mail.code.clone();
        let machine = self.mail.machine.clone().unwrap_or_default();
        if !is_code(&code) {
            self.mail.word = word::WRONG_CODE;
            return;
        }
        let ask = Ask::Confirm {
            email: &address,
            code: &code,
            machine: &machine,
        };
        self.put(Step::Confirm, ask);
        self.mail.code.clear();
    }

    /// On the lock screen: a code to the confirmed address, the first or a new one.
    pub(crate) fn mail_forgot(&mut self) {
        self.mail.code.clear();
        let Some(machine) = self.mail.machine.clone() else {
            return;
        };
        if self.mail.address.is_some() {
            self.put(Step::Forgot, Ask::Forgot { machine: &machine });
        }
    }

    /// On the lock screen: the code, for a signature over a new challenge.
    pub(crate) fn mail_sign_in(&mut self) {
        if self.mail_busy() {
            return;
        }
        let (Some(machine), code) = (self.mail.machine.clone(), self.mail.code.clone()) else {
            return;
        };
        if !is_code(&code) {
            self.mail.word = word::WRONG_CODE;
            return;
        }
        let Some(random) = self.mail.random.take() else {
            return;
        };
        let challenge = hex32(random);
        self.mail.challenge = challenge.clone();
        let ask = Ask::SignIn {
            machine: &machine,
            code: &code,
            challenge: &challenge,
        };
        self.put(Step::SignIn, ask);
        self.mail.code.clear();
    }

    /// What the service answered to the last question; `status` 0 when nothing came.
    pub fn account_reply(&mut self, status: u16, body: &[u8]) {
        let Some(step) = self.mail.waiting.take() else {
            return;
        };
        self.mail.word = match (step, status) {
            (_, 0) => word::NO_ANSWER,
            (_, 429) => word::TOO_MANY,
            (Step::Register | Step::Forgot, 200) => {
                self.mail.sent_to_lock |= step == Step::Forgot;
                word::SENT
            }
            (Step::Register, 400) => word::BAD_ADDRESS,
            (Step::Confirm, 200) => {
                self.mail.address = self.mail.asked.take();
                word::CONFIRMED
            }
            (Step::Confirm | Step::SignIn, 400 | 403) => word::WRONG_CODE,
            (Step::SignIn, 200) => {
                let machine = self.mail.machine.clone().unwrap_or_default();
                // Only the signature counts, whatever else is said.
                if signed_in(body, &self.mail.key, &machine, &self.mail.challenge) {
                    self.let_in_by_code();
                    word::NONE
                } else {
                    word::NO_ANSWER
                }
            }
            _ => word::NO_ANSWER,
        };
        // A challenge is answered once.
        if step == Step::SignIn {
            self.mail.challenge.clear();
        }
    }

    #[cfg(test)]
    pub(crate) fn trust_key(&mut self, key: [u8; 32]) {
        self.mail.key = key;
    }
}
