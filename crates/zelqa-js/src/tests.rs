#[test]
fn dump() {
    let src = "(() => { let s = 0; for (let i = 0; i < 1e6; i++) s += i & 3; return s; })()";
    let mut names = crate::names::Names::default();
    let f = crate::parse::parse(src, &mut names, false).unwrap();
    let script = alloc::rc::Rc::new(crate::code::Script{text:src.into(),url:crate::Text::from("x")});
    let c = crate::compile::compile(&f,&mut names,script,&mut 0).unwrap();
    println!("op {} value {}", size_of::<crate::code::Op>(), size_of::<crate::Value>());
    for f in &c.funcs { println!("{:?}", f.ops); }
}
