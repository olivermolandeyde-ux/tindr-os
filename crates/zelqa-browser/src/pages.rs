// SPDX-License-Identifier: Apache-2.0
//! Built-in test pages for the ZELQA browser. They exercise headings, paragraphs,
//! inline emphasis, lists, links, images, CSS rules and form controls, and the
//! form page runs a small JavaScript counter and submit handler.

/// One built-in page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    pub html: &'static str,
    pub css: &'static str,
}

const FJORD_PNG: &[u8] = include_bytes!("../../../assets/png/zelqa-side-fjord.png");
const FJELL_PNG: &[u8] = include_bytes!("../../../assets/png/zelqa-side-fjell.png");

/// The built-in pages in navigation order.
pub const PAGES: [Page; 3] = [
    Page {
        id: "hjem",
        title: "ZELQA Nett",
        html: r#"<body>
<div class="hero">
<h1>ZELQA Nett</h1>
<p class="lead">En rolig nettleser bygget for <strong>ZELQA</strong>.</p>
<p class="links"><a href="artikkel.html">Les artikkelen</a> · <a href="skjema.html">Prøv skjemaet</a></p>
</div>
<h2>Utvalgte sider</h2>
<ul>
<li>Fjord og fjell</li>
<li>Blåbærsyltetøy</li>
<li>Æ, ø og å</li>
</ul>
<div class="photo"><img src="fjord.png" width="320" height="200" alt="Fjord"></div>
<p class="note">Bygget med egen HTML-, CSS- og tegnemotor.</p>
</body>"#,
        css: r#"body { background: #f4f3f0; color: #1b2026 }
.hero { background: #14181d; color: #e8eef1; padding: 26px 28px; margin: 0px 0px 18px 0px }
h1 { color: #ffffff; margin: 0px 0px 6px 0px }
h2 { color: #1b2026; margin: 6px 28px 8px 28px }
.lead { color: #b9c4ce; font-size: 18px }
.links { margin: 10px 0px 0px 0px }
a { color: #dfe7ee }
.photo { margin: 14px 28px 8px 28px }
.note { color: #6b747d; font-size: 12px; margin: 8px 28px 24px 28px }
ul { color: #39424b; margin: 0px 28px 0px 48px }
"#,
    },
    Page {
        id: "artikkel",
        title: "Fjord og fjell",
        html: r#"<body>
<article class="card">
<h2>Fjord og fjell</h2>
<p class="byline">Reisebrev fra vestlandet</p>
<p>Vi gikk langs fjorden tidlig på morgenen. Luften var kald, og <em>lyset</em> lå flatt over vannet.</p>
<blockquote>Stillheten ved fjorden er en del av landskapet.</blockquote>
<img src="fjell.png" width="300" height="188" alt="Fjell">
<h3>Dette så vi</h3>
<ol>
<li>Fjorden i morgentåke</li>
<li>Fjellene bak</li>
<li>Blåbærsyltetøy til lunsj</li>
</ol>
<p class="back"><a href="hjem.html">Tilbake til forsiden</a></p>
</article>
</body>"#,
        css: r#"body { background: #ebe9e4; color: #22272d }
.card { background: #ffffff; padding: 26px 30px; margin: 18px 22px 24px 22px; font-family: serif }
h2 { color: #14181d; margin: 0px 0px 2px 0px }
h3 { color: #14181d }
.byline { color: #6b747d; font-size: 12px; margin-bottom: 14px; font-family: sans-serif }
blockquote { background: #f1f0ec; padding: 12px 16px; color: #39424b; margin: 14px 0px }
a { color: #3a5870 }
.back { margin-top: 14px; font-size: 12px }
"#,
    },
    Page {
        id: "skjema",
        title: "Skjema og JavaScript",
        html: r#"<body>
<form class="panel">
<h2>Prøv skjemaet</h2>
<p>Skriv inn navnet ditt og trykk på knappen.</p>
<p><input id="navn" type="text" placeholder="Navn"></p>
<p><input id="abonner" type="checkbox"> Ja takk til nyheter</p>
<p><button id="send" class="primary" onclick="send()">Send inn</button></p>
<p id="svar" class="result">Ikke sendt</p>
</form>
<div class="panel">
<h3>JavaScript-teller</h3>
<p id="tall" class="count">Talt 0 ganger</p>
<p><button id="teller" class="primary" onclick="tell()">Tell opp</button></p>
</div>
<p class="back"><a href="hjem.html">Tilbake til forsiden</a></p>
<script>
var count = 0;
function tell() {
  count = count + 1;
  document.getElementById("tall").textContent = "Talt " + count + " ganger";
}
function send() {
  var navn = document.getElementById("navn").value;
  var ok = document.getElementById("abonner").checked;
  var svar = "Takk, " + navn + "! ";
  if (ok) {
    svar = svar + "Du får nyheter.";
  } else {
    svar = svar + "Ingen nyheter.";
  }
  document.getElementById("svar").textContent = svar;
}
</script>
</body>"#,
        css: r#"body { background: #ebe9e4; color: #22272d }
.panel { background: #ffffff; padding: 22px 26px; margin: 18px 22px 0px 22px }
h2 { color: #14181d; margin: 0px 0px 6px 0px }
h3 { color: #14181d }
.primary { background: #26343f; color: #ffffff }
.result { color: #3a5870; font-size: 18px }
.count { color: #6b747d }
.back { font-size: 12px; margin: 14px 28px }
a { color: #3a5870 }
"#,
    },
];

/// Looks up a built-in page by id (`skjema`, `skjema.html` or `zelqa://skjema`).
pub fn page(url: &str) -> Option<&'static Page> {
    let path = url
        .strip_prefix("zelqa://")
        .unwrap_or(url)
        .trim_end_matches('/');
    let id = path.strip_suffix(".html").unwrap_or(path);
    PAGES.iter().find(|p| p.id == id)
}

/// The start page.
pub fn start() -> &'static Page {
    &PAGES[0]
}

/// Resolves an `<img src>` to PNG bytes for the built-in assets.
pub fn image(src: &str) -> Option<&'static [u8]> {
    match src.trim_start_matches("./") {
        "fjord.png" => Some(FJORD_PNG),
        "fjell.png" => Some(FJELL_PNG),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use alloc::vec::Vec;

    #[test]
    fn pages_have_unique_ids_and_link_only_to_known_pages() {
        for (i, p) in PAGES.iter().enumerate() {
            assert!(PAGES[i + 1..].iter().all(|q| q.id != p.id));
            assert!(page(p.id).is_some());
            assert!(page(&format!("{}.html", p.id)).unwrap().id == p.id);
            let doc = crate::html::parse(p.html).unwrap();
            let sheet = crate::css::Stylesheet::parse(p.css).unwrap();
            assert!(!sheet.rules.is_empty());
            let mut els = Vec::new();
            doc.root.walk(&mut els);
            for el in els {
                if el.tag == "a"
                    && let Some(href) = el.attr("href")
                {
                    assert!(page(href).is_some(), "missing link target {href}");
                }
                if el.tag == "img" {
                    assert!(image(el.attr("src").unwrap_or("")).is_some());
                }
            }
        }
        assert_eq!(page("ukjent"), None);
        assert_eq!(start().id, "hjem");
        assert!(image("nope.png").is_none());
    }
}
