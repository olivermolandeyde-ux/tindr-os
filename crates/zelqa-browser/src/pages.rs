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

const FJORD_PNG: &[u8] = include_bytes!("../../../assets/png/zelqa-fjord.png");
const FJELL_PNG: &[u8] = include_bytes!("../../../assets/png/zelqa-fjell.png");

/// The built-in pages in navigation order.
pub const PAGES: [Page; 3] = [
    Page {
        id: "hjem",
        title: "ZELQA Nett",
        html: r#"<body>
<div class="hero">
<h1>ZELQA Nett</h1>
<p class="lead">En rolig nettleser bygget for <strong>ZELQA</strong>.</p>
<p><a href="artikkel.html">Les artikkelen</a> · <a href="skjema.html">Prøv skjemaet</a></p>
</div>
<h2>Utvalgte sider</h2>
<ul>
<li>Fjord og fjell</li>
<li>Blåbærsyltetøy</li>
<li>Æ, ø og å</li>
</ul>
<img src="fjord.png" width="320" height="200" alt="Fjord">
<p class="note">Bygget med egen HTML-, CSS- og tegnemotor.</p>
</body>"#,
        css: r#"body { background: #f6f4ef; color: #1c2230 }
.hero { background: #e6edf5; border: 1px solid #c3d0e0; padding: 16px; margin: 8px 8px 14px 8px }
h1 { color: #173a5e; margin: 0px 0px 4px 0px }
h2 { color: #173a5e }
.lead { color: #2d3a4f; font-size: 18px }
a { color: #1d5fa8 }
.note { color: #6a7482; font-size: 12px; margin-top: 10px }
img { border: 1px solid #c3d0e0 }
ul { color: #2d3a4f }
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
        css: r#"body { background: #f3f1ec; color: #20252e }
.card { background: #ffffff; border: 1px solid #d4cfc4; padding: 20px; margin: 10px }
h2 { color: #1f3d2b; margin: 0px 0px 2px 0px }
h3 { color: #1f3d2b }
.byline { color: #7a7468; font-size: 12px; margin-bottom: 14px }
blockquote { background: #eef3e8; border: 1px solid #c9d8bd; padding: 8px 12px; color: #2c4a33; margin: 12px 16px }
a { color: #2b6a46 }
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
  document.getElementById("svar").textContent = "Hei " + navn + " (" + ok + ")";
}
</script>
</body>"#,
        css: r#"body { background: #f2f4f7; color: #1d2430 }
.panel { background: #ffffff; border: 1px solid #cdd5df; padding: 16px; margin: 10px }
h2 { color: #1a3b63; margin: 0px 0px 6px 0px }
h3 { color: #1a3b63 }
.primary { background: #1a5fa8; color: #ffffff; border: 1px solid #144b85 }
.result { color: #1a5fa8; font-size: 18px }
.count { color: #6a7482 }
.back { font-size: 12px }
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
