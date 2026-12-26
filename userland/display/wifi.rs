// SPDX-License-Identifier: Apache-2.0
//! The networks around, asked of the Wi-Fi driver while the page about them is open.
//! Nothing here waits for the driver.

use alloc::collections::VecDeque;
use alloc::string::String;
use zelqa_desktop::{WifiAsk, WifiSign};
use zelqa_rt::{
    bell, close, gate_create, pending, recv, reg_lookup, share, try_send, try_send_handle,
    uptime_ns,
};
use zelqa_wifi::talk;

/// How often the driver is asked to listen again.
const AGAIN_NS: u64 = 15_000_000_000;
const EARLY_NS: u64 = 180_000_000_000;

#[derive(Default)]
pub struct Wifi {
    /// The driver's Gate, and the one it answers on.
    driver: Option<(u64, u64)>,
    told: zelqa_window::Told,
    asked: u64,
    /// The driver's last list: a network on each line.
    pub list: String,
    /// How it stands with the connection: a digit, and the network's name on a line of
    /// its own.
    pub standing: String,
    stands: zelqa_window::Told,
    /// The driver's own words on the last joining.
    pub log: String,
    logged: zelqa_window::Told,
    /// What the driver has not taken yet.
    queue: VecDeque<([u8; 16], usize)>,
}

fn failed(result: u64) -> bool {
    result >= u64::MAX - 64
}

impl Wifi {
    /// Whether the driver has yet to give its name: it does when the card has started. It
    /// is looked for in the first minutes, and later while the page is open.
    pub fn seeking(&self, open: bool) -> bool {
        let early = uptime_ns() < EARLY_NS;
        self.driver.is_none() && (open || early) && zelqa_rt::radio().0 != 0
    }

    /// How it stands, for the sign in the top bar; `None` without a card.
    pub fn sign(&self) -> Option<WifiSign> {
        (zelqa_rt::radio().0 != 0).then(|| match self.standing.as_bytes().first() {
            Some(b'1' | b'7') => WifiSign::Joining,
            Some(b'2') => WifiSign::Joined,
            _ => WifiSign::Alone,
        })
    }

    /// Whether something waits for the driver to take it.
    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    /// Asks the driver to join a network or to leave it.
    pub fn ask(&mut self, ask: &WifiAsk) {
        match ask {
            WifiAsk::Join(both) => {
                self.queue.extend(talk::pieces(talk::JOIN, both.as_bytes()));
            }
            WifiAsk::Leave => {
                let mut message = [0u8; 16];
                message[0] = talk::LEAVE;
                self.queue.push_back((message, 1));
            }
        }
    }

    /// Asks when it is time to, and takes in what came. `true` when something is new.
    pub fn go(&mut self, open: bool, input: u64) -> bool {
        if self.seeking(open) {
            self.driver = greet(input);
        }
        let Some((driver, from)) = self.driver else {
            return false;
        };
        let now = uptime_ns();
        if open && now.saturating_sub(self.asked) > AGAIN_NS {
            // One that does not take it is asked at the next turn.
            if !failed(try_send(driver, &[talk::AGAIN])) {
                self.asked = now;
            }
        }
        while let Some((message, length)) = self.queue.front() {
            if failed(try_send(driver, &message[..*length])) {
                break;
            }
            self.queue.pop_front();
        }
        let mut new = false;
        while pending(from) > 0 {
            let mut message = [0u8; 32];
            let n = recv(from, &mut message);
            if failed(n) {
                break;
            }
            let message = message.get(..n as usize).unwrap_or(&[]);
            for (kind, told, known) in [
                (talk::LIST, &mut self.told, &mut self.list),
                (talk::STANDING, &mut self.stands, &mut self.standing),
                (talk::LOG, &mut self.logged, &mut self.log),
            ] {
                let piece = talk::piece(kind, message);
                if let Some(text) = piece.and_then(|(last, data)| told.take(last, data)) {
                    new |= text != *known;
                    *known = text;
                }
            }
        }
        new
    }
}

/// Finds the driver and gives it a Gate to answer on.
fn greet(input: u64) -> Option<(u64, u64)> {
    let driver = reg_lookup(talk::SERVICE);
    if failed(driver) {
        return None;
    }
    let from = gate_create();
    let to = if failed(from) { from } else { share(from) };
    let given = !failed(to)
        && bell(from, input) == 0
        && !failed(try_send_handle(driver, &[talk::HELLO], to));
    if given {
        return Some((driver, from));
    }
    for handle in [to, from, driver] {
        if !failed(handle) {
            let _ = close(handle);
        }
    }
    None
}
