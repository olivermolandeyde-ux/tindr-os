// SPDX-License-Identifier: Apache-2.0
//! The rest of what the machine's own scripts can ask of it: of the window, of fields, of
//! time and of the web.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use zelqa_browser::encodings::{self, Encoding};
use zelqa_browser::web::{faults, pictures};
use zelqa_js::{Args, Fault, Id, Kind, NONE, Native, Res, Text, Value, Vm};

use crate::hook;
use crate::nodes::{self, node, node_mut, string_arg};
use crate::state::{Ask, Known, Wish, page, page_of};

/// What the browser says it is.
const AGENT: &str = "Mozilla/5.0 (ZELQA) ZELQA/1.0 Nett/1.0";
/// The most that waits to be fetched at once.
const MOST_ASKS: usize = 2000;

fn num(v: f32) -> Value {
    Value::Num(f64::from(v))
}

pub fn node_of(vm: &Vm, a: Args, at: usize) -> Id {
    match vm.arg(a, at) {
        Value::Obj(id) if node(vm, id).is_some() => id,
        _ => NONE,
    }
}

fn wish(vm: &mut Vm, wish: Wish) -> Res {
    page(vm).wishes.push(wish);
    Ok(Value::Undef)
}

/// The bytes of a `Uint8Array`.
pub fn bytes_of(vm: &Vm, v: &Value) -> Vec<u8> {
    if let Value::Obj(id) = v
        && let Kind::Typed(t) = &vm.heap.obj(*id).kind
        && let Kind::Buffer(b) = &vm.heap.obj(t.buffer).kind
    {
        return b[t.from..t.from + t.len].to_vec();
    }
    Vec::new()
}

/// A `Uint8Array` of these.
pub fn bytes(vm: &mut Vm, all: Vec<u8>) -> Res {
    let key = vm.key("Uint8Array");
    let global = Value::Obj(vm.global);
    let maker = vm.get(&global, key)?;
    vm.need(all.len())?;
    let buffer = vm.make(vm.p.buffer, Kind::Buffer(all));
    vm.construct(&maker, &[Value::Obj(buffer)], &maker)
}

fn list_of(vm: &mut Vm, all: &[f32]) -> Value {
    let all = all.iter().map(|&v| num(v)).collect();
    vm.list(all)
}

const ALL: &[(&str, u32, Native)] = &[
    ("common", 1, |vm, a| {
        if let Value::Obj(proto) = vm.arg(a, 0) {
            nodes::common(vm, proto);
        }
        Ok(Value::Undef)
    }),
    ("lists", 1, |vm, a| {
        if let Value::Obj(proto) = vm.arg(a, 0) {
            vm.hold(Value::Obj(proto));
            page(vm).list_proto = proto;
        }
        Ok(Value::Undef)
    }),
    ("proto", 2, |vm, a| {
        let name = string_arg(vm, a, 0)?;
        if let Value::Obj(proto) = vm.arg(a, 1) {
            vm.hold(Value::Obj(proto));
            page(vm).protos.insert(Rc::from(name), proto);
        }
        Ok(Value::Undef)
    }),
    ("document", 0, |vm, _| {
        let doc = page(vm).doc;
        let proto = page(vm).protos.get("#document").copied();
        vm.heap.obj_mut(doc).proto = proto.unwrap_or(NONE);
        Ok(Value::Obj(doc))
    }),
    ("agent", 0, |vm, _| Ok(vm.text(AGENT))),
    ("now", 0, |vm, _| {
        // It goes on a little each time it is asked, so that nobody waits for it in vain.
        let p = page(vm);
        p.now += 0.005;
        Ok(Value::Num(p.now))
    }),
    ("begun", 0, |vm, _| Ok(Value::Num(page(vm).begun))),
    ("wake", 1, |vm, a| {
        let at = vm.arg(a, 0);
        let at = vm.to_num(&at)?;
        page(vm).look |= at == 0.0;
        Ok(Value::Undef)
    }),
    ("observed", 1, |vm, a| {
        page(vm).observed = vm.truthy(&vm.arg(a, 0));
        Ok(Value::Undef)
    }),
    ("customs", 1, |vm, a| {
        page(vm).customs = true;
        if let Value::Str(name) = vm.arg(a, 0) {
            page(vm).defined.insert(Rc::from(name.read()));
            page(vm).changed();
        }
        Ok(Value::Undef)
    }),
    ("version", 0, |vm, _| {
        Ok(Value::Num(page(vm).version as f64))
    }),
    ("isQuiet", 0, |vm, _| Ok(Value::Bool(page(vm).quiet))),
    ("script", 2, |vm, a| {
        let id = node_of(vm, a, 0);
        let ordered = vm.truthy(&vm.arg(a, 1));
        if let Some(n) = node_mut(vm, id) {
            // Written into the page, it is run after all.
            n.begun &= !ordered;
            crate::load::found(vm, id, ordered)?;
        }
        Ok(Value::Undef)
    }),
    ("place", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let place = nodes::place_of(vm, id);
        Ok(match place {
            Some(place) => list_of(vm, &place),
            None => Value::Null,
        })
    }),
    ("style", 3, |vm, a| {
        let id = node_of(vm, a, 0);
        let (part, name) = (string_arg(vm, a, 1)?, string_arg(vm, a, 2)?);
        let p = page_of(vm);
        let Some(measure) = p.measure.clone() else {
            return Ok(Value::Null);
        };
        let root = || match nodes::picture_of(vm, p.doc, 0) {
            Some(zelqa_browser::html::Node::Element(root)) => Some(root),
            _ => None,
        };
        let said = measure.style(&root, p.version, (id, &part), &name);
        Ok(said.map_or(Value::Null, |v| Value::Str(Text::from(v))))
    }),
    ("styleNames", 0, |vm, _| {
        let all = zelqa_browser::web::style::names().into_iter();
        let all = all.map(|name| vm.text(name)).collect();
        Ok(vm.list(all))
    }),
    ("size", 1, |vm, a| {
        // As it is by itself, however it is turned.
        let id = node_of(vm, a, 0);
        Ok(match page(vm).sizes.get(&id).copied() {
            Some((w, h)) => list_of(vm, &[w as f32, h as f32]),
            None => Value::Null,
        })
    }),
    ("tracks", 2, |vm, a| {
        // What the columns of a grid came to, or its rows. It has been laid out already.
        let id = node_of(vm, a, 0);
        let down = usize::from(vm.truthy(&vm.arg(a, 1)));
        let own = page(vm).tracks.get(&id).cloned();
        Ok(match own.filter(|t| !t[down].is_empty()) {
            Some(own) => vm.text(&zelqa_browser::web::style::came_to(&own[down])),
            None => Value::Null,
        })
    }),
    ("inside", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        Ok(match nodes::inside_of(vm, id) {
            Some((w, h)) => list_of(vm, &[w as f32, h as f32]),
            None => Value::Null,
        })
    }),
    ("rolled", 1, |vm, a| {
        // How far what is in it is scrolled, if it is.
        let id = node_of(vm, a, 0);
        Ok(match page(vm).rolled.get(&id).copied() {
            Some([_, (x, y)]) => list_of(vm, &[x as f32, y as f32]),
            None => Value::Null,
        })
    }),
    ("roll", 3, |vm, a| {
        let id = node_of(vm, a, 0);
        let mut to = [0; 2];
        for (n, to) in to.iter_mut().enumerate() {
            let v = vm.arg(a, n + 1);
            *to = vm.to_num(&v)?.clamp(0.0, 1e7) as i32;
        }
        let to = (to[0], to[1]);
        page(vm).rolled.entry(id).or_insert([(0, 0), to])[1] = to;
        wish(vm, Wish::Roll(id, to))
    }),
    ("reach", 1, |vm, a| {
        // How far right and down what is in it goes.
        let id = node_of(vm, a, 0);
        let mut far = (f32::MIN, f32::MIN);
        let mut left = nodes::children(vm, id);
        while let Some(at) = left.pop() {
            if let Some([x, y, w, h]) = nodes::place_of(vm, at) {
                far = (far.0.max(x + w), far.1.max(y + h));
            }
            left.extend(nodes::children(vm, at));
        }
        Ok(list_of(vm, &[far.0, far.1]))
    }),
    ("under", 2, |vm, a| {
        let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
        let (x, y) = (vm.to_num(&x)? as f32, vm.to_num(&y)? as f32);
        // The last of those that are there is the innermost.
        let within = |p: &[f32; 4]| x >= p[0] && y >= p[1] && x < p[0] + p[2] && y < p[1] + p[3];
        let mut found = NONE;
        let mut best = f32::INFINITY;
        for (&id, place) in &page_of(vm).places {
            let size = place[2] * place[3];
            if within(place) && size <= best && node(vm, id).is_some() {
                (found, best) = (id, size);
            }
        }
        Ok(if found == NONE {
            Value::Null
        } else {
            Value::Obj(found)
        })
    }),
    ("isLaid", 0, |vm, _| Ok(Value::Bool(page(vm).laid))),
    ("view", 0, |vm, _| {
        let p = page(vm);
        let all = [p.window.0, p.window.1, p.scrolled, p.height];
        Ok(list_of(vm, &all))
    }),
    ("scroll", 1, |vm, a| {
        let to = vm.arg(a, 0);
        let to = vm.to_num(&to)?;
        wish(vm, Wish::Scroll(to.clamp(0.0, 1e7) as i32))
    }),
    ("isCss", 2, |vm, a| {
        let (name, value) = (string_arg(vm, a, 0)?, string_arg(vm, a, 1)?);
        use zelqa_browser::web::grammar::{is_known, is_valid};
        Ok(Value::Bool(is_known(&name) && is_valid(&name, &value)))
    }),
    ("hasCss", 2, |vm, a| {
        let (name, value) = (string_arg(vm, a, 0)?, string_arg(vm, a, 1)?);
        let has = zelqa_browser::web::grammar::is_supported(&name, &value);
        Ok(Value::Bool(has))
    }),
    ("asksCss", 1, |vm, a| {
        let asked = string_arg(vm, a, 0)?;
        Ok(Value::Bool(zelqa_browser::web::grammar::holds(&asked)))
    }),
    ("media", 1, |vm, a| {
        let asked = string_arg(vm, a, 0)?;
        let (w, h) = page(vm).window;
        let is = zelqa_browser::web::sheet::window_is(&asked, w, h);
        Ok(Value::Bool(is))
    }),
    ("variable", 1, |vm, a| {
        let name = string_arg(vm, a, 0)?;
        let v = page(vm).variables.get(&name).cloned();
        Ok(v.map_or(Value::Null, |v| Value::Str(Text::from(v))))
    }),
    // The file that an `<img>` shows, out of all it may.
    ("chosen", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let window = page(vm).window;
        let el = nodes::pictured(vm, id);
        let chosen = el.as_ref().and_then(|el| pictures::source(el, window));
        Ok(chosen.map_or(Value::Null, |v| Value::Str(Text::from(v))))
    }),
    ("holds", 1, |vm, a| {
        let more = vm.arg(a, 0);
        page(vm).held_by += vm.to_num(&more)? as i32;
        Ok(Value::Undef)
    }),
    ("pixels", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let size = page(vm).pictures.get(&id).copied();
        Ok(match size {
            Some((w, h)) => list_of(vm, &[w as f32, h as f32]),
            None => Value::Null,
        })
    }),
    ("focus", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let was = core::mem::replace(&mut page(vm).focus, id);
        let how = vm.object();
        for (id, kind) in [(was, "blur"), (id, "focus")] {
            if id != NONE {
                let kind = vm.text(kind);
                hook(vm, "user", &[Value::Obj(id), kind, Value::Obj(how)])?;
            }
        }
        wish(vm, Wish::Focus(if id == NONE { 0 } else { id }))
    }),
    // Whether a dialog keeps from all else, and what the pointer is over.
    ("modal", 2, |vm, a| {
        let id = node_of(vm, a, 0);
        let kind = match vm.arg(a, 1) {
            Value::Num(v) => v as u8,
            _ => 0,
        };
        if let Some(n) = nodes::node_mut(vm, id) {
            n.modal = kind;
        }
        nodes::touch(vm, id);
        Ok(Value::Undef)
    }),
    ("over", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        page(vm).hovered = if id == NONE { 0 } else { id };
        Ok(Value::Undef)
    }),
    ("focused", 0, |vm, _| {
        let id = page(vm).focus;
        Ok(match nodes::is_connected(vm, id) {
            true => Value::Obj(id),
            false => Value::Null,
        })
    }),
    ("value", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let v = node(vm, id).and_then(|n| n.value.clone());
        Ok(v.map_or(Value::Null, Value::Str))
    }),
    ("setValue", 2, |vm, a| {
        let id = node_of(vm, a, 0);
        let v = match vm.arg(a, 1) {
            Value::Null => None,
            v => Some(vm.to_text(&v)?),
        };
        if let Some(n) = node_mut(vm, id) {
            n.value = v;
            n.typed = false;
            n.caret = None;
            page(vm).written.insert(id);
            nodes::touch(vm, id);
        }
        Ok(Value::Undef)
    }),
    // What is wrong with what is written in a field, as the bits of it and as words;
    // nothing for one that is left alone.
    ("caret", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        Ok(match node(vm, id).and_then(|n| n.caret) {
            Some((from, to)) => list_of(vm, &[from as f32, to as f32]),
            None => Value::Null,
        })
    }),
    ("setCaret", 3, |vm, a| {
        let id = node_of(vm, a, 0);
        let (from, to) = (vm.arg(a, 1), vm.arg(a, 2));
        let (from, to) = (vm.to_num(&from)? as u32, vm.to_num(&to)? as u32);
        if let Some(n) = node_mut(vm, id) {
            n.caret = Some((from, to));
        }
        wish(vm, Wish::Caret(id, to))
    }),
    ("faults", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let found = nodes::as_field(vm, id, |held| {
            let wrong = faults::faults(held)?;
            Some((wrong, faults::told(held, wrong)))
        });
        let Some((wrong, words)) = found.flatten() else {
            return Ok(Value::Null);
        };
        let words = vm.text(&words);
        Ok(vm.list(Vec::from([Value::Num(f64::from(wrong)), words])))
    }),
    // A script finds a fault with a field itself, or takes that back.
    ("blame", 2, |vm, a| {
        let id = node_of(vm, a, 0);
        let why = string_arg(vm, a, 1)?;
        if let Some(n) = node_mut(vm, id) {
            n.rules = why;
        }
        nodes::touch(vm, id);
        Ok(Value::Undef)
    }),
    // The one who reads the page is told something about a field.
    ("tell", 2, |vm, a| {
        let id = node_of(vm, a, 0);
        let words = string_arg(vm, a, 1)?;
        wish(vm, Wish::Tell(id, words))
    }),
    ("ticked", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        Ok(node(vm, id)
            .and_then(|n| n.on)
            .map_or(Value::Null, Value::Bool))
    }),
    ("setTicked", 2, |vm, a| {
        let id = node_of(vm, a, 0);
        let on = match vm.arg(a, 1) {
            Value::Null => None,
            v => Some(vm.truthy(&v)),
        };
        if let Some(n) = node_mut(vm, id) {
            n.on = on;
            page(vm).written.insert(id);
            nodes::touch(vm, id);
        }
        Ok(Value::Undef)
    }),
    ("send", 2, |vm, a| {
        let form = vm.arg(a, 0);
        let body = hook(vm, "pay", &[form.clone(), vm.arg(a, 1)])?;
        let body = vm.to_string(&body)?;
        let (action, method) = (vm.key("action"), vm.key("method"));
        let action = vm.get(&form, action)?;
        let action = vm.to_string(&action)?;
        let method = vm.get(&form, method)?;
        let post = vm.to_string(&method)? == "post";
        wish(vm, Wish::Send(action, post, body))
    }),
    ("go", 2, |vm, a| {
        let to = string_arg(vm, a, 0)?;
        let instead = vm.truthy(&vm.arg(a, 1));
        wish(vm, Wish::Go(to, instead))
    }),
    ("at", 1, |vm, a| {
        let to = string_arg(vm, a, 0)?;
        page(vm).address = to;
        Ok(Value::Undef)
    }),
    ("cookies", 0, |vm, _| {
        let p = page(vm);
        let said = p.keeper.as_ref().map(|k| k.cookies(p.now));
        Ok(said.map_or(Value::Null, |v| Value::Str(Text::from(v))))
    }),
    ("takeCookie", 1, |vm, a| {
        let said = string_arg(vm, a, 0)?;
        let p = page(vm);
        if let Some(keeper) = &p.keeper {
            keeper.take_cookie(&said, p.now);
        }
        Ok(Value::Bool(p.keeper.is_some()))
    }),
    ("stored", 1, |vm, a| {
        let lasts = vm.truthy(&vm.arg(a, 0));
        let all = page(vm).keeper.as_ref().map(|k| k.stored(lasts));
        let mut flat = Vec::new();
        for (key, value) in all.unwrap_or_default() {
            flat.push(vm.text(&key));
            flat.push(vm.text(&value));
        }
        Ok(vm.list(flat))
    }),
    ("store", 3, |vm, a| {
        let lasts = vm.truthy(&vm.arg(a, 0));
        let key = string_arg(vm, a, 1)?;
        let value = match vm.arg(a, 2) {
            Value::Null | Value::Undef => None,
            _ => Some(string_arg(vm, a, 2)?),
        };
        let keeper = page(vm).keeper.clone();
        let done = keeper.is_none_or(|k| k.store(lasts, &key, value.as_deref()));
        Ok(Value::Bool(done))
    }),
    ("ask", 5, |vm, a| {
        let (method, url) = (string_arg(vm, a, 0)?, string_arg(vm, a, 1)?);
        let flat = zelqa_js::items(vm, &vm.arg(a, 2))?;
        let mut words: Vec<String> = Vec::new();
        for v in &flat {
            words.push(vm.to_string(v)?);
        }
        let pairs = words.as_chunks::<2>().0.iter();
        let headers = pairs.map(|[name, value]| (name.clone(), value.clone()));
        let headers = headers.collect();
        let body = bytes_of(vm, &vm.arg(a, 3));
        let known = match string_arg(vm, a, 4)?.as_str() {
            "omit" => Known::Nowhere,
            "include" => Known::Site,
            _ => Known::Here,
        };
        ask(vm, method, url, (headers, known), body).map(|n| Value::Num(f64::from(n)))
    }),
    ("toBytes", 1, |vm, a| {
        let text = string_arg(vm, a, 0)?;
        bytes(vm, text.into_bytes())
    }),
    ("fromBytes", 1, |vm, a| {
        let all = bytes_of(vm, &vm.arg(a, 0));
        let text = match vm.arg(a, 1) {
            Value::Str(name) => {
                let of = encodings::named(&name.read()).unwrap_or(Encoding::Utf8);
                // What is no letter is not to be read at all, when the page wants that.
                let strict = vm.truthy(&vm.arg(a, 2)) && of == Encoding::Utf8;
                if strict && core::str::from_utf8(&all).is_err() {
                    return Ok(Value::Null);
                }
                encodings::read(&all, of)
            }
            _ => encodings::read(&all, Encoding::Utf8),
        };
        Ok(vm.text(&text))
    }),
    ("encodingOf", 1, |vm, a| {
        let name = string_arg(vm, a, 0)?;
        Ok(match encodings::first_name(&name) {
            Some(name) => vm.text(name),
            None => Value::Null,
        })
    }),
    ("digest", 2, |vm, a| {
        use sha2::Digest;
        let name = string_arg(vm, a, 0)?;
        let of = bytes_of(vm, &vm.arg(a, 1));
        let sum = match name.as_str() {
            "SHA-1" => sha1::Sha1::digest(&of).to_vec(),
            "SHA-256" => sha2::Sha256::digest(&of).to_vec(),
            "SHA-384" => sha2::Sha384::digest(&of).to_vec(),
            "SHA-512" => sha2::Sha512::digest(&of).to_vec(),
            _ => return Ok(Value::Null),
        };
        bytes(vm, sum)
    }),
    ("random", 1, |vm, a| {
        if let Value::Obj(id) = vm.arg(a, 0)
            && let Kind::Typed(t) = vm.heap.obj(id).kind
        {
            let mut all = Vec::with_capacity(t.len);
            while all.len() < t.len {
                let p = page(vm);
                // SplitMix64, begun from the clock and the system's own random numbers.
                p.random = p.random.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = p.random;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                all.extend((z ^ (z >> 31)).to_le_bytes());
            }
            if let Kind::Buffer(b) = &mut vm.heap.obj_mut(t.buffer).kind {
                b[t.from..t.from + t.len].copy_from_slice(&all[..t.len]);
            }
        }
        Ok(Value::Undef)
    }),
];

/// Asks for something on the web; the number the answer comes by.
pub fn ask(
    vm: &mut Vm,
    method: String,
    url: String,
    (headers, known): (Vec<(String, String)>, Known),
    body: Vec<u8>,
) -> Res<u32> {
    let p = page(vm);
    if p.asks.len() >= MOST_ASKS {
        return Err(Fault::Stop("script asked too much of the web"));
    }
    p.last_ask += 1;
    let number = p.last_ask;
    p.asks.push_back(Ask {
        number,
        method,
        url,
        headers,
        body,
        known,
    });
    Ok(number)
}

pub fn set_up(vm: &mut Vm, helper: Id) {
    for (name, length, run) in ALL.iter().chain(crate::draw::ALL) {
        vm.method(helper, name, *length, *run);
    }
}
