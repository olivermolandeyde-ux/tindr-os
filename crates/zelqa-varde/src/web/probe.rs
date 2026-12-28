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
        let page = self.page.clone();
        // One that never comes to rest is left.
        for _ in 0..20_000 {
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
            page.laid(self.size.0);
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
            let lines = match &mut *page.scripts.borrow_mut() {
                Some(scripts) => scripts.said(),
                None => Vec::new(),
            };
            if lines.iter().any(|(level, line)| done(level, line)) {
                return;
            }
            page.wishes();
            if page.is_changed() {
                page.renew();
                busy = true;
            }
            if !busy {
                let due = page.work_due();
                if due > end {
                    return;
                }
                self.now = self.now.max(due) + 1.0;
            }
        }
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
}
