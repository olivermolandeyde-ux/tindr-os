// SPDX-License-Identifier: Apache-2.0
//! The sign-in screen, straight on the wallpaper: the user's picture and name, and a
//! field for the password with an arrow in it. Enter or the arrow tries it. The
//! password never leaves the desktop.

use crate::{Desktop, FontStyle, Key, account_answer, draw_text, inside, look, style, text_w, ts};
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

/// The edge of what is not built yet: broken, as the settings app draws it. The dashes
/// are set out so that each side begins and ends with one.
fn coming(c: &mut Canvas<'_>, r: Rect, k: i32) {
    let dash = 6 * k;
    let places = |length: i32| {
        let n = ((length + dash) / (2 * dash)).max(2);
        (0..n).map(move |i| i * (length - dash).max(0) / (n - 1))
    };
    for x in places(r.w) {
        for y in [r.y, r.y + r.h - k] {
            c.fill_round_rect(Rect::new(r.x + x, y, dash, k), 0, WHITE, 200);
        }
    }
    for y in places(r.h) {
        for x in [r.x, r.x + r.w - k] {
            c.fill_round_rect(Rect::new(x, r.y + y, k, dash), 0, WHITE, 200);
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
            }
        } else if inside(arrow(w, h, k), x, y) {
            self.sign_in_key(Key::Enter);
        } else if inside(link(w, h, k), x, y) {
            self.show_forgot(true);
        }
    }

    /// What is said about the last try.
    fn sign_in_word(&self) -> &'static str {
        if !self.locked() {
            return "Slik ser innloggingen ut. Trykk Enter for å gå tilbake.";
        }
        match self.account_answer() {
            account_answer::WRONG => "Feil passord",
            account_answer::WAIT => "Vent litt før du prøver igjen",
            _ => "",
        }
    }

    pub(crate) fn sign_in_lines(&self) -> Vec<String> {
        if self.forgot_shows() {
            return vec![String::from(
                "sign-in forgot: new password by e-mail, coming, not available",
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
        // The arrow, lit when there is something to try.
        let a = arrow(w, h, k);
        let (ground, ink) = match letters {
            0 => (WHITE, WHITE),
            _ => (p.accent, Color::rgb(16, 18, 22)),
        };
        c.fill_round_rect(a, a.h / 2, ground, if letters == 0 { 45 } else { 255 });
        let (cx, cy) = (a.x + a.w / 2, a.y + a.h / 2);
        c.fill_round_rect(Rect::new(cx - 7 * k, cy - k, 13 * k, 2 * k), 0, ink, 255);
        for i in 0..6 * k {
            for side in [-1, 1] {
                let dot = Rect::new(cx + 6 * k - i, cy + side * i - k, 2 * k, 2 * k);
                c.fill_round_rect(dot, 0, ink, 255);
            }
        }

        let word = self.sign_in_word();
        if !word.is_empty() {
            centred(c, word, f.y + f.h + 32 * k, body, WHITE, k);
        }
        if self.may_have_forgotten() {
            let r = link(w, h, k);
            centred(c, "Glemt passordet?", r.y + 20 * k, body, p.accent, k);
        }
    }

    /// A new password by e-mail, as it is to be. Nothing on it works yet, and it says so.
    fn draw_forgot(&self, c: &mut Canvas<'_>, below: i32, k: i32) {
        let (w, h) = (c.width(), c.height());
        let black = Color::rgb(0, 0, 0);
        let faint = Color::rgb(190, 196, 204);
        let body = style(ts::BODY, ts::WEIGHT_REGULAR, k);
        let bold = style(ts::BODY, ts::WEIGHT_BOLD, k);
        let f = field(w, h, k);
        centred(c, "Nytt passord på e-post", below + 30 * k, bold, WHITE, k);
        c.fill_round_rect(f, 6 * k, black, 150);
        coming(c, f, k);
        draw_text(
            c,
            "E-postadressen din",
            f.x + 18 * k,
            f.y + f.h / 2 + 5 * k,
            body,
            faint,
        );
        let send = Rect::new((w - 130 * k) / 2, f.y + f.h + 12 * k, 130 * k, 34 * k);
        c.fill_round_rect(send, 6 * k, black, 150);
        coming(c, send, k);
        centred(c, "Send e-post", send.y + 22 * k, body, faint, k);
        centred(
            c,
            "Virker ikke ennå.",
            send.y + send.h + 26 * k,
            body,
            WHITE,
            k,
        );
        let back = back_link(w, h, k);
        let p = crate::Theme::Dark.appearance().palette();
        centred(c, "Tilbake", back.y + 20 * k, body, p.accent, k);
    }
}
