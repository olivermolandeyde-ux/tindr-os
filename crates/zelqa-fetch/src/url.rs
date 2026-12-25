// SPDX-License-Identifier: Apache-2.0
//! Web addresses: taking one apart, and following one from another (RFC 3986, the parts
//! a browser meets).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub secure: bool,
    /// The host in small letters.
    pub host: String,
    pub port: u16,
    /// The path and query, beginning with `/`, safe to send as it is.
    pub path: String,
}

impl Url {
    /// What was typed or linked. An address without `http://` or `https://` is taken to
    /// be a secure one.
    pub fn parse(text: &str) -> Option<Url> {
        let text = text.trim();
        let (secure, rest) = match text.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => (true, rest),
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => (false, rest),
            Some(_) => return None,
            None => (true, text),
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        // A name with a password before it is a way to mislead; none is taken.
        if authority.contains('@') {
            return None;
        }
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, port.parse::<u16>().ok().filter(|&p| p != 0)?),
            None => (authority, if secure { 443 } else { 80 }),
        };
        // `example.com.` is the same name with its end said.
        let host = host.strip_suffix('.').unwrap_or(host);
        let host = &ascii_name(host)?;
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_';
        if host.is_empty() || host.len() > 253 || !host.bytes().all(plain) || host.ends_with('.') {
            return None;
        }
        Some(Url {
            secure,
            host: host.to_ascii_lowercase(),
            port,
            path: clean(path),
        })
    }

    /// Where `link`, found on the page at this address, leads.
    pub fn join(&self, link: &str) -> Option<Url> {
        let link = link.trim();
        // Whole only when the scheme comes first: `?next=https://…` is part of a path.
        let head = link.split(['/', '?', '#']).next().unwrap_or("");
        if head.ends_with(':') && link[head.len()..].starts_with("//") {
            return Url::parse(link);
        }
        if let Some(rest) = link.strip_prefix("//") {
            let scheme = if self.secure { "https" } else { "http" };
            return Url::parse(&format!("{scheme}://{rest}"));
        }
        // Another kind of address, such as `mailto:`, leads nowhere here.
        if link
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|first| first.contains(':'))
        {
            return None;
        }
        let mut to = self.clone();
        let (at, query) = match self.path.split_once('?') {
            Some((at, query)) => (at, Some(query)),
            None => (self.path.as_str(), None),
        };
        to.path = if link.is_empty() || link.starts_with('#') {
            match query {
                Some(query) => format!("{at}?{query}"),
                None => at.to_string(),
            }
        } else if link.starts_with('/') {
            clean(link)
        } else if link.starts_with('?') {
            clean(&format!("{at}{link}"))
        } else {
            let folder = &at[..at.rfind('/').map_or(0, |i| i + 1)];
            clean(&format!("{folder}{link}"))
        };
        Some(to)
    }

    /// The whole address, as it stands in the address bar.
    pub fn text(&self) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        let usual = if self.secure { 443 } else { 80 };
        match self.port == usual {
            true => format!("{scheme}://{}{}", self.host, self.path),
            false => format!("{scheme}://{}:{}{}", self.host, self.port, self.path),
        }
    }
}

/// A path without its fragment, with `.` and `..` worked out, and with what may not be
/// sent written as `%XX`.
fn clean(path: &str) -> String {
    let path = path.split('#').next().unwrap_or("");
    let (path, query) = match path.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path, None),
    };
    let mut parts: Vec<&str> = Vec::new();
    let mut folder = path.ends_with('/');
    for part in path.split('/') {
        match part {
            "" => {}
            "." => folder = path.ends_with("/."),
            ".." => {
                parts.pop();
                folder |= path.ends_with("/..");
            }
            part => parts.push(part),
        }
    }
    let mut out = String::from("/");
    out.push_str(&parts.join("/"));
    if folder && !parts.is_empty() {
        out.push('/');
    }
    if let Some(query) = query {
        out.push('?');
        out.push_str(query);
    }
    let mut safe = String::new();
    for byte in out.bytes() {
        if byte > b' ' && byte < 0x7f && !matches!(byte, b'"' | b'<' | b'>' | b'\\') {
            safe.push(char::from(byte));
        } else {
            safe.push_str(&format!("%{byte:02X}"));
        }
    }
    safe
}
/// A name with letters outside ASCII, as `blåbær.no`, in the form it is looked up by:
/// each such part as `xn--` and its Punycode (RFC 3492).
fn ascii_name(host: &str) -> Option<String> {
    if host.is_ascii() {
        return Some(host.to_string());
    }
    let mut parts = Vec::new();
    for part in host.split('.') {
        if part.is_ascii() {
            parts.push(part.to_string());
            continue;
        }
        // Only letters and figures of some alphabet and `-`; signs would mislead.
        let plain = part.chars().all(|c| c.is_alphanumeric() || c == '-');
        let small: Vec<char> = part.chars().flat_map(char::to_lowercase).collect();
        if !plain || small.len() > 63 {
            return None;
        }
        parts.push(format!("xn--{}", punycode(&small)?));
    }
    Some(parts.join("."))
}

fn punycode(input: &[char]) -> Option<String> {
    let digit = |d: u32| {
        char::from(if d < 26 {
            b'a' + d as u8
        } else {
            b'0' + d as u8 - 26
        })
    };
    let mut out: String = input.iter().filter(|c| c.is_ascii()).collect();
    let basic = out.len() as u32;
    let (mut done, mut next, mut delta, mut bias) = (basic, 128u32, 0u32, 72u32);
    if basic > 0 {
        out.push('-');
    }
    while (done as usize) < input.len() {
        let least = input
            .iter()
            .map(|&c| c as u32)
            .filter(|&c| c >= next)
            .min()?;
        delta = delta.checked_add((least - next).checked_mul(done + 1)?)?;
        next = least;
        for &c in input {
            if (c as u32) < next {
                delta = delta.checked_add(1)?;
            }
            if c as u32 != next {
                continue;
            }
            let mut q = delta;
            let mut k = 36u32;
            loop {
                let t = k.saturating_sub(bias).clamp(1, 26);
                if q < t {
                    break;
                }
                out.push(digit(t + (q - t) % (36 - t)));
                q = (q - t) / (36 - t);
                k += 36;
            }
            out.push(digit(q));
            // How the next number is written is fitted to this one.
            let mut d = if done == basic {
                delta / 700
            } else {
                delta / 2
            };
            d += d / (done + 1);
            let mut k = 0;
            while d > (35 * 26) / 2 {
                d /= 35;
                k += 36;
            }
            bias = k + (36 * d) / (d + 38);
            delta = 0;
            done += 1;
        }
        delta += 1;
        next += 1;
    }
    Some(out)
}
