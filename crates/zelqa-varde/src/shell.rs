// SPDX-License-Identifier: Apache-2.0
//! The shell a terminal app talks to (`Shell`, contract V41.5). It runs in the app's own
//! process, with the app's own rights: nothing is started, and what a command cannot do
//! for the app it cannot do for the user either.

use alloc::string::String;
use alloc::vec::Vec;

use zelqa_shell::Files;
use zelqa_shell::session::Session;

use crate::host::{Status, System};

/// The longest line taken, and the most output kept that nobody has read.
const LINE: usize = 1024;
const UNREAD: usize = 128 * 1024;

/// The machine's files, as the shell sees them.
struct Machine<'a>(&'a mut dyn System);

impl Files for Machine<'_> {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        self.0.read(path).map_err(drop)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), ()> {
        self.0.write(path, data).map_err(drop)
    }
    fn touch(&mut self, path: &str) -> Result<(), ()> {
        match self.0.read(path) {
            Err(Status::NotFound) => self.write(path, b""),
            found => found.map(drop).map_err(drop),
        }
    }
    fn list(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        let mut out = Vec::new();
        for entry in self.0.list(path).map_err(drop)? {
            out.extend_from_slice(entry.name.as_bytes());
            if entry.folder {
                out.push(b'/');
            }
            out.push(b'\n');
        }
        Ok(out)
    }
    fn make_folder(&mut self, path: &str) -> Result<(), ()> {
        self.0.make_folder(path).map_err(drop)
    }
    fn remove(&mut self, path: &str) -> Result<(), ()> {
        self.0.remove(path).map_err(drop)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), ()> {
        self.0.rename(from, to).map_err(drop)
    }
}

/// A session and what has passed between it and the app.
#[derive(Debug)]
pub struct Shell {
    session: Session,
    /// What has been sent of the line that is being typed.
    typed: String,
    /// What the shell has written and the app has not read yet.
    output: String,
}

impl Shell {
    pub fn new(root: &str, system: &mut dyn System) -> Self {
        let mut session = Session::new(root);
        session.load(&mut Machine(system));
        let output = session.prompt();
        Shell {
            session,
            typed: String::new(),
            output,
        }
    }

    /// Takes what was typed; every finished line is run.
    pub fn write(&mut self, system: &mut dyn System, text: &str) {
        for c in text.chars() {
            // Tab asks for the line to be written out; the answer stands between
            // marks that no command writes: the line, then the names to choose from.
            if c == '\t' {
                let line = core::mem::take(&mut self.typed);
                let (written, names) = self.session.complete(&mut Machine(system), &line);
                self.output.push('\u{1}');
                self.output.push_str(&written);
                self.output.push('\u{1}');
                self.output.push_str(&names.join("  "));
                continue;
            }
            if c != '\n' {
                if self.typed.len() < LINE {
                    self.typed.push(c);
                }
                continue;
            }
            let line = core::mem::take(&mut self.typed);
            let said = self.session.line(&mut Machine(system), &line);
            self.output.push_str(&String::from_utf8_lossy(&said));
            if !self.output.is_empty() && !self.output.ends_with('\n') && !said.is_empty() {
                self.output.push('\n');
            }
            self.output.push_str(&self.session.prompt());
        }
        if self.output.len() > UNREAD {
            let mut from = self.output.len() - UNREAD;
            while !self.output.is_char_boundary(from) {
                from += 1;
            }
            self.output.drain(..from);
        }
    }

    pub fn has_output(&self) -> bool {
        !self.output.is_empty()
    }

    /// Up to `room` bytes of what has been written, whole characters.
    pub fn take(&mut self, room: usize) -> String {
        let mut n = self.output.len().min(room);
        while !self.output.is_char_boundary(n) {
            n -= 1;
        }
        self.output.drain(..n).collect()
    }
}
