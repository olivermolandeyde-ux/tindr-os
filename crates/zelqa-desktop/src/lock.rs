// SPDX-License-Identifier: Apache-2.0
//! The sign-in screen, straight on the wallpaper: the user's picture and name, and a
//! field for the password with an arrow in it. Enter or the arrow tries it. The
//! password never leaves the desktop.

use crate::{
    Desktop, FontStyle, Key, account_answer, draw_text, inside, look, mail_word, style, text_w, ts,
};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_design::Color;
use zelqa_gfx::{Canvas, Rect};

const WHITE: Color = Color::rgb(255, 255, 255);
/// Width and height of the password field at scale 1, and of the arrow in it.
const FIELD: (i32, i32) = (280, 40);
const ARROW: i32 = 30;
const PORTRAIT: i32 = 128;
/// The most dots shown: a long password does not run out of its field.
const DOTS: usize = 22;

/// The password field, on a screen of `w` by `h`.
fn field(w: i32, h: i32, k: i32) -> Rect {
    Rect::new(
        (w - FIELD.0 * k) / 2,
        h / 2 + 52 * k,
        FIELD.0 * k,
        FIELD.1 * k,
    )
}

/// The round button in the right end of the field.
fn arrow(w: i32, h: i32, k: i32) -> Rect {
    let f = field(w, h, k);
    let side = ARROW * k;
    let gap = (f.h - side) / 2;
    Rect::new(f.x + f.w - side - gap, f.y + gap, side, side)
}

/// The link that is offered after some wrong passwords, and on its page the way back.
fn link(w: i32, h: i32, k: i32) -> Rect {
    let f = field(w, h, k);
    Rect::new((w - 200 * k) / 2, f.y + f.h + 52 * k, 200 * k, 30 * k)
}

/// The way back from the page about a forgotten password, below its words.
fn back_link(w: i32, h: i32, k: i32) -> Rect {
    let r = link(w, h, k);
    Rect::new(r.x, r.y + 56 * k, r.w, r.h)
}

/// The arrow in the round button `a`.
fn draw_arrow(c: &mut Canvas<'_>, a: Rect, ink: Color, k: i32) {
    let (cx, cy) = (a.x + a.w / 2, a.y + a.h / 2);
    c.fill_round_rect(Rect::new(cx - 7 * k, cy - k, 13 * k, 2 * k), 0, ink, 255);
    for i in 0..6 * k {
        for side in [-1, 1] {
            let dot = Rect::new(cx + 6 * k - i, cy + side * i - k, 2 * k, 2 * k);
            c.fill_round_rect(dot, 0, ink, 255);
        }
    }
}

fn centred(c: &mut Canvas<'_>, text: &str, baseline: i32, st: FontStyle, color: Color, k: i32) {
    let x = (c.width() - text_w(text, st)) / 2;
    // A shade under it, so that it is read on a light part of the picture too.
    draw_text(c, text, x + k, baseline + k, st, Color::rgb(0, 0, 0));
    draw_text(c, text, x, baseline, st, color);
}

impl Desktop {
    /// Where the arrow is, for a pointer and for tests.
    pub fn sign_in_arrow_center(&self) -> (i32, i32) {
        let r = arrow(self.viewport_w, self.viewport_h, self.k());
        (r.x + r.w / 2, r.y + r.h / 2)
    }

    /// Where the way back from that page is.
    pub fn sign_in_back_center(&self) -> (i32, i32) {
        let r = back_link(self.viewport_w, self.viewport_h, self.k());
        (r.x + r.w / 2, r.y + r.h / 2)
    }

    /// Where the link about a forgotten password is.
    pub fn sign_in_forgot_center(&self) -> (i32, i32) {
        let r = link(self.viewport_w, self.viewport_h, self.k());
        (r.x + r.w / 2, r.y + r.h / 2)
    }

    pub(crate) fn sign_in_click(&mut self, x: i32, y: i32) {
        let (w, h, k) = (self.viewport_w, self.viewport_h, self.k());
        // A look at the screen ends with any click.
        if !self.locked() {
            self.sign_in_key(Key::Enter);
        } else if self.forgot_shows() {
            if inside(back_link(w, h, k), x, y) {
                self.show_forgot(false);
            } else if self.mail.sent_to_lock {
                if inside(arrow(w, h, k), x, y) {
                    self.mail_sign_in();
                } else if inside(link(w, h, k), x, y) {
                    self.mail_forgot();
                }
            } else if inside(field(w, h, k), x, y) {
                self.mail_forgot();
            }
        } else if inside(arrow(w, h, k), x, y) {
            self.sign_in_key(Key::Enter);
        } else if inside(link(w, h, k), x, y) {
            self.show_forgot(true);
        }
    }

    /// A key on the page about a forgotten password: the code is written there.
    pub(crate) fn forgot_key(&mut self, key: Key) {
        match key {
            Key::Escape => self.show_forgot(false),
            Key::Enter if !self.mail_confirmed() => self.show_forgot(false),
            Key::Enter if self.mail.sent_to_lock => self.mail_sign_in(),
            // The keyboard's way to a new code, when the first did not come or is too old.
            Key::Tab if self.mail.sent_to_lock => self.mail_forgot(),
            Key::Enter => self.mail_forgot(),
            Key::Char(c) if self.mail.sent_to_lock && c.is_ascii_digit() => {
                if self.mail.code.len() < 8 {
                    self.mail.code.push(c);
                }
            }
            Key::Backspace => {
                self.mail.code.pop();
            }
            _ => {}
        }
    }

    /// What is said on that page.
    fn forgot_word(&self) -> &'static str {
        match self.mail_word() {
            mail_word::SENDING => "Sender …",
            mail_word::SENT => "Koden kommer på e-post og virker i 10 minutter",
            mail_word::WRONG_CODE => "Feil eller utløpt kode",
            mail_word::NO_ANSWER => "Fikk ikke svar. Har maskinen nett?",
            mail_word::TOO_MANY => "For mange forsøk. Prøv igjen senere",
            _ => "",
        }
    }

    /// What is said about the last try.
    fn sign_in_word(&self) -> String {
        if !self.locked() {
            return "Slik ser innloggingen ut. Trykk Enter for å gå tilbake.".into();
        }
        match self.account_answer() {
            account_answer::WRONG => "Feil passord".into(),
            account_answer::WAIT => match self.seconds_to_wait() {
                0 => "Nå kan du prøve igjen".into(),
                1 => "Vent 1 sekund før du prøver igjen".into(),
                n => format!("Vent {n} sekunder før du prøver igjen"),
            },
            _ => String::new(),
        }
    }

    pub(crate) fn sign_in_lines(&self) -> Vec<String> {
        if self.forgot_shows() {
            return vec![format!(
                "sign-in forgot: email={} code-field={} digits={} word=\"{}\"",
                self.mail_confirmed(),
                self.mail.sent_to_lock,
                self.mail.code.len(),
                self.forgot_word()
            )];
        }
        let offered = if self.may_have_forgotten() {
            " forgot=offered (Tab)"
        } else {
            ""
        };
        vec![format!(
            "sign-in name=\"{}\" letters={} word=\"{}\"{offered}",
            self.user_name().unwrap_or(""),
            self.password_letters(),
            self.sign_in_word()
        )]
    }

    /// Draws the whole screen over the wallpaper.
    pub(crate) fn draw_sign_in(&self, c: &mut Canvas<'_>) {
        let (w, h, k) = (c.width(), c.height(), self.k());
        let p = crate::Theme::Dark
            .appearance()
            .with_contrast(self.prefs.contrast())
            .palette();
        let contrast = self.prefs.contrast();
        let black = Color::rgb(0, 0, 0);
        // The page with more to read on it is darker behind.
        let dim = match (contrast, self.forgot_shows()) {
            (true, _) => 190,
            (false, true) => 160,
            (false, false) => 80,
        };
        c.fill_round_rect(Rect::new(0, 0, w, h), 0, black, dim);

        let name = self.user_name().unwrap_or("Bruker");
        let face = Rect::new(
            (w - PORTRAIT * k) / 2,
            h / 2 - 150 * k,
            PORTRAIT * k,
            PORTRAIT * k,
        );
        match self.prefs.user() {
            0 => {
                // Without a picture: the first letter of the name on a plain disc.
                c.fill_round_rect(face, face.w / 2, p.surface, 235);
                let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
                let st = style(ts::TITLE * 2, ts::WEIGHT_BOLD, k);
                let x = face.x + (face.w - text_w(&letter, st)) / 2;
                draw_text(c, &letter, x, face.y + face.h / 2 + 18 * k, st, p.text);
            }
            number => look::portrait(c, number as usize - 1, face),
        }
        let st = style(ts::TITLE, ts::WEIGHT_BOLD, k);
        centred(c, name, face.y + face.h + 34 * k, st, WHITE, k);

        if self.forgot_shows() {
            self.draw_forgot(c, face.y + face.h + 34 * k, k);
            return;
        }
        let f = field(w, h, k);
        let edge = Rect::new(f.x - k, f.y - k, f.w + 2 * k, f.h + 2 * k);
        c.fill_round_rect(edge, edge.h / 2, WHITE, if contrast { 255 } else { 80 });
        c.fill_round_rect(f, f.h / 2, black, if contrast { 255 } else { 150 });
        let letters = self.password_letters();
        let body = style(ts::BODY, ts::WEIGHT_REGULAR, k);
        if letters == 0 {
            let faint = Color::rgb(190, 196, 204);
            draw_text(
                c,
                "Passord",
                f.x + 18 * k,
                f.y + f.h / 2 + 5 * k,
                body,
                faint,
            );
        }
        for i in 0..letters.min(DOTS) as i32 {
            let dot = Rect::new(
                f.x + 18 * k + i * 10 * k,
                f.y + f.h / 2 - 3 * k,
                6 * k,
                6 * k,
            );
            c.fill_round_rect(dot, 3 * k, WHITE, 255);
        }
        // A caret after what is written, so that the field is seen to take the keys.
        let after = f.x + 18 * k + letters.min(DOTS) as i32 * 10 * k;
        let caret = if letters == 0 { f.x + 13 * k } else { after };
        c.fill_round_rect(
            Rect::new(caret, f.y + 10 * k, 2 * k, f.h - 20 * k),
            0,
            p.accent,
            255,
        );
        // The arrow, lit when there is something to try.
        let a = arrow(w, h, k);
        let (ground, ink) = match letters {
            0 => (WHITE, WHITE),
            _ => (p.accent, Color::rgb(16, 18, 22)),
        };
        c.fill_round_rect(a, a.h / 2, ground, if letters == 0 { 45 } else { 255 });
        draw_arrow(c, a, ink, k);

        let word = self.sign_in_word();
        if !word.is_empty() {
            let width = text_w(&word, body) + 28 * k;
            let ground = Rect::new((w - width) / 2, f.y + f.h + 14 * k, width, 28 * k);
            c.fill_round_rect(ground, ground.h / 2, black, 170);
            centred(c, &word, f.y + f.h + 32 * k, body, WHITE, k);
        }
        if self.may_have_forgotten() {
            let r = link(w, h, k);
            centred(c, "Glemt passordet? (Tab)", r.y + 20 * k, body, p.accent, k);
        }
    }

    /// A code by e-mail, and the field it is written in.
    fn draw_forgot(&self, c: &mut Canvas<'_>, below: i32, k: i32) {
        let (w, h) = (c.width(), c.height());
        let black = Color::rgb(0, 0, 0);
        let faint = Color::rgb(190, 196, 204);
        let p = crate::Theme::Dark.appearance().palette();
        let body = style(ts::BODY, ts::WEIGHT_REGULAR, k);
        let bold = style(ts::BODY, ts::WEIGHT_BOLD, k);
        let f = field(w, h, k);
        centred(c, "Glemt passordet", below + 30 * k, bold, WHITE, k);
        let word = self.forgot_word();
        if !self.mail_confirmed() {
            let why = "Ingen e-post er registrert på denne maskinen.";
            centred(c, why, f.y + 26 * k, body, WHITE, k);
        } else if !self.mail.sent_to_lock {
            c.fill_round_rect(f, f.h / 2, p.accent, 255);
            let text = "Send kode på e-post";
            let x = (w - text_w(text, bold)) / 2;
            let ink = Color::rgb(16, 18, 22);
            draw_text(c, text, x, f.y + f.h / 2 + 5 * k, bold, ink);
        } else {
            let edge = Rect::new(f.x - k, f.y - k, f.w + 2 * k, f.h + 2 * k);
            c.fill_round_rect(edge, edge.h / 2, WHITE, 80);
            c.fill_round_rect(f, f.h / 2, black, 170);
            let code = self.mail.code.as_str();
            let (text, color) = match code.is_empty() {
                true => ("Kode, åtte sifre", faint),
                false => (code, WHITE),
            };
            draw_text(c, text, f.x + 18 * k, f.y + f.h / 2 + 5 * k, body, color);
            let after = match code.is_empty() {
                true => f.x + 13 * k,
                false => f.x + 20 * k + text_w(code, body),
            };
            let caret = Rect::new(after, f.y + 10 * k, 2 * k, f.h - 20 * k);
            c.fill_round_rect(caret, 0, p.accent, 255);
            let new = link(w, h, k);
            centred(c, "Send ny kode (Tab)", new.y + 20 * k, body, p.accent, k);
            let a = arrow(w, h, k);
            let ready = code.len() == 8;
            let ground = if ready { p.accent } else { WHITE };
            c.fill_round_rect(a, a.h / 2, ground, if ready { 255 } else { 45 });
            let ink = if ready { Color::rgb(16, 18, 22) } else { WHITE };
            draw_arrow(c, a, ink, k);
        }
        if !word.is_empty() {
            centred(c, word, f.y + f.h + 30 * k, body, WHITE, k);
        }
        let back = back_link(w, h, k);
        centred(c, "Tilbake", back.y + 20 * k, bold, WHITE, k);
    }
}
