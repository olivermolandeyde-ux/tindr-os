// SPDX-License-Identifier: Apache-2.0
//! One web page by itself, with no app or system round it: what the official tests of the
//! web are run in (see `docs/nett-plan.md`). Its clock goes only when there is nothing to
//! do, so that waiting takes no time.

use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use zelqa_browser::render::paint_at;
use zelqa_gfx::Canvas;

use super::{Page, PxRect, paper};
use zelqa_page::{Answer, Ask};

#[derive(Debug)]
pub struct Probe {
    page: Rc<Page>,
    size: (i32, i32),
    now: f64,
}

/// What the web answers a page: its status, headers and body.
pub type Fetched = Option<(u16, Vec<(String, String)>, Vec<u8>)>;

impl Probe {
    pub fn new(content: &str, address: &str, size: (i32, i32)) -> Self {
        let now = 1_798_000_000_000.0;
        let page = Page::live(content, address, now, None);
        page.wide.set(size.0);
        page.view.set(size.1);
        page.probed.set(true);
        Probe {
            page: Rc::new(page),
            size,
            now,
        }
    }

    /// Goes on until there is nothing more to do, `most` milliseconds have gone by for the
    /// page, or `done` says so of a line it has written to its console.
    pub fn run(
        &mut self,
        most: f64,
        fetch: &mut dyn FnMut(&Ask) -> Fetched,
        done: &mut dyn FnMut(&str, &str) -> bool,
    ) {
        let end = self.now + most;
        // One that never comes to rest is left.
        for _ in 0..20_000 {
            let page = self.page.clone();
            page.laid(self.size.0);
            let mut busy = false;
            let mut inside = page.all_inside();
            while let Some((key, url)) = page.wants_frame() {
                let came = file(fetch, url.clone());
                let text = came.map(|a| String::from_utf8_lossy(&a).into_owned());
                page.take_frame(key, text.as_ref().map(|t| (url.as_str(), t.as_str())), None);
                busy = true;
            }
            inside.insert(0, page.clone());
            for (n, one) in inside.iter().enumerate() {
                busy |= self.once(one, fetch);
                let lines = match &mut *one.scripts.borrow_mut() {
                    Some(scripts) => scripts.said(),
                    None => Vec::new(),
                };
                if lines.iter().any(|(level, line)| done(level, line)) {
                    return;
                }
                if n == 0 {
                    one.wishes();
                }
                if one.is_changed() {
                    one.renew();
                    busy = true;
                }
            }
            busy |= page.tend_frames(self.now);
            if !busy {
                let due = inside.iter().map(|p| p.work_due());
                let due = due.fold(f64::INFINITY, f64::min);
                if due > end {
                    return;
                }
                self.now = self.now.max(due) + 1.0;
            }
        }
    }

    /// Brings in what `page` wants, and lets its scripts do one thing; whether anything
    /// came of it.
    fn once(&self, page: &Rc<Page>, fetch: &mut dyn FnMut(&Ask) -> Fetched) -> bool {
        let mut busy = false;
        while let Some((which, url)) = page.wants() {
            let came = file(fetch, url);
            page.take_style(
                which,
                came.map(|a| String::from_utf8_lossy(&a).into_owned()),
            );
            busy = true;
        }
        if busy {
            page.show_now();
        }
        page.laid(page.wide.get());
        while let Some((name, url)) = page.wants_font() {
            busy |= page.take_font(&name, file(fetch, url).as_deref());
        }
        while let Some((source, url)) = page.wants_picture() {
            let file = match url {
                Some(url) => file(fetch, url),
                None => zelqa_browser::web::letters::inside(&source),
            };
            busy |= page.take_picture(&source, file.as_deref());
        }
        if busy {
            page.show_now();
        }
        busy |= page.work(self.now);
        while let Some(ask) = page.wants_answer() {
            let answer = fetch(&ask).map(|(status, headers, body)| Answer {
                status,
                url: ask.url.clone(),
                headers,
                body,
            });
            page.take_answer(ask.number, answer, self.now);
            busy = true;
        }
        busy
    }

    pub fn draw(&self, c: &mut Canvas<'_>) {
        let (w, h) = self.size;
        let laid = self.page.laid(w);
        let behind = self.page.behind(w).unwrap_or(paper().surface);
        let clip = PxRect::new(0, 0, w, h);
        paint_at(c, &laid, paper(), behind, ((0, 0), 1), clip, |_| None);
    }
}

/// The file at an address, when there is one.
fn file(fetch: &mut dyn FnMut(&Ask) -> Fetched, url: String) -> Option<Vec<u8>> {
    let ask = Ask {
        number: 0,
        method: "GET".to_string(),
        url,
        headers: Vec::new(),
        body: Vec::new(),
        known: zelqa_page::Known::Nowhere,
    };
    fetch(&ask).filter(|a| a.0 == 200).map(|a| a.2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    /// What the scripts of a page write to the console in so many milliseconds.
    fn lines(page: &str, most: f64) -> Vec<String> {
        let mut out = Vec::new();
        let mut probe = Probe::new(page, "https://a.no/", (800, 600));
        probe.run(most, &mut |_| None, &mut |_, line| {
            out.push(line.to_string());
            false
        });
        out
    }

    /// Each line of `cases.txt` is a piece of a page, and the same of `want.txt` where a
    /// grown browser puts all of its boxes; none may stand more than this off.
    #[test]
    fn boxes_stand_where_they_do_in_a_browser() {
        const OFF: f64 = 1.6;
        let cases = include_str!("../../testdata/boxes/cases.txt");
        let want = include_str!("../../testdata/boxes/want.txt");
        let all: Vec<String> = cases
            .lines()
            .enumerate()
            .map(|(n, c)| alloc::format!("<div class=c id=c{n}>{c}</div>"))
            .collect();
        let page = include_str!("../../testdata/boxes/page.html").replace("CASES", &all.join("\n"));
        let font = include_bytes!("../../../../assets/fonts/inter/Inter-Regular.otf");
        let mut out = Vec::new();
        let mut fetch = |ask: &Ask| {
            let here = ask.url.ends_with("/inter.otf");
            here.then(|| (200, Vec::new(), font.to_vec()))
        };
        let mut probe = Probe::new(&page, "http://x.test/a", (1280, 800));
        probe.run(6000.0, &mut fetch, &mut |level, line| {
            if level == "log" && line != "OVER" {
                out.push(line.to_string());
            }
            line == "OVER"
        });
        assert_eq!(out.len(), want.lines().count());
        let numbers = |line: &str| -> Vec<f64> {
            let parts = line.split(' ').skip(1);
            let each = parts.flat_map(|p| p.rsplit(':').next().unwrap_or(p).split(','));
            each.filter_map(|v| v.parse().ok()).collect()
        };
        let mut wrong = Vec::new();
        for ((own, want), case) in out.iter().zip(want.lines()).zip(cases.lines()) {
            let (a, b) = (numbers(own), numbers(want));
            let near = a.iter().zip(&b).all(|(a, b)| (a - b).abs() <= OFF);
            if !near || a.len() != b.len() {
                wrong.push(alloc::format!("{case}\n  own  {own}\n  want {want}"));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} wrong:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// What `page` writes when the web has these files.
    fn lines_with(page: &str, files: &[(&str, &str)], most: f64) -> Vec<String> {
        let mut out = Vec::new();
        let mut probe = Probe::new(page, "https://x.test/a", (800, 600));
        let mut fetch = |ask: &Ask| {
            let name = ask.url.strip_prefix("https://x.test/")?;
            let found = files.iter().find(|f| f.0 == name)?;
            Some((200, Vec::new(), found.1.as_bytes().to_vec()))
        };
        probe.run(most, &mut fetch, &mut |_, line| {
            out.push(line.to_string());
            false
        });
        out
    }

    #[test]
    fn a_sheet_that_asks_for_others_counts_right_after_them_and_under_what_it_says() {
        let files = [
            ("paper.css", "p { display: none }"),
            ("five.css", "p { padding-left: 5px; margin-left: 5px }"),
            (
                "asks.css",
                "@import 'five.css'; @import url(round.css) layer(x); p { margin-left: 6px }",
            ),
            ("round.css", "@import 'asks.css'; p { top: 7px !important }"),
            (
                "late.css",
                "@import 'five.css' (max-width: 90px); p { left: 1px }",
            ),
        ];
        let page = "<style>@import url(paper.css) print; @import 'paper.css' supports(nix: 1); p { padding-left: 2px; margin-left: 2px }</style>\
            <link rel=stylesheet href=asks.css><style>p { left: 9px }</style><link rel=stylesheet href=late.css>\
            <p style='position: relative'>x<script>addEventListener('load', () => { const c = getComputedStyle(document.querySelector('p'));\
            console.log(c.display, c.paddingLeft, c.marginLeft, c.top, c.left); document.querySelector('link').disabled = true;\
            setTimeout(() => console.log(c.paddingLeft, c.marginLeft, c.top, c.left), 50); })</script>";
        assert_eq!(
            lines_with(page, &files, 500.0),
            ["block 5px 6px 7px 1px", "2px 2px 0px 1px"]
        );
        // As many sheets as a page likes.
        let links: String = (0..90)
            .map(|n| alloc::format!("<link rel=stylesheet href={n}.css>"))
            .collect();
        let all: Vec<(String, String)> = (0..90)
            .map(|n| {
                (
                    alloc::format!("{n}.css"),
                    alloc::format!("p {{ left: {n}px }}"),
                )
            })
            .collect();
        let files: Vec<(&str, &str)> = all.iter().map(|f| (&f.0[..], &f.1[..])).collect();
        let page = links
            + "<p style='position: relative'>x<script>addEventListener('load', () =>\
               console.log(getComputedStyle(document.querySelector('p')).left))</script>";
        assert_eq!(lines_with(&page, &files, 500.0), ["89px"]);
    }

    #[test]
    fn a_page_is_all_there_when_its_pictures_are() {
        let files = [(
            "b.svg",
            "<svg xmlns='http://www.w3.org/2000/svg' width='80' height='40'></svg>",
        )];
        let page = "<img id=a src=b.svg><img id=b src=gone.png><img id=c loading=lazy src=late.svg><img id=d srcset='b.svg 2x'>\
            <picture><source srcset=b.svg width=20 height=30><img id=e width=5 height=5></picture>\
            <picture><source srcset='b.svg 600w' sizes=33px><img id=g srcset='b.svg 600w' sizes=44px></picture>\
            <script>const { log } = console; for (const i of [a, b]) { i.onload = () => log('load', i.id); i.onerror = () => log('error', i.id); }\
            log(a.complete, document.readyState); addEventListener('DOMContentLoaded', () => log('read'));\
            addEventListener('load', () => log('all', a.naturalWidth, a.complete, b.complete, d.naturalWidth, d.offsetWidth, e.offsetWidth, e.offsetHeight, g.offsetWidth));</script>";
        let mut said = lines_with(page, &files, 500.0);
        said[2..4].sort();
        let want = [
            "false loading",
            "read",
            "error b",
            "load a",
            "all 80 true true 40 40 20 30 33",
        ];
        assert_eq!(said, want);
    }

    /// The pages of `zelqa-page` that are about how things look say here, where there is
    /// something to look at, the same as in a grown browser.
    #[test]
    fn sheets_and_fields_say_and_do_as_in_a_browser() {
        let all = [
            (
                "sheets",
                include_str!("../../../zelqa-page/testdata/sheets.html"),
                include_str!("../../../zelqa-page/testdata/sheets.txt"),
            ),
            (
                "fields",
                include_str!("../../../zelqa-page/testdata/fields.html"),
                include_str!("../../../zelqa-page/testdata/fields.txt"),
            ),
        ];
        for (name, page, want) in all {
            let said = lines(page, 700.0).join("\n");
            if let Ok(to) = std::env::var("DUMP") {
                std::fs::write(std::format!("{to}{name}.txt"), &said).unwrap();
            }
            for (n, (said, want)) in said.lines().zip(want.lines()).enumerate() {
                assert_eq!(said, want, "line {} of {name}", n + 1);
            }
            assert_eq!(said.lines().count(), want.lines().count());
        }
    }

    #[test]
    fn what_moves_by_itself_is_shown_on_its_way_and_tells_when_it_ends() {
        let page = "<style>@keyframes inn{from{opacity:0}}\
            #a{animation:inn .5s linear 1s both} #b{width:100px;transition:width .4s linear}\
            #c{display:none;animation:inn 1s}</style><p id=a>a<p id=b>b<p id=c>c<script>\
            const {log}=console,is=(e,p)=>getComputedStyle(e)[p];\
            for(const k of ['animationstart','animationend','transitionend'])\
              document.addEventListener(k,e=>log(k,e.target.id,e.animationName||e.propertyName,e.elapsedTime));\
            log(is(a,'opacity'));\
            setTimeout(()=>b.style.width='300px',200);\
            setTimeout(()=>log(b.offsetWidth>100&&b.offsetWidth<300),400);\
            setTimeout(()=>{const o=+is(a,'opacity');log(o>.3&&o<.7,b.offsetWidth)},1250);\
            setTimeout(()=>log(is(a,'opacity')),3000)</script>";
        assert_eq!(
            lines(page, 4000.0),
            [
                "0",
                "true",
                "transitionend b width 0.4",
                "animationstart a inn 0",
                "true 300",
                "animationend a inn 0.5",
                "1"
            ]
        );
    }

    #[test]
    fn what_goes_on_for_ever_out_of_sight_does_not_keep_the_page_awake() {
        let page = "<style>@keyframes r{to{transform:rotate(1turn)}}\
            i{display:block;animation:r 1s linear infinite}</style>\
            <div style=height:5000px></div><i>a</i><script></script>";
        let mut probe = Probe::new(page, "https://a.no/", (800, 600));
        probe.run(3000.0, &mut |_| None, &mut |_, _| false);
        assert!(probe.page.moves_due().is_infinite());
        probe.page.set_down(4800);
        assert!(probe.page.moves_due().is_finite());
    }

    #[test]
    fn what_the_pointer_is_over_may_look_otherwise_and_scripts_hear_of_it() {
        let css = "<style>body{margin:0}li{height:20px;list-style:none}ul{margin:0;padding:0}\
            .sub{display:none}li:hover .sub{display:block}p{margin:0;height:50px}</style>\
            <ul><li>meny<ul class=sub><li id=u>under</ul></ul><p>tekst</p>";
        for script in ["", "<script></script>"] {
            let page = format!("{css}{script}");
            let mut probe = Probe::new(&page, "https://a.no/", (800, 600));
            probe.run(100.0, &mut |_| None, &mut |_, _| false);
            let words = |probe: &Probe| {
                let laid = probe.page.laid(800);
                let has = |p: &zelqa_browser::layout::Paint| matches!(p, zelqa_browser::layout::Paint::Text { text, .. } if text == "under");
                laid.paints.iter().any(has)
            };
            assert!(!words(&probe));
            assert!(probe.page.point(800, Some((10, 10)), 0.0), "{script}");
            assert!(words(&probe));
            // Within the same it does not change, and off it is as before.
            assert!(!probe.page.point(800, Some((12, 11)), 0.0));
            assert!(probe.page.point(800, None, 0.0));
            assert!(!words(&probe));
        }
        let page = "<style>body{margin:0}div{height:50px}</style><div id=a><b id=b>bbbbbb</b></div>\
            <div id=c>c</div><script>for(const k of ['mouseover','mouseout','mouseenter','mouseleave'])\
            for(const e of [a,b,c])e.addEventListener(k,v=>v.target===e&&console.log(k,e.id))</script>";
        let mut probe = Probe::new(page, "https://a.no/", (800, 600));
        probe.run(100.0, &mut |_| None, &mut |_, _| false);
        probe.page.laid(800);
        for at in [Some((5, 5)), Some((5, 70)), None] {
            probe.page.point(800, at, 0.0);
        }
        let held = &mut *probe.page.scripts.borrow_mut();
        let said = held.as_mut().expect("scripts").said();
        let said: Vec<String> = said.into_iter().map(|s| s.1).collect();
        assert_eq!(
            said,
            [
                "mouseover b",
                "mouseenter a",
                "mouseenter b",
                "mouseout b",
                "mouseleave b",
                "mouseleave a",
                "mouseover c",
                "mouseenter c",
                "mouseout c",
                "mouseleave c"
            ]
        );
    }

    #[test]
    fn dialogs_and_popovers_stand_over_the_page_until_they_are_closed() {
        let page = "<dialog id=d><form method=dialog><button id=ok value=ja>ok</button></form></dialog>\
            <div popover id=p>pop</div><button id=k popovertarget=p>k</button><script>\
            const {log}=console,is=(e,n)=>getComputedStyle(e)[n];\
            log(is(d,'display'),is(p,'display'));\
            d.showModal();log(d.matches(':modal'),is(d,'position'),d.open);\
            ok.click();log(d.open,d.returnValue,d.matches(':modal'));\
            k.click();log(p.matches(':popover-open'),is(p,'display'));\
            k.click();log(p.matches(':popover-open'),is(p,'display'));\
            try{k.showPopover()}catch(e){log(e.name)}</script>";
        assert_eq!(
            lines(page, 500.0),
            [
                "none none",
                "true fixed true",
                "false ja false",
                "true block",
                "false none",
                "NotSupportedError"
            ]
        );
    }

    #[test]
    fn what_scripts_draw_on_a_canvas_is_seen_and_can_be_read_back() {
        let page = "<style>body{margin:0}canvas{display:block}</style><canvas id=c width=100 height=100></canvas>\
            <canvas id=d width=10 height=10 style=width:50px></canvas><script>\
            const {log}=console,x=c.getContext('2d'),at=(a,b)=>[...x.getImageData(a,b,1,1).data].join();\
            x.fillStyle='#f00';x.fillRect(0,0,50,50);log(x.fillStyle,at(10,10),at(60,10));\
            x.save();x.translate(50,0);x.scale(2,2);x.globalAlpha=.5;x.fillStyle='rgb(0 0 255)';x.fillRect(0,0,10,10);x.restore();\
            log(at(60,10),x.globalAlpha,x.getTransform().a);\
            x.beginPath();x.arc(25,75,20,0,7);x.clip();x.fillStyle='lime';x.fillRect(0,50,100,50);log(at(25,75),at(2,52));\
            x.clearRect(20,70,10,10);log(at(25,75),at(25,60));\
            log(x.isPointInPath(25,75),x.isPointInPath(1,51),c.toDataURL().startsWith('data:image/png;base64,iVBOR'));\
            x.fillStyle='nonsense';log(x.fillStyle);\
            d.getContext('2d').fillRect(0,0,10,10);\
            const i=new Image();i.onload=()=>{log('load',i.width,i.complete);const y=d.getContext('2d');y.drawImage(i,0,0,10,10);log([...y.getImageData(1,1,1,1).data].join())};\
            i.src=c.toDataURL();log(i.complete);\
            const b=new Image();b.onerror=()=>log('error');b.src='data:image/png;base64,AAAA';b.decode().catch(e=>log(e.name))</script>";
        let mut out = Vec::new();
        let mut probe = Probe::new(page, "https://a.no/", (200, 200));
        probe.run(1000.0, &mut |_| None, &mut |_, line| {
            out.push(line.to_string());
            false
        });
        assert_eq!(
            out,
            [
                "#ff0000 255,0,0,255 0,0,0,0",
                "0,0,255,128 1 1",
                "0,255,0,255 0,0,0,0",
                "0,0,0,0 0,255,0,255",
                "true false true",
                "#00ff00",
                "false",
                "load 100 true",
                "255,0,0,255",
                "error",
                "EncodingError"
            ]
        );
        let mut px = alloc::vec![0u32; 200 * 200];
        let mut canvas = Canvas::new(&mut px, 200, 200).expect("a canvas");
        probe.draw(&mut canvas);
        let seen = |x: usize, y: usize| px[y * 200 + x] & 0xff_ffff;
        assert_eq!(seen(10, 10), 0xff_0000);
        // On white, half of it is seen; and the other is shown five times as large.
        assert_eq!(seen(60, 10), 0x7f_7fff);
        assert_eq!(seen(5, 105), 0xff_0000);
        assert_eq!(seen(150, 10), 0xff_ffff);
    }

    #[test]
    fn what_scripts_put_in_an_empty_frame_is_seen_there() {
        let page = "<!doctype html><style>body{margin:0}iframe{display:block;border:0;width:100px;height:60px}</style>\
            <iframe id=f></iframe><iframe id=g src=about:blank></iframe><iframe id=h src=https://b.no/x></iframe><script>\
            const {log}=console,d=f.contentDocument;d.body.style.cssText='margin:0;background:#f00';\
            d.body.appendChild(document.createElement('p')).id='p';\
            const w=g.contentWindow;w.document.open();w.document.write('<body style=\"margin:0;');\
            w.document.write('background:#00f\"><b id=x>b</b>');w.document.close();w.own=1;\
            log(d.getElementById('p').localName,w.document.getElementById('x').textContent,typeof w.Array,window.own,\
            w.parent===window,d.defaultView===f.contentWindow,w.frameElement===g,h.contentDocument);\
            const made=document.createElement('iframe');log(made.contentWindow,made.contentDocument)</script>";
        let mut probe = Probe::new(page, "https://a.no/", (200, 200));
        let mut said = Vec::new();
        probe.run(
            500.0,
            &mut |_| Some((200, Vec::new(), Vec::new())),
            &mut |_, line| {
                said.push(line.to_string());
                false
            },
        );
        assert_eq!(
            said,
            ["p b function undefined true true true null", "null null"]
        );
        let mut px = alloc::vec![0u32; 200 * 200];
        let mut canvas = Canvas::new(&mut px, 200, 200).expect("a canvas");
        probe.draw(&mut canvas);
        assert_eq!(px[50 * 200 + 80] & 0xff_ffff, 0xff_0000);
        assert_eq!(px[110 * 200 + 80] & 0xff_ffff, 0x00_00ff);
    }

    #[test]
    fn an_empty_frame_is_a_page_and_a_window_of_its_own() {
        let page = "<!doctype html><iframe id=f name=nm></iframe><script>const {log}=console;\
            const w=f.contentWindow,d=f.contentDocument;log(length,window[0]===w,frames[0]===w,nm===w);\
            d.open();d.write('<!doctype html><title>T</title><script>window.q=5;parent.mine=window===parent;\
            var own=q+1;function seven(){return 7}<\\/script><p>z');d.close();\
            log(w.q,window.q,mine,w.own,w.seven(),window.own,d.title,d.compatMode);d.title='abc';log(d.title);\
            log(d.body.ownerDocument===d,d.createElement('p').ownerDocument===d,document.body.ownerDocument===document);\
            let heard='';d.addEventListener('x',()=>heard+='d');w.addEventListener('x',()=>heard+='w');\
            addEventListener('x',()=>heard+='!');d.querySelector('p').dispatchEvent(new Event('x',{bubbles:true}));log(heard);\
            const g=document.createElement('iframe');let loads=0;g.onload=()=>loads++;document.body.append(g);\
            const old=g.contentDocument;old.body.innerHTML='old';log(loads);g.remove();document.body.append(g);\
            log(g.contentDocument===old,g.contentDocument.body.innerHTML==='');\
            const e=g.contentDocument;e.open();for(let n=0;n<3000;n++)e.write('<p>'+n);e.close();log(e.querySelectorAll('p').length);\
            const s=d.createElement('script');s.textContent='parent.runs=(parent.runs||0)+1';d.body.append(s);log(runs)</script>";
        let mut probe = Probe::new(page, "https://a.no/", (200, 200));
        let mut said = Vec::new();
        probe.run(
            900.0,
            &mut |_| Some((200, Vec::new(), Vec::new())),
            &mut |_, line| {
                said.push(line.to_string());
                false
            },
        );
        let want = [
            "1 true true true",
            "5 undefined false 6 7 undefined T CSS1Compat",
            "abc",
            "true true true",
            "dw",
            "1",
            "false true",
            "3000",
            "1",
        ];
        assert_eq!(said, want);
    }

    #[test]
    fn choices_are_put_in_and_taken_away_by_their_numbers() {
        let page = "<!doctype html><select id=s></select><script>const {log}=console;\
            s[0]=new Option('10',10);s.options[1]=new Option(25,25);s.options.add(new Option('c'));\
            log(s.length,s.options.length,s[1].value,s.options[2].text);s[1]=new Option('ny','n');\
            log(s.innerHTML);s.options.length=2;log(s.length);s[0]=null;log(s.length,s.value);s.length=0;log(s.length)</script>";
        let mut probe = Probe::new(page, "https://a.no/", (200, 200));
        let mut said = Vec::new();
        probe.run(400.0, &mut |_| None, &mut |_, line| {
            said.push(line.to_string());
            false
        });
        let all =
            "<option value=\"10\">10</option><option value=\"n\">ny</option><option>c</option>";
        assert_eq!(said, ["3 3 25 c", all, "2", "1 n", "0"]);
    }

    #[test]
    fn a_page_in_a_page_is_shown_pressed_and_spoken_to() {
        let outer = "<style>body{margin:0}iframe{display:block;border:0;width:100px;height:60px}</style>\
            <iframe id=f src=https://b.no/x></iframe><iframe id=g srcdoc='<body style=background:#0f0>'></iframe><script>\
            const {log}=console;f.onload=()=>{log('load');f.contentWindow.postMessage({a:[1,2]},'*')};\
            addEventListener('message',e=>log('out',JSON.stringify(e.data),e.origin,e.source===f.contentWindow));\
            try{f.contentWindow.document}catch(e){log(e.name)}</script>";
        let inner = "<style>body{margin:0;background:#f00}button{display:block;margin:0;width:50px;height:30px}\
            p{height:300px}</style><button id=k>k</button><p>p<script>\
            addEventListener('message',e=>{console.log('in',e.data.a.length,e.origin,e.source===parent,parent===self);\
            e.source.postMessage('svar',e.origin);parent.postMessage('nei','https://c.no')});\
            k.onclick=()=>parent.postMessage('trykk','*')</script>";
        let mut probe = Probe::new(outer, "https://a.no/", (200, 200));
        let mut said = Vec::new();
        let mut go = |probe: &mut Probe| {
            let mut fetch = |ask: &Ask| {
                assert_eq!(ask.url, "https://b.no/x");
                Some((200, Vec::new(), inner.as_bytes().to_vec()))
            };
            probe.run(500.0, &mut fetch, &mut |_, line| {
                said.push(line.to_string());
                false
            });
        };
        go(&mut probe);
        let seen = |probe: &Probe, x: usize, y: usize| {
            let mut px = alloc::vec![0u32; 200 * 200];
            let mut canvas = Canvas::new(&mut px, 200, 200).expect("a canvas");
            probe.draw(&mut canvas);
            px[y * 200 + x] & 0xff_ffff
        };
        assert_eq!(seen(&probe, 80, 10), 0xff_0000);
        assert_eq!(seen(&probe, 80, 90), 0x00_ff00);
        assert_eq!(seen(&probe, 150, 10), 0xff_ffff);
        assert!(probe.page.press_in_frame(200, (10, 10), 0.0));
        assert!(!probe.page.press_in_frame(200, (150, 10), 0.0));
        go(&mut probe);
        // It is moved by itself, no further than it is high.
        assert!(probe.page.wheel(200, (10, 10), 5000));
        assert!(!probe.page.wheel(200, (10, 10), 5));
        assert_eq!(
            said,
            [
                "SecurityError",
                "load",
                // What is heard is only told of later: first by the page around.
                "out \"svar\" https://b.no true",
                "in 2 https://a.no true false",
                "out \"trykk\" https://b.no true",
            ]
        );
    }

    #[test]
    fn a_server_may_say_where_its_page_is_shown() {
        let of = |name: &str, value: &str, own: &str| {
            let headers = [(name.to_string(), value.to_string())];
            crate::web::lets(&headers, own, "https://www.a.no/side")
        };
        assert!(of("X-Other", "deny", "https://b.no/"));
        assert!(!of("X-Frame-Options", "DENY", "https://www.a.no/"));
        assert!(!of("x-frame-options", "SAMEORIGIN", "https://b.no/"));
        assert!(of("x-frame-options", "SAMEORIGIN", "https://www.a.no/x"));
        let policy = |list: &str| {
            let value = format!("default-src 'self'; frame-ancestors {list}");
            of("Content-Security-Policy", &value, "https://b.no/")
        };
        assert!(!policy("'none'") && !policy("'self'") && !policy("https://c.no"));
        assert!(policy("*") && policy("'self' https://*.a.no") && policy("www.a.no"));
    }

    #[test]
    fn a_database_keeps_what_scripts_put_in_it_in_the_order_of_its_keys() {
        let page = "<script>const {log}=console,p=r=>new Promise((y,n)=>{r.onsuccess=()=>y(r.result);r.onerror=()=>n(r.error)});\
            (async()=>{const o=indexedDB.open('d',2);\
            o.onupgradeneeded=e=>{log('up',e.oldVersion,e.newVersion);\
              const s=o.result.createObjectStore('s',{keyPath:'id',autoIncrement:true});\
              s.createIndex('name','name');s.createIndex('tag','tags',{multiEntry:true})};\
            const db=await p(o);let t=db.transaction('s','readwrite'),s=t.objectStore('s');\
            await p(s.add({name:'Kari',tags:['a','b']}));await p(s.put({id:10,name:'Ola',tags:['b'],d:new Date(5)}));\
            log(await p(s.add({name:'Bo'})));\
            s=db.transaction('s').objectStore('s');\
            log((await p(s.getAll())).map(v=>v.id).join(),(await p(s.get(10))).d.getTime());\
            log(await p(s.count(IDBKeyRange.bound(2,10))),(await p(s.index('tag').getAllKeys('b'))).join());\
            const seen=[];await new Promise(y=>{s.index('name').openCursor(null,'prev').onsuccess=e=>{\
              const c=e.target.result;if(!c)return y();seen.push(c.key);c.continue()}});log(seen.join());\
            t=db.transaction('s','readwrite');t.onabort=()=>log('abort',t.error.name);\
            t.objectStore('s').clear();t.objectStore('s').add({id:1});t.objectStore('s').add({id:1});\
            await new Promise(y=>setTimeout(y,50));log(await p(db.transaction('s').objectStore('s').count()));\
            try{db.transaction('s').objectStore('s').put({})}catch(e){log(e.name)}\
            log(Object.keys(localStorage).length)})()</script>";
        assert_eq!(
            lines(page, 2000.0),
            [
                "up 0 2",
                "11",
                "1,10,11 5",
                "1 1,10",
                "Ola,Kari,Bo",
                "abort ConstraintError",
                "3",
                "ReadOnlyError",
                "0"
            ]
        );
    }
}
