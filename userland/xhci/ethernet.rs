// SPDX-License-Identifier: Apache-2.0
//! A USB network card (CDC ECM): frames go in and out over two bulk endpoints, and to
//! and from the kernel's network stack. Nothing here waits for the card, so that the
//! keyboard and mouse are served all the while.

use super::{
    CMD_RESET_ENDPOINT, CMD_SET_TR_DEQUEUE, CMD_STOP_ENDPOINT, Controller, Device, Dma, Ring,
    TRB_IOC, TRB_NORMAL, alloc_page, dma_rd8, dma_wr8, wr32,
};
use zelqa_input::usb::Ethernet;

/// A page for each buffer; a frame with its header is at most 1514 bytes.
const BUFFER: u32 = 2048;
/// Buffers the card may fill before the driver has looked.
const WAITING: usize = 4;
/// Transfers in a row that may fail before the card is given up.
const MOST_FAILURES: u32 = 20;

pub struct Card {
    slot: u8,
    in_dci: u32,
    out_dci: u32,
    in_ring: Ring,
    out_ring: Ring,
    rx: [Dma; WAITING],
    tx: Dma,
    out_packet: u16,
    address: [u8; 6],
    /// The buffer the card fills next: they are used in turn.
    next: usize,
    sending: bool,
    registered: bool,
    /// Transfers that have failed since one last went well.
    failures: u32,
}

/// Chooses the card's configuration, reads its address and opens its endpoints.
pub fn set_up(ctl: &mut Controller, dev: &mut Device, card: Ethernet) -> Result<Card, &'static str> {
    ctl.control_transfer(dev, 0x00, 0x09, u16::from(card.config), 0, 0)?;
    // The address is a string, in US English.
    let value = 0x0300 | u16::from(card.address_string);
    ctl.control_transfer(dev, 0x80, 0x06, value, 0x0409, 26)?;
    let mut string = [0u8; 26];
    for (i, byte) in string.iter_mut().enumerate() {
        *byte = dma_rd8(dev.data.va + i as u64);
    }
    let address =
        zelqa_input::usb::ethernet_address(&string).ok_or("the USB network card has no address")?;
    let in_dci = u32::from(card.in_endpoint.0) * 2 + 1;
    let out_dci = u32::from(card.out_endpoint.0) * 2;
    let in_ring = Ring::new()?;
    let out_ring = Ring::new()?;
    ctl.configure_bulk_endpoints(
        dev,
        &in_ring,
        in_dci,
        card.in_endpoint.1,
        &out_ring,
        out_dci,
        card.out_endpoint.1,
    )?;
    ctl.control_transfer(
        dev,
        0x01,
        0x0b,
        u16::from(card.data_setting),
        u16::from(card.data_interface),
        0,
    )?;
    // Frames for this card, for everyone and for groups. A card that will not be told
    // keeps its own choice.
    let _ = ctl.control_transfer(dev, 0x21, 0x43, 0x000e, u16::from(card.control_interface), 0);
    Ok(Card {
        slot: dev.slot,
        in_dci,
        out_dci,
        in_ring,
        out_ring,
        rx: [alloc_page()?, alloc_page()?, alloc_page()?, alloc_page()?],
        tx: alloc_page()?,
        out_packet: card.out_endpoint.1,
        address,
        next: 0,
        sending: false,
        registered: false,
        failures: 0,
    })
}

impl Card {
    /// Gives the card to the kernel's network stack and lets it receive. False when
    /// there is another card already.
    pub fn open(&mut self, ctl: &Controller) -> Result<bool, &'static str> {
        if zelqa_rt::net_open(&self.address) != 0 {
            return Ok(false);
        }
        self.registered = true;
        for i in 0..WAITING {
            self.post(ctl, i)?;
        }
        Ok(true)
    }

    fn post(&mut self, ctl: &Controller, buffer: usize) -> Result<(), &'static str> {
        self.in_ring.reserve(1)?;
        self.in_ring
            .push(self.rx[buffer].pa, BUFFER, (TRB_NORMAL << 10) | TRB_IOC)?;
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        wr32(ctl.db + u64::from(self.slot) * 4, self.in_dci);
        Ok(())
    }

    /// Starts an endpoint over after a failed transfer: what waited on it is dropped,
    /// and it is asked anew. One lost packet must not end the card.
    fn restart(&mut self, ctl: &mut Controller, dci: u32) -> Result<(), &'static str> {
        let endpoint = dci << 6;
        // A halted endpoint is reset and a running one stopped; whichever does not fit
        // is refused, and either way it is then stopped and may be given a new place.
        let _ = ctl.command(CMD_RESET_ENDPOINT | endpoint, 0, self.slot, "");
        let _ = ctl.command(CMD_STOP_ENDPOINT | endpoint, 0, self.slot, "");
        let ring = match dci == self.in_dci {
            true => &self.in_ring,
            false => &self.out_ring,
        };
        let from = ring.dequeue_ptr();
        ctl.command(
            CMD_SET_TR_DEQUEUE | endpoint,
            from,
            self.slot,
            "the USB network card stopped",
        )?;
        if dci == self.in_dci {
            self.next = 0;
            for i in 0..WAITING {
                self.post(ctl, i)?;
            }
        } else {
            // The frame is lost, as the network loses others.
            self.sending = false;
        }
        Ok(())
    }

    /// Takes a finished transfer if it is the card's.
    pub fn take(&mut self, ctl: &mut Controller, event: &[u32; 4]) -> Result<bool, &'static str> {
        let slot = (event[3] >> 24) as u8;
        let dci = (event[3] >> 16) & 0x1f;
        if slot != self.slot || (dci != self.in_dci && dci != self.out_dci) {
            return Ok(false);
        }
        let code = event[2] >> 24;
        // 26 to 28 tell of what was dropped when the endpoint was stopped.
        if (26..=28).contains(&code) {
            return Ok(true);
        }
        // 13 is a short packet: a whole frame smaller than the buffer.
        if code != 1 && code != 13 {
            self.failures += 1;
            if self.failures > MOST_FAILURES {
                return Err("the USB network card stopped");
            }
            self.restart(ctl, dci)?;
            return Ok(true);
        }
        self.failures = 0;
        if dci == self.out_dci {
            self.sending = false;
            return Ok(true);
        }
        let left = event[2] & 0x00ff_ffff;
        let length = BUFFER.saturating_sub(left) as usize;
        let buffer = self.next;
        self.next = (self.next + 1) % WAITING;
        let mut frame = [0u8; BUFFER as usize];
        for (i, byte) in frame[..length].iter_mut().enumerate() {
            *byte = dma_rd8(self.rx[buffer].va + i as u64);
        }
        if length >= 14 {
            let _ = zelqa_rt::net_rx(&frame[..length]);
        }
        self.post(ctl, buffer)?;
        Ok(true)
    }

    /// Sends the next frame the kernel has, if the last one is away, and lets the
    /// kernel's network timers run.
    pub fn pump(&mut self, ctl: &Controller) -> Result<(), &'static str> {
        if !self.registered {
            return Ok(());
        }
        if !self.sending {
            let mut frame = [0u8; BUFFER as usize];
            let n = zelqa_rt::net_tx(&mut frame);
            if n > 0 && n <= u64::from(BUFFER) {
                let length = n as u32;
                for (i, &byte) in frame[..n as usize].iter().enumerate() {
                    dma_wr8(self.tx.va + i as u64, byte);
                }
                // A frame that fills its last packet is ended with an empty one.
                let empty_too = length % u32::from(self.out_packet) == 0;
                self.out_ring.reserve(2)?;
                let last = (TRB_NORMAL << 10) | TRB_IOC;
                if empty_too {
                    self.out_ring.push(self.tx.pa, length, TRB_NORMAL << 10)?;
                    self.out_ring.push(self.tx.pa, 0, last)?;
                } else {
                    self.out_ring.push(self.tx.pa, length, last)?;
                }
                core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
                wr32(ctl.db + u64::from(self.slot) * 4, self.out_dci);
                self.sending = true;
            }
        }
        let _ = zelqa_rt::net_rx(&[]);
        Ok(())
    }
}
