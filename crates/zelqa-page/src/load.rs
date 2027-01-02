// SPDX-License-Identifier: Apache-2.0
//! The scripts of a page: fetched, and run in the order the page means them to be. Plain
//! ones each in its turn, then those that wait for the page and modules, and those that
//! wait for nobody whenever they come.

use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use zelqa_js::{Fault, Id, NONE, Res, Text, Value, Vm};

use crate::helpers::{ask, bytes};
use crate::hook;
use crate::nodes::{self, ELEMENT, node, node_mut};
use crate::state::{Known, page};

/// The most modules of one page.
const MOST_MODULES: usize = 3000;
/// How long `load` waits for scripts that wait for nobody, in milliseconds.
const PATIENCE: f64 = 8000.0;

/// What the web answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Words {
    /// Asked for, or a module whose parts are being fetched.
    Waits,
    Here(String),
    Gone,
}

#[derive(Debug)]
struct Script {
    /// The element, by the number it is held by.
    held: u32,
    module: bool,
    url: String,
    text: Words,
    /// Fetched, so that the element is told how it went.
    fetched: bool,
}

/// What an answer is for.
#[derive(Debug)]
enum For {
    Script(usize),
    Module(String),
}

#[derive(Debug, Default)]
struct Module {
    /// The addresses of those it asks for, as it names them.
    asks: Vec<String>,
    here: bool,
    gone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Stage {
    #[default]
    Reading,
    Read,
    Whole,
}

#[derive(Debug, Default)]
pub struct Loader {
    all: Vec<Script>,
    first: VecDeque<usize>,
    later: VecDeque<usize>,
    /// Put there by scripts to be run in their order: they hold up only each other.
    turns: VecDeque<usize>,
    loose: Vec<usize>,
    waiting: BTreeMap<u32, For>,
    modules: BTreeMap<String, Module>,
    /// From where and as what each module was named, and where that is.
    names: BTreeMap<(String, String), String>,
    /// `import()` whose module has not come: its number, and where it is.
    imports: Vec<(u32, String)>,
    inline: u32,
    stage: Stage,
    all_read: bool,
    /// All of the page is there. What a script has left for later is done when it is.
    whole: bool,
    /// When `load` is told whatever still waits.
    until: f64,
}

/// Tells of what went wrong, as the page may want to hear.
fn wrong(vm: &mut Vm, fault: Fault) {
    match fault {
        Fault::Throw(v) | Fault::Return(v) => {
            hook(vm, "report", &[v]).ok();
        }
        Fault::Stop(why) => vm.host.say("error", why),
    }
}

/// What has been left to be done.
pub fn jobs(vm: &mut Vm) {
    if let Err(fault) = vm.run_jobs() {
        wrong(vm, fault);
    }
}

/// The element's kind of script: whether it is a module, or `None` when it is not run.
fn kind_of(vm: &Vm, id: Id) -> Option<bool> {
    let n = node(vm, id)?;
    let kind = n.attr("type").unwrap_or("").trim().to_ascii_lowercase();
    let kind = kind.split(';').next().unwrap_or("").trim();
    match kind {
        "module" => Some(true),
        _ if n.attr("nomodule").is_some() => None,
        "" => {
            let old = n.attr("language").unwrap_or("").to_ascii_lowercase();
            (old.is_empty() || old.contains("script")).then_some(false)
        }
        kind if kind.ends_with("/javascript") || kind.ends_with("/ecmascript") => Some(false),
        "application/x-javascript" => Some(false),
        _ => None,
    }
}

fn text_in(vm: &Vm, id: Id) -> String {
    let words = |id: &Id| node(vm, *id).map(|n| n.text.read());
    let all: Vec<String> = nodes::children(vm, id).iter().filter_map(words).collect();
    all.concat()
}

/// A script has been put on the page by another. One that says it all itself is run at
/// once; one to be fetched waits.
pub fn found(vm: &mut Vm, id: Id, ordered: bool) -> Res<()> {
    let Some(n) = node(vm, id) else {
        return Ok(());
    };
    if n.begun {
        return Ok(());
    }
    let map = n.attr("type") == Some("importmap");
    let fetched = n.attr("src").is_some();
    let text = text_in(vm, id);
    if map {
        begun(vm, id);
        let text = vm.text(&text);
        hook(vm, "map", &[text])?;
        return Ok(());
    }
    let Some(module) = kind_of(vm, id) else {
        return Ok(());
    };
    if !fetched && text.trim().is_empty() {
        // It may be given its words later.
        return Ok(());
    }
    begun(vm, id);
    if fetched || module || ordered {
        page(vm).scripts.push((id, ordered));
        vm.hold(Value::Obj(id));
        return Ok(());
    }
    let here = page(vm).address.clone();
    run_plain(vm, id, &text, &here);
    Ok(())
}

fn begun(vm: &mut Vm, id: Id) {
    if let Some(n) = node_mut(vm, id) {
        n.begun = true;
    }
}

fn run_plain(vm: &mut Vm, id: Id, text: &str, url: &str) {
    hook(vm, "current", &[Value::Obj(id)]).ok();
    if let Err(fault) = vm.run_script(text, url) {
        wrong(vm, fault);
    }
    hook(vm, "current", &[Value::Null]).ok();
}

impl Loader {
    pub fn new() -> Self {
        Loader {
            whole: true,
            ..Loader::default()
        }
    }

    pub fn is_loading(&self) -> bool {
        self.stage != Stage::Whole
    }

    /// Finds the scripts of a page that has just been read.
    pub fn gather(&mut self, vm: &mut Vm) {
        let doc = page(vm).doc;
        self.until = page(vm).now + PATIENCE;
        let mut at = nodes::onward(vm, doc, doc);
        while at != NONE {
            let is = node(vm, at).is_some_and(|n| n.kind == ELEMENT && &*n.tag == "script");
            if is {
                self.add(vm, at, None);
            }
            at = nodes::onward(vm, doc, at);
        }
    }

    /// Takes in one script: where it stands in the order when it was put there by another
    /// (`Some`), or is found on the page.
    fn add(&mut self, vm: &mut Vm, id: Id, put: Option<bool>) {
        let Some(n) = node(vm, id) else {
            return;
        };
        if n.attr("type") == Some("importmap") {
            let text = text_in(vm, id);
            let text = vm.text(&text);
            hook(vm, "map", &[text]).ok();
            begun(vm, id);
            return;
        }
        let Some(module) = kind_of(vm, id) else {
            return;
        };
        let src = n.attr("src").map(ToString::to_string);
        let (free, defers) = (n.attr("async").is_some(), n.attr("defer").is_some());
        begun(vm, id);
        let number = self.all.len();
        let held = vm.hold(Value::Obj(id));
        let mut script = Script {
            held,
            module,
            url: page(vm).address.clone(),
            text: Words::Waits,
            fetched: src.is_some(),
        };
        match &src {
            Some(src) => {
                let to = vm.text(src);
                match hook(vm, "join", &[to]).and_then(|v| vm.to_string(&v)) {
                    Ok(url) if url.starts_with("http") => script.url = url,
                    _ => script.text = Words::Gone,
                }
            }
            None if module => {
                self.inline += 1;
                script.url = alloc::format!("{}#\u{1}{}", script.url, self.inline);
            }
            None => script.text = Words::Here(text_in(vm, id)),
        }
        let url = script.url.clone();
        let gone = script.text == Words::Gone;
        self.all.push(script);
        let fetched = src.is_some();
        match put {
            Some(false) => self.loose.push(number),
            Some(true) => self.turns.push_back(number),
            None if free && (fetched || module) => self.loose.push(number),
            None if module || (defers && fetched) => self.later.push_back(number),
            None => self.first.push_back(number),
        }
        if gone {
            return;
        }
        if module && fetched {
            self.want(vm, &url);
        } else if module {
            let text = text_in(vm, id);
            self.modules.insert(url.clone(), Module::default());
            self.came(vm, &url, Some(&text));
        } else if fetched && let Ok(ask) = ask_for(vm, &url) {
            self.waiting.insert(ask, For::Script(number));
        }
    }

    /// Asks for a module, unless it has been.
    fn want(&mut self, vm: &mut Vm, url: &str) {
        if self.modules.contains_key(url) {
            return;
        }
        let mut new = Module::default();
        if self.modules.len() >= MOST_MODULES || !url.starts_with("http") {
            new.gone = true;
        } else if let Ok(ask) = ask_for(vm, url) {
            self.waiting.insert(ask, For::Module(url.to_string()));
        } else {
            new.gone = true;
        }
        self.modules.insert(url.to_string(), new);
    }

    /// A module has come, or will not. Asks for those it asks for.
    fn came(&mut self, vm: &mut Vm, url: &str, text: Option<&str>) {
        let read = text.map(|text| {
            // What is not a script may be asked for too: as its words, in a module.
            if url
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .ends_with(".json")
            {
                let whole = alloc::format!("export default ({text}\n);");
                return vm.add_module(&Text::from(url), &whole);
            }
            vm.add_module(&Text::from(url), text)
        });
        let names = match read {
            Some(Ok(names)) => Some(names),
            Some(Err(fault)) => {
                wrong(vm, fault);
                None
            }
            None => None,
        };
        let mut asks = Vec::new();
        for name in names.iter().flatten() {
            if let Some(to) = self.resolve(vm, url, &name.read()) {
                asks.push(to);
            } else {
                asks.push(String::new());
            }
        }
        for to in &asks {
            if !to.is_empty() {
                self.want(vm, to);
            }
        }
        if let Some(module) = self.modules.get_mut(url) {
            module.here = names.is_some();
            module.gone = names.is_none();
            module.asks = asks;
        }
    }

    fn resolve(&mut self, vm: &mut Vm, from: &str, name: &str) -> Option<String> {
        let key = (from.to_string(), name.to_string());
        if let Some(known) = self.names.get(&key) {
            return Some(known.clone());
        }
        let args = [vm.text(name), vm.text(from)];
        let to = match hook(vm, "resolve", &args) {
            Ok(Value::Str(to)) => to.read(),
            _ => return None,
        };
        self.names.insert(key, to.clone());
        Some(to)
    }

    /// Whether a module and all it asks for have come: `None` as long as some may.
    fn is_ready(&self, url: &str) -> Option<bool> {
        let mut seen = BTreeSet::new();
        let mut left = Vec::from([url]);
        let mut waits = false;
        while let Some(at) = left.pop() {
            if !seen.insert(at) {
                continue;
            }
            match self.modules.get(at) {
                Some(m) if m.gone => return Some(false),
                Some(m) if m.here => left.extend(m.asks.iter().map(String::as_str)),
                Some(_) => waits = true,
                None => return Some(false),
            }
        }
        (!waits).then_some(true)
    }

    fn run_module(&mut self, vm: &mut Vm, url: &str) -> Res<Id> {
        let Some(at) = vm.find_module(&Text::from(url)) else {
            return Err(Fault::Stop("no such module"));
        };
        let names = &self.names;
        vm.run_module(at, &|from, name| {
            let key = (from.read(), name.read());
            Text::from(names.get(&key).map_or("", String::as_str))
        })
    }

    pub fn take(&mut self, vm: &mut Vm, number: u32, answer: Option<Answer>) {
        let what = self.waiting.remove(&number);
        let good = answer.as_ref().filter(|a| (200..300).contains(&a.status));
        let text = good.map(|a| {
            let is = |h: &&(String, String)| h.0.eq_ignore_ascii_case("content-type");
            let kind = a.headers.iter().find(is).map_or("", |h| h.1.as_str());
            zelqa_browser::encodings::text_of(&kind.to_ascii_lowercase(), &a.body)
        });
        match what {
            Some(For::Script(at)) => {
                self.all[at].text = text.map_or(Words::Gone, Words::Here);
            }
            Some(For::Module(url)) => self.came(vm, &url, text.as_deref()),
            None => {
                let answer = answer.unwrap_or(Answer {
                    status: 0,
                    url: String::new(),
                    headers: Vec::new(),
                    body: Vec::new(),
                });
                if let Err(fault) = tell(vm, number, answer) {
                    wrong(vm, fault);
                }
            }
        }
    }

    /// After a piece of work: scripts that were put on the page, and modules asked for.
    pub fn look_after(&mut self, vm: &mut Vm) {
        for (id, ordered) in core::mem::take(&mut page(vm).scripts) {
            self.add(vm, id, Some(ordered));
        }
        for wanted in core::mem::take(&mut vm.wanted) {
            let (from, name) = (wanted.from.read(), wanted.name.read());
            match self.resolve(vm, &from, &name) {
                Some(url) => {
                    self.want(vm, &url);
                    self.imports.push((wanted.promise, url));
                }
                None => {
                    let why = alloc::format!("Failed to resolve module specifier '{name}'");
                    let why = vm.error(zelqa_js::Err::Type, &why);
                    vm.import_done(wanted.promise, Err(Value::Obj(why))).ok();
                }
            }
        }
    }

    /// The first of these that can go on.
    fn next_ready(&self, at: usize) -> bool {
        let script = &self.all[at];
        match (&script.text, script.module) {
            (Words::Gone | Words::Here(_), _) => true,
            (Words::Waits, true) => self.is_ready(&script.url).is_some(),
            _ => false,
        }
    }

    pub fn has_work(&self) -> bool {
        let front = |q: &VecDeque<usize>| q.front().is_some_and(|&at| self.next_ready(at));
        let read = self.first.is_empty();
        front(&self.first)
            || (read
                && (front(&self.later) || (self.stage == Stage::Reading && self.later.is_empty())))
            || front(&self.turns)
            || (self.stage == Stage::Read && self.loose.is_empty() && self.turns.is_empty())
            || self.loose.iter().any(|&at| self.next_ready(at))
            || self.imports.iter().any(|i| self.is_ready(&i.1).is_some())
    }

    /// Does one thing; whether there was any.
    pub fn step(&mut self, vm: &mut Vm) -> bool {
        if let Some(&at) = self.first.front()
            && self.next_ready(at)
        {
            self.first.pop_front();
            let id = self.element(vm, at);
            // What comes after it on the page has not been read yet.
            let to_come = nodes::cut_after(vm, id);
            self.whole = false;
            self.run(vm, at);
            self.whole = true;
            let new = nodes::put_back(vm, to_come);
            let next = self
                .first
                .front()
                .map_or(NONE, |&next| self.element(vm, next));
            if let Err(fault) = nodes::now_read(vm, new, next) {
                wrong(vm, fault);
            }
            jobs(vm);
            return true;
        }
        if self.first.is_empty() {
            // All of the page has been read, and those that waited for that begin.
            if self.stage == Stage::Reading && !core::mem::replace(&mut self.all_read, true) {
                reach(vm, "read");
                return true;
            }
            if let Some(&at) = self.later.front()
                && self.next_ready(at)
            {
                self.later.pop_front();
                self.run(vm, at);
                return true;
            }
            if self.stage == Stage::Reading && self.later.is_empty() {
                self.stage = Stage::Read;
                reach(vm, "interactive");
                return true;
            }
        }
        if let Some(&at) = self.turns.front()
            && self.next_ready(at)
        {
            self.turns.pop_front();
            self.run(vm, at);
            return true;
        }
        if let Some(n) = self.loose.iter().position(|&at| self.next_ready(at)) {
            let at = self.loose.remove(n);
            self.run(vm, at);
            return true;
        }
        if let Some(n) = self
            .imports
            .iter()
            .position(|i| self.is_ready(&i.1).is_some())
        {
            let (promise, url) = self.imports.remove(n);
            self.import(vm, promise, &url);
            return true;
        }
        let late = page(vm).now > self.until;
        let pictures = page(vm).held_by > 0 && page(vm).measure.is_some();
        let waits = !self.loose.is_empty() || !self.turns.is_empty() || pictures;
        if self.stage == Stage::Read && (!waits || late) {
            self.stage = Stage::Whole;
            reach(vm, "complete");
            return true;
        }
        if core::mem::take(&mut page(vm).look) {
            if let Err(fault) = hook(vm, "look", &[]) {
                wrong(vm, fault);
            }
            return true;
        }
        for name in ["tick", "frame"] {
            match hook(vm, name, &[]) {
                Ok(Value::Bool(true)) => return true,
                Ok(_) => {}
                Err(fault) => {
                    wrong(vm, fault);
                    return true;
                }
            }
        }
        false
    }

    fn import(&mut self, vm: &mut Vm, promise: u32, url: &str) {
        let got = match self.is_ready(url) {
            Some(true) => self.run_module(vm, url),
            _ => {
                let why = alloc::format!("Failed to fetch dynamically imported module: {url}");
                let why = vm.error(zelqa_js::Err::Type, &why);
                Err(Fault::Throw(Value::Obj(why)))
            }
        };
        let done = match got {
            Ok(_) => {
                let at = vm.find_module(&Text::from(url)).unwrap_or(0);
                vm.import_done(promise, Ok(at))
            }
            Err(Fault::Throw(why)) => vm.import_done(promise, Err(why)),
            Err(fault) => {
                wrong(vm, fault);
                vm.import_done(promise, Err(Value::Undef))
            }
        };
        if let Err(fault) = done {
            wrong(vm, fault);
        }
    }

    fn element(&self, vm: &Vm, at: usize) -> Id {
        match &vm.held[self.all[at].held as usize] {
            Value::Obj(id) => *id,
            _ => NONE,
        }
    }

    fn run(&mut self, vm: &mut Vm, at: usize) {
        let script = &mut self.all[at];
        let (held, url, fetched) = (script.held, script.url.clone(), script.fetched);
        let text = core::mem::replace(&mut script.text, Words::Gone);
        let element = vm.held[held as usize].clone();
        let good = match (text, script.module) {
            (Words::Here(text), _) => {
                if let Value::Obj(id) = element {
                    run_plain(vm, id, &text, &url);
                }
                true
            }
            (Words::Waits, true) if self.is_ready(&url) == Some(true) => {
                if let Err(fault) = self.run_module(vm, &url) {
                    wrong(vm, fault);
                }
                true
            }
            _ => false,
        };
        if self.whole {
            jobs(vm);
        }
        if fetched && let Err(fault) = hook(vm, "ended", &[element, Value::Bool(good)]) {
            wrong(vm, fault);
        }
        vm.let_go(held);
    }
}

fn reach(vm: &mut Vm, stage: &str) {
    let stage = vm.text(stage);
    if let Err(fault) = hook(vm, "reach", &[stage]) {
        wrong(vm, fault);
    }
}

fn ask_for(vm: &mut Vm, url: &str) -> Res<u32> {
    let headers = Vec::from([("Accept".to_string(), "*/*".to_string())]);
    ask(
        vm,
        "GET".to_string(),
        url.to_string(),
        (headers, Known::Site),
        Vec::new(),
    )
}

/// Gives a script what it asked the web for.
fn tell(vm: &mut Vm, number: u32, answer: Answer) -> Res<()> {
    let mut headers = Vec::new();
    for (name, value) in &answer.headers {
        headers.push(vm.text(name));
        headers.push(vm.text(value));
    }
    let headers = vm.list(headers);
    // Held on to while the bytes are put beside them.
    let held = vm.hold(headers.clone());
    let body = bytes(vm, answer.body)?;
    vm.let_go(held);
    let url = vm.text(&answer.url);
    let status = Value::Num(f64::from(answer.status));
    let args = [Value::Num(f64::from(number)), status, url, headers, body];
    hook(vm, "answer", &args)?;
    Ok(())
}
