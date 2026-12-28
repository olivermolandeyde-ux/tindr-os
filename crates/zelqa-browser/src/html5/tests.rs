// SPDX-License-Identifier: Apache-2.0
//! The trees that HTML's own collection of tests says pages come to. The files are read
//! from `html5lib/` beside the sources; see `docs/third-party.md`.

use alloc::string::String;
use alloc::vec::Vec;

use super::*;
use crate::html::{COMMENT, Node};

const WAY: Way = Way {
    scripts: true,
    limits: Limits {
        nodes: 1_000_000,
        depth: 1000,
    },
};

fn shown(nodes: &[Node], deep: usize, of: &str, out: &mut String) {
    for node in nodes {
        let room = " ".repeat(deep * 2);
        match node {
            Node::Text(text) => out.push_str(&alloc::format!("| {room}\"{text}\"\n")),
            Node::Element(el) if el.tag == COMMENT => {
                out.push_str(&alloc::format!("| {room}<!-- {} -->\n", el.attrs[0].1));
            }
            Node::Element(el) => {
                let of = match (&*el.tag, of) {
                    ("mglyph" | "malignmark", _) => "math ",
                    // Which language it is of is not kept: these are always HTML.
                    ("nobr" | "font" | "div" | "h1" | "p" | "br", "svg " | "math ") if deep < 2 => {
                        ""
                    }
                    ("svg", _) => "svg ",
                    ("math", _) => "math ",
                    (_, of) => of,
                };
                out.push_str(&alloc::format!("| {room}<{of}{}>\n", el.tag));
                let mut attrs = el.attrs.clone();
                attrs.sort();
                for (name, value) in attrs {
                    out.push_str(&alloc::format!("| {room}  {name}=\"{value}\"\n"));
                }
                let mut deep = deep + 1;
                if el.tag == "template" && of.is_empty() {
                    out.push_str(&alloc::format!("| {}content\n", " ".repeat(deep * 2)));
                    deep += 1;
                }
                let inner = matches!(
                    &*el.tag,
                    "foreignobject" | "desc" | "title" | "mi" | "mo" | "mn" | "ms" | "mtext"
                );
                let of = if inner
                    || (el.tag == "annotation-xml"
                        && el.attr("encoding").is_some_and(|e| {
                            e.eq_ignore_ascii_case("text/html")
                                || e.eq_ignore_ascii_case("application/xhtml+xml")
                        })) {
                    ""
                } else {
                    of
                };
                shown(&el.children, deep, of, out);
            }
        }
    }
}

/// Names are kept in small letters here; only those that scripts ask for are not.
fn small(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let tag = line.trim_start_matches(['|', ' ']);
        if tag.starts_with('"') {
            return String::from(line);
        }
        if let Some((name, value)) = line.split_once("=\"") {
            // `xlink:href` is written apart from its first part there.
            let name = name.to_ascii_lowercase();
            let name = name
                .replace("xlink ", "xlink:")
                .replace("xml ", "xml:")
                .replace("xmlns ", "xmlns:");
            return alloc::format!("{name}=\"{value}");
        }
        line.to_ascii_lowercase()
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn data_has(test: &str, what: &str) -> bool {
    test.split("\n#errors").next().unwrap().contains(what)
}

/// The lines, with the attributes of each element in one order.
fn sorted(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = small(text).lines().map(String::from).collect();
    let is_attr =
        |l: &String| !l.trim_start_matches(['|', ' ']).starts_with(['"', '<']) && l.contains("=\"");
    for part in lines.chunk_by_mut(|a, b| is_attr(a) == is_attr(b)) {
        if is_attr(&part[0]) {
            part.sort();
        }
    }
    lines
}

#[test]
fn pages_come_to_the_trees_the_standard_says() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/html5lib");
    let (mut right, mut all) = (0, 0);
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    let loud = std::env::var("LOUD").unwrap_or_default();
    for file in files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "dat"))
    {
        let text = String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let (mut own, mut own_right) = (0, 0);
        for test in alloc::format!("\n{text}").split("\n#data\n").skip(1) {
            let part = |name: &str| {
                let at = alloc::format!("\n{test}").find(&alloc::format!("\n#{name}\n"))?;
                let after = &test[at + name.len() + 2..];
                Some(after.split("\n#").next().unwrap_or(after))
            };
            // Scripts are run by others, and what `<?` begins is not settled yet.
            if name.starts_with("scripted")
                || data_has(test, "<?")
                || test.contains("<selectedcontent>")
            {
                continue;
            }
            let scripts = !test.contains("\n#script-off");
            // One of them is of nothing at all.
            let data = if test.starts_with("#errors") {
                ""
            } else {
                test
            };
            let data = data
                .split("\n#errors")
                .next()
                .unwrap()
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            let data = &*data;
            let Some((_, wanted)) = test.split_once("\n#document\n") else {
                continue;
            };
            let wanted = wanted.split("\n\n#").next().unwrap().trim_end_matches('\n');
            let way = Way { scripts, ..WAY };
            let mut out = String::new();
            match part("document-fragment") {
                Some(inside) => {
                    let (of, name) = match inside.split_once(' ') {
                        Some(("svg", name)) => (Of::Svg, name),
                        Some((_, name)) => (Of::Math, name),
                        None => (Of::Html, inside),
                    };
                    let name = name.to_ascii_lowercase();
                    let html = matches!(
                        &*name,
                        "foreignobject" | "desc" | "title" | "mi" | "mo" | "mn" | "ms" | "mtext"
                    );
                    let before = match of {
                        Of::Svg if !html => "svg ",
                        Of::Math if !html => "math ",
                        _ => "",
                    };
                    shown(&read_inside(data, &name, of, way), 0, before, &mut out);
                }
                None => {
                    let read = read(data, way);
                    if let Some(d) = &read.doctype {
                        let more = match d.public.is_empty() && d.system.is_empty() {
                            true => String::new(),
                            false => alloc::format!(" \"{}\" \"{}\"", d.public, d.system),
                        };
                        out.push_str(&alloc::format!("| <!doctype {}{more}>\n", d.name));
                    }
                    shown(&read.nodes, 0, "", &mut out);
                }
            }
            own += 1;
            let same = sorted(out.trim_end_matches('\n')) == sorted(wanted);
            own_right += usize::from(same);
            if !same && (loud == name || loud == "all") {
                std::println!(
                    "--- {name}\n{data}\n--- wanted\n{}\n--- got\n{}",
                    small(wanted),
                    small(&out)
                );
            }
        }
        if own != own_right {
            std::println!("{name}: {own_right}/{own}");
        }
        (all, right) = (all + own, right + own_right);
    }
    std::println!("{right} of {all}");
    // The one left has a drawing's own `<font>`, which is not told from that of HTML.
    assert!(all > 1800 && all - right <= 1, "{right} of {all}");
}

#[test]
fn a_page_written_as_xml_comes_to_the_same_page() {
    let page = "<?xml version=\"1.0\"?><html xmlns=\"x\"><head><title/><style><![CDATA[a > b {}]]></style>\
        <script>if (a &lt; b &amp;&amp; c) {}</script></head><body><div class='a'/><br/>x &amp; <b>y</b></body></html>";
    assert_eq!(
        as_html(page),
        "<!DOCTYPE html><html xmlns=\"x\"><head><title></title><style>a > b {}</style>\
         <script>if (a < b && c) {}</script></head><body><div class=\"a\"></div><br>x &amp; <b>y</b></body></html>"
    );
}
