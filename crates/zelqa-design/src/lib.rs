// SPDX-License-Identifier: Apache-2.0
//! ZELQA's design tokens.
//!
//! The values come from `design/tokens.toml` at build time (see `build.rs`); this crate only
//! defines the types. Everything that draws uses these constants, never literal colours.
#![no_std]

#[cfg(test)]
extern crate std;
pub mod spring;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tokens_parser;

/// An sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b }
    }
}

/// The colour roles of one appearance (light or dark).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: Color,
    pub background_top: Color,
    pub background_bottom: Color,
    pub surface: Color,
    pub surface_raised: Color,
    pub line: Color,
    pub text: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_strong: Color,
    pub on_accent: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub panic_background: Color,
    pub panic_surface: Color,
    pub panic_text: Color,
    pub panic_accent: Color,
    pub glass_tint: Color,
    pub glass_edge: Color,
    pub chrome: Color,
    /// What is on, chosen or in focus, the same in both appearances.
    pub signal: Color,
    pub on_signal: Color,
    pub slot: Color,
    pub shadow: Color,
}

impl Palette {
    /// Whether these are the colours of high contrast, where surfaces are solid and
    /// edges are drawn in full.
    pub fn is_high(&self) -> bool {
        *self == DARK_CONTRAST || *self == LIGHT_CONTRAST
    }
}

/// Light or dark appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
    LightContrast,
    DarkContrast,
}

impl Appearance {
    pub const fn palette(self) -> &'static Palette {
        match self {
            Appearance::Light => &LIGHT,
            Appearance::Dark => &DARK,
            Appearance::LightContrast => &LIGHT_CONTRAST,
            Appearance::DarkContrast => &DARK_CONTRAST,
        }
    }

    /// The same appearance, with high contrast when `high`.
    pub const fn with_contrast(self, high: bool) -> Self {
        match (self, high) {
            (Appearance::Light | Appearance::LightContrast, false) => Appearance::Light,
            (Appearance::Dark | Appearance::DarkContrast, false) => Appearance::Dark,
            (Appearance::Light | Appearance::LightContrast, true) => Appearance::LightContrast,
            (Appearance::Dark | Appearance::DarkContrast, true) => Appearance::DarkContrast,
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/tokens.rs"));
