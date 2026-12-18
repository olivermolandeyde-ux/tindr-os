// SPDX-License-Identifier: Apache-2.0
//! Host tests for layout, state, keyboard navigation, accessibility, spring
//! animation, rendering and fuzzed input sequences.

use super::*;

fn demo_parts(theme: Theme) -> (View, State) {
    (demo_view(), demo_state(theme))
}

fn node(nodes: &[A11yNode], id: Id) -> &A11yNode {
    nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("no a11y node {id}"))
}

#[test]
fn themes_and_preferences_are_distinct() {
    assert_eq!(Theme::Dark.appearance(), Appearance::Dark);
    assert_eq!(Theme::Light.appearance(), Appearance::Light);
    assert_ne!(
        Theme::Dark.appearance().palette().background,
        Theme::Light.appearance().palette().background
    );
    assert_eq!(Theme::Dark.toggled(), Theme::Light);
    assert_eq!(Theme::Light.toggled(), Theme::Dark);
    let mut s = State::new(Theme::Light);
    s.toggle_theme();
    assert_eq!(s.theme, Theme::Dark);
    assert_eq!(s.time_ms, 0);
}

#[test]
fn layout_stacks_children_inside_padding_and_gaps() {
    let view = View::new(1, Kind::Column)
        .pad(10)
        .gap(6)
        .child(View::new(2, Kind::Button("En")))
        .child(View::new(3, Kind::Button("To")));
    let state = State::new(Theme::Dark);
    let scale = Scale::new(1).unwrap();
    let lay = layout(&view, &state, (100, 50), 400, 300, scale);
    let a = lay.boxes.iter().find(|b| b.id == 2).unwrap();
    let b = lay.boxes.iter().find(|b| b.id == 3).unwrap();
    assert_eq!(a.rect.x, 110);
    assert_eq!(a.rect.y, 60);
    assert_eq!(a.rect.h, 36);
    assert_eq!(b.rect.x, 110);
    assert_eq!(b.rect.y, 60 + a.rect.h + 6);
    assert!(lay.width >= 2 * 10 + a.rect.w);
    assert!(lay.height >= 2 * 10 + a.rect.h + 6 + b.rect.h);
    // A fixed width wins over the intrinsic width.
    let fixed = View::new(1, Kind::Column).width(200).pad(4);
    let lay = layout(&fixed, &state, (0, 0), 400, 300, scale);
    assert_eq!(lay.width, 200);
    assert_eq!(lay.height, 8);
}

#[test]
fn row_grow_shares_remaining_width() {
    let view = View::new(1, Kind::Row)
        .pad(8)
        .gap(8)
        .child(View::new(2, Kind::Button("A")))
        .child(View::new(3, Kind::TextField { placeholder: "x" }).grow())
        .child(View::new(4, Kind::Button("B")));
    let mut state = State::new(Theme::Light);
    state.set_bool(5, true);
    let scale = Scale::new(2).unwrap();
    let lay = layout(&view, &state, (0, 0), 800, 400, scale);
    let field = lay.boxes.iter().find(|b| b.id == 3).unwrap();
    let a = lay.boxes.iter().find(|b| b.id == 2).unwrap();
    let b = lay.boxes.iter().find(|b| b.id == 4).unwrap();
    assert_eq!(a.rect.x, 16);
    assert_eq!(field.rect.x, 16 + a.rect.w + 16);
    assert_eq!(b.rect.x, field.rect.x + field.rect.w + 16);
    assert_eq!(field.rect.w, 800 - 32 - 32 - a.rect.w - b.rect.w);
    assert_eq!(field.rect.h, 72);
    assert!(lay.boxes.iter().all(|bx| bx.rect.w >= 0 && bx.rect.h >= 0));
}

#[test]
fn accessibility_tree_covers_every_role_and_state() {
    let (view, state) = demo_parts(Theme::Dark);
    let nodes = a11y(&view, &state);
    let ids: Vec<Id> = nodes.iter().map(|n| n.id).collect();
    assert!(ids.windows(2).all(|w| w[0] != w[1]));
    assert_eq!(node(&nodes, 1).role, Role::Card);
    assert_eq!(node(&nodes, 2).role, Role::Label);
    assert_eq!(node(&nodes, 2).name, "Komponenter");
    assert_eq!(node(&nodes, 4).role, Role::Button);
    assert_eq!(node(&nodes, 4).actions, ["press"]);
    assert!(node(&nodes, 4).focused);
    assert!(!node(&nodes, 6).focused);
    assert_eq!(node(&nodes, 6).role, Role::TextField);
    assert_eq!(node(&nodes, 6).value, "Zelqa");
    assert_eq!(node(&nodes, 8).role, Role::Checkbox);
    assert_eq!(node(&nodes, 8).checked, Some(true));
    assert_eq!(node(&nodes, 9).role, Role::Switch);
    assert_eq!(node(&nodes, 9).checked, Some(true));
    assert_eq!(node(&nodes, 12).role, Role::Radio);
    assert_eq!(node(&nodes, 12).checked, Some(true));
    assert_eq!(node(&nodes, 13).role, Role::Slider);
    assert_eq!(node(&nodes, 13).value, "72 / 100");
    assert_eq!(node(&nodes, 15).role, Role::Tabs);
    assert_eq!(node(&nodes, 15).value, "Filer");
    assert!(node(&nodes, 15).selected);
    assert_eq!(node(&nodes, 16).role, Role::List);
    assert_eq!(node(&nodes, 16).value, "Fjell");
    assert_eq!(node(&nodes, 14).role, Role::Divider);
    assert!(node(&nodes, 3).role == Role::Group && node(&nodes, 10).role == Role::Group);

    let light = a11y(&view, &demo_state(Theme::Light));
    assert!(!node(&light, 4).focused);
    assert!(node(&light, 6).focused);
    assert_eq!(node(&light, 8).checked, Some(false));
    assert_eq!(node(&light, 13).value, "35 / 100");

    let dump = a11y_dump();
    assert_eq!(dump.len(), nodes.len() * 2);
    assert!(dump.iter().any(|l| l.starts_with("dark id=4 role=button")));
    assert!(
        dump.iter()
            .any(|l| l.starts_with("light id=6 role=textfield"))
    );
    assert!(dump.iter().all(|l| l.contains("actions=")));
}

#[test]
fn keyboard_navigation_changes_focus_values_and_activation() {
    let (view, mut state) = demo_parts(Theme::Dark);
    // Tab moves to the next enabled control and wraps; Backtab reverses.
    assert_eq!(state.focused, Some(4));
    assert!(state.handle(&view, Key::Tab));
    assert_eq!(state.focused, Some(5));
    assert!(state.handle(&view, Key::Backtab));
    assert_eq!(state.focused, Some(4));
    assert!(state.handle(&view, Key::Backtab));
    assert_eq!(state.focused, Some(16));
    assert!(state.handle(&view, Key::Tab));
    assert_eq!(state.focused, Some(4));

    // Button activation.
    assert!(state.handle(&view, Key::Enter));
    assert_eq!(state.activated, Some(4));
    state.focused = Some(5);
    assert!(state.handle(&view, Key::Space));
    assert_eq!(state.activated, Some(5));

    // Checkbox and switch toggle.
    state.focused = Some(8);
    assert!(state.handle(&view, Key::Space));
    assert!(!state.bool_value(8));
    state.focused = Some(9);
    assert!(state.handle(&view, Key::Space));
    assert!(!state.bool_value(9));
    assert!(state.handle(&view, Key::Space));
    assert!(state.bool_value(9));

    // Radio group keeps exactly one choice.
    state.focused = Some(11);
    assert!(state.handle(&view, Key::Enter));
    assert!(state.bool_value(11));
    assert!(!state.bool_value(12));

    // Slider arrows step by 5 and clamp at the ends.
    state.focused = Some(13);
    assert_eq!(state.int_value(13, 0), 72);
    assert!(state.handle(&view, Key::Right));
    assert_eq!(state.int_value(13, 0), 77);
    for _ in 0..20 {
        let _ = state.handle(&view, Key::Right);
    }
    assert_eq!(state.int_value(13, 0), 100);
    assert!(!state.handle(&view, Key::Right));
    for _ in 0..30 {
        let _ = state.handle(&view, Key::Left);
    }
    assert_eq!(state.int_value(13, 0), 0);

    // Tabs and list.
    state.focused = Some(15);
    assert!(state.handle(&view, Key::Left));
    assert_eq!(state.choice_value(15), 0);
    assert!(state.handle(&view, Key::Right));
    assert_eq!(state.choice_value(15), 1);
    state.focused = Some(16);
    assert!(state.handle(&view, Key::Up));
    assert_eq!(state.choice_value(16), 0);
    assert!(state.handle(&view, Key::Down));
    assert_eq!(state.choice_value(16), 1);
    assert!(state.handle(&view, Key::Enter));
    assert_eq!(state.activated, Some(16));

    // Text field typing and backspace.
    let mut s = State::new(Theme::Light);
    s.focused = Some(6);
    for c in "Zelqa æøå".chars() {
        assert!(s.handle(&view, Key::Char(c)));
    }
    assert_eq!(s.text_value(6), "Zelqa æøå");
    assert!(s.handle(&view, Key::Backspace));
    assert_eq!(s.text_value(6), "Zelqa æø");
    assert!(s.handle(&view, Key::Escape));
    assert_eq!(s.focused, None);
    assert_eq!(s.focus_progress(), 0);
    // No focus -> plain keys do nothing; Tab finds the first control again.
    assert!(!s.handle(&view, Key::Char('x')));
    assert!(s.handle(&view, Key::Tab));
    assert_eq!(s.focused, Some(4));
}

#[test]
fn disabled_controls_are_skipped_and_ignore_activation() {
    let view = View::new(1, Kind::Column)
        .child(View::new(2, Kind::Checkbox("A")))
        .child(View::new(3, Kind::Button("B")).disabled())
        .child(View::new(4, Kind::Button("C")));
    let mut s = State::new(Theme::Dark);
    let nodes = a11y(&view, &s);
    assert!(node(&nodes, 3).disabled);
    assert!(s.handle(&view, Key::Tab));
    assert_eq!(s.focused, Some(2));
    assert!(s.handle(&view, Key::Space));
    assert!(s.bool_value(2));
    assert!(s.handle(&view, Key::Tab));
    assert_eq!(s.focused, Some(4));
    assert!(s.handle(&view, Key::Tab));
    assert_eq!(s.focused, Some(2));
    s.focused = Some(3);
    assert!(!s.handle(&view, Key::Enter));
    assert_eq!(s.activated, None);
    // An empty view never panics.
    let empty = View::new(1, Kind::Column);
    assert!(!s.handle(&empty, Key::Tab));
    assert!(!s.handle(&empty, Key::Space));
}

#[test]
fn springs_animate_switch_slider_and_focus_deterministically() {
    let view = View::new(1, Kind::Column)
        .child(View::new(2, Kind::Switch("S")))
        .child(View::new(
            3,
            Kind::Slider {
                label: "V",
                min: 0,
                max: 100,
            },
        ));
    let mut a = State::new(Theme::Dark);
    a.focused = Some(2);
    assert_eq!(a.anim_progress(2), None);
    assert!(a.handle(&view, Key::Space));
    assert_eq!(a.anim_progress(2), Some(0));
    let mut seen = Vec::new();
    for _ in 0..500 {
        a.step_ms(5);
        seen.push(a.anim_progress(2).unwrap());
    }
    assert!(
        seen.windows(2).all(|w| w[0] <= w[1]),
        "switch reversed: {seen:?}"
    );
    assert!(seen.iter().any(|&p| p > 0 && p < 1000));
    assert!(seen.len() >= 2 && seen[seen.len() - 1] > seen[0]);
    assert!(seen.contains(&1000));
    // A separate identical run produces the same curve.
    let mut b = State::new(Theme::Dark);
    b.focused = Some(2);
    let _ = b.handle(&view, Key::Space);
    let mut seen_b = Vec::new();
    for _ in 0..500 {
        b.step_ms(5);
        seen_b.push(b.anim_progress(2).unwrap());
    }
    assert_eq!(seen, seen_b);
    assert_eq!(a.time_ms, 2500);
    // Focus ring spring restarts at 0 when focus moves and settles at 1000.
    let before = a.focus_progress();
    assert!(a.handle(&view, Key::Tab));
    assert_eq!(a.focused, Some(3));
    assert_eq!(a.focus_progress(), 0);
    assert!(a.focus_progress() <= before);
    a.step_ms(1000);
    assert_eq!(a.focus_progress(), 1000);
    // Slider spring.
    assert!(a.handle(&view, Key::Right));
    let p0 = a.anim_progress(3).unwrap_or(0);
    let v0 = a.int_value(3, 50);
    assert_eq!(v0, 55);
    a.step_ms(1000);
    let p1 = a.anim_progress(3).unwrap();
    assert!(p1 >= p0 && p1 > 0);
    assert_eq!(p1, 550);
}

#[test]
fn rendering_is_deterministic_light_and_dark_and_hidpi() {
    let (w, h) = (1024, 768);
    let mut a = std::vec![0u32; w * h];
    let mut b = std::vec![0u32; w * h];
    {
        let mut ca = Canvas::new(&mut a, w as u32, h as u32).unwrap();
        ui_scene(&mut ca);
    }
    {
        let mut cb = Canvas::new(&mut b, w as u32, h as u32).unwrap();
        ui_scene(&mut cb);
    }
    assert_eq!(a, b);
    assert!(a.iter().any(|&p| p != a[0]), "scene is blank");
    assert!(a.iter().filter(|&&p| p != a[0]).count() > 1000);
    // Both panels draw: the dark left half and light right half differ.
    let left = &a[200 * w..200 * w + 400];
    let right = &a[200 * w + 600..200 * w + 1000];
    assert_ne!(left, right);
    assert!(left.iter().any(|&p| p != left[0]));
    assert!(right.iter().any(|&p| p != right[0]));

    // A 2x render of a 468-logical-pixel panel fits in its 936x1000 canvas.
    let mut hi = std::vec![0u32; 936 * 1000];
    let mut ch = Canvas::new(&mut hi, 936, 1000).unwrap();
    let mut view = demo_view();
    view.width = Some(468);
    let state = demo_state(Theme::Light);
    render(
        &view,
        &state,
        &mut ch,
        (0, 0),
        936,
        1000,
        Scale::new(2).unwrap(),
    );
    assert!(hi.iter().any(|&p| p != 0));
    let lay = layout(&view, &state, (0, 0), 936, 1000, Scale::new(2).unwrap());
    assert!(lay.boxes.iter().all(|bx| {
        bx.rect.x >= 0
            && bx.rect.y >= 0
            && bx.rect.x + bx.rect.w <= 936
            && bx.rect.y + bx.rect.h <= 1000
    }));
}

#[test]
fn pointer_clicks_focus_and_activate_controls() {
    let view = demo_view();
    let mut state = demo_state(Theme::Dark);
    let lay = layout(&view, &state, (0, 0), 468, 800, Scale::new(1).unwrap());
    let box_of = |id: Id| lay.boxes.iter().find(|b| b.id == id).unwrap().rect;
    let cb = box_of(8);
    assert!(state.click(&view, &lay, cb.x + 5, cb.y + cb.h / 2));
    assert_eq!(state.focused, Some(8));
    assert!(!state.bool_value(8));
    let sw = box_of(9);
    assert!(state.click(&view, &lay, sw.x + 5, sw.y + sw.h / 2));
    assert_eq!(state.focused, Some(9));
    assert!(!state.bool_value(9));
    let btn = box_of(4);
    assert!(state.click(&view, &lay, btn.x + btn.w / 2, btn.y + btn.h / 2));
    assert_eq!(state.focused, Some(4));
    assert_eq!(state.activated, Some(4));
    let sl = box_of(13);
    let old = state.int_value(13, 0);
    assert!(state.click(&view, &lay, sl.x + sl.w * 3 / 4, sl.y + sl.h / 2));
    assert_eq!(state.focused, Some(13));
    assert!(state.int_value(13, 0) > old);
    // Clicks outside any control are ignored.
    assert!(!state.click(&view, &lay, -5, -5));
    assert!(!state.click(&view, &lay, 10_000, 10_000));
    let mut small = State::new(Theme::Dark);
    let v = View::new(1, Kind::Column).child(View::new(2, Kind::Button("A")).disabled());
    let l = layout(&v, &small, (0, 0), 300, 100, Scale::new(1).unwrap());
    assert!(!small.click(&v, &l, 20, 20));
    assert_eq!(small.focused, None);
}

#[test]
fn synthetic_demo_key_sequence_changes_accessibility_state() {
    let before = a11y_dump();
    let after = key_dump();
    assert_eq!(before.len(), after.len());
    assert_eq!(after.len(), 34);
    assert!(after.iter().all(|l| l.starts_with("key ")));
    assert_ne!(before, after);
    assert!(
        after
            .iter()
            .any(|l| l.starts_with("key dark id=8 role=checkbox") && l.contains("checked=false"))
    );
    assert!(
        after
            .iter()
            .any(|l| l.starts_with("key light id=9 role=switch") && l.contains("checked=true"))
    );
    assert!(
        after.iter().any(|l| {
            l.starts_with("key light id=15 role=tabs") && l.contains("value=\"Filer\"")
        })
    );
    assert!(
        after.iter().any(|l| {
            l.starts_with("key light id=16 role=list") && l.contains("value=\"Fjell\"")
        })
    );
    assert!(after.iter().any(
        |l| l.starts_with("key dark id=15 role=tabs") && l.contains("value=\"Innstillinger\"")
    ));
    assert!(
        after
            .iter()
            .any(|l| l.starts_with("key dark id=16 role=list") && l.contains("value=\"Skog\""))
    );
    assert!(
        after
            .iter()
            .any(|l| l.starts_with("key dark id=4 role=button") && l.contains("focused=true"))
    );
    assert_eq!(after, key_dump());
}

#[test]
fn fuzzed_key_and_pointer_sequences_never_panic_and_keep_invariants() {
    let view = demo_view();
    let mut state = demo_state(Theme::Dark);
    let lay = layout(&view, &state, (0, 0), 1280, 800, Scale::new(1).unwrap());
    let mut seed = 0x1234_5678u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let keys = [
        Key::Tab,
        Key::Backtab,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Enter,
        Key::Space,
        Key::Escape,
        Key::Char('å'),
        Key::Char('a'),
        Key::Backspace,
    ];
    for _ in 0..5000 {
        if rnd() % 7 == 0 {
            state.step_ms(rnd() % 40);
        }
        if rnd() % 11 == 0 {
            state.toggle_theme();
        }
        if rnd() % 5 == 0 {
            let x = (rnd() % 1300) as i32 - 20;
            let y = (rnd() % 900) as i32 - 20;
            let _ = state.click(&view, &lay, x, y);
        }
        let key = keys[(rnd() as usize) % keys.len()];
        let _ = state.handle(&view, key);
        let focus_ok = state.focused.is_none_or(|id| view_is_focusable(&view, id));
        assert!(
            focus_ok,
            "focus left the focusable set: {:?}",
            state.focused
        );
        let slider = state.int_value(13, 50);
        assert!((0..=100).contains(&slider), "slider out of range: {slider}");
        assert!(state.choice_value(15) < 3);
        assert!(state.choice_value(16) < 3);
        assert!(state.text_value(6).len() <= 64);
        let nodes = a11y(&view, &state);
        assert_eq!(nodes.len(), 17);
        let focused_nodes = nodes.iter().filter(|n| n.focused).count();
        assert!(focused_nodes <= 1);
    }
    let _ = std::format!("{:?}", state.focused);
}

fn view_is_focusable(view: &View, id: Id) -> bool {
    find(view, id).is_some_and(|v| v.is_focusable() && !v.disabled)
}

fn assert_box_inside(b: &LayoutBox, bounds: Rect) {
    let right = i64::from(b.rect.x) + i64::from(b.rect.w);
    let bottom = i64::from(b.rect.y) + i64::from(b.rect.h);
    let b_right = i64::from(bounds.x) + i64::from(bounds.w);
    let b_bottom = i64::from(bounds.y) + i64::from(bounds.h);
    assert!(b.rect.w >= 0 && b.rect.h >= 0, "negative box {b:?}");
    assert!(
        b.rect.x >= bounds.x && b.rect.y >= bounds.y && right <= b_right && bottom <= b_bottom,
        "box {b:?} outside bounds {bounds:?}"
    );
}

fn verify_tree(view: &View, boxes: &[LayoutBox], index: &mut usize, parent_inner: Rect, k: i32) {
    let b = boxes[*index];
    *index += 1;
    assert_box_inside(&b, parent_inner);
    let container = matches!(view.kind, Kind::Column | Kind::Row | Kind::Card);
    if !container {
        return;
    }
    let pad = px(view.pad, k);
    let inner = Rect::new(
        b.rect.x + pad,
        b.rect.y + pad,
        (b.rect.w - 2 * pad).max(0),
        (b.rect.h - 2 * pad).max(0),
    );
    let mut direct = Vec::with_capacity(view.children.len());
    for child in &view.children {
        let child_index = *index;
        verify_tree(child, boxes, index, inner, k);
        direct.push(boxes[child_index].rect);
    }
    // Direct siblings with positive area must not overlap each other.
    for i in 0..direct.len() {
        for j in i + 1..direct.len() {
            let a = direct[i];
            let b = direct[j];
            let overlap_w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
            let overlap_h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
            assert!(
                overlap_w <= 0 || overlap_h <= 0,
                "siblings overlap in {:?}: {a:?} and {b:?}",
                view.kind
            );
        }
    }
}

fn check_layout(view: &View, state: &State, max_w: i32, max_h: i32, scale: Scale) -> Layout {
    let lay = layout(view, state, (13, 17), max_w, max_h, scale);
    assert_eq!(lay.width, lay.boxes[0].rect.w);
    assert_eq!(lay.height, lay.boxes[0].rect.h);
    let bounds = Rect::new(13, 17, max_w.max(0), max_h.max(0));
    let mut index = 0;
    verify_tree(view, &lay.boxes, &mut index, bounds, scale.factor() as i32);
    assert_eq!(index, lay.boxes.len(), "box count matches tree");
    lay
}

#[test]
fn tight_constraints_clamp_column_and_row_children_to_parent() {
    let state = State::new(Theme::Dark);
    let scale = Scale::new(1).unwrap();
    // Three 36-px buttons with padding and gaps need more than 100 px height.
    let column = View::new(1, Kind::Column)
        .pad(8)
        .gap(4)
        .child(View::new(2, Kind::Button("En")))
        .child(View::new(3, Kind::Button("To")))
        .child(View::new(4, Kind::Button("Tre")));
    let lay = check_layout(&column, &state, 120, 100, scale);
    assert!(lay.height <= 100);
    let third = lay.boxes.iter().find(|b| b.id == 4).unwrap();
    assert!(third.rect.h < 36, "third child must be shrunk: {:?}", third);
    let first = lay.boxes.iter().find(|b| b.id == 2).unwrap();
    let second = lay.boxes.iter().find(|b| b.id == 3).unwrap();
    assert_eq!(first.rect.h, 36);
    assert_eq!(second.rect.h, 36);
    assert!(first.rect.y + first.rect.h <= second.rect.y);
    assert!(second.rect.y + second.rect.h <= third.rect.y);

    // Fixed widths that exceed the row must shrink; grow children get no space
    // when nothing is left, and heights clamp to the available inner height.
    let row = View::new(1, Kind::Row)
        .pad(4)
        .gap(4)
        .align(Align::End)
        .child(View::new(2, Kind::Button("A")).width(80).height(90))
        .child(View::new(3, Kind::Button("B")).grow())
        .child(View::new(4, Kind::Button("C")).width(80));
    let lay = check_layout(&row, &state, 120, 60, scale);
    assert!(lay.width <= 120 && lay.height <= 60);
    let nodes: Vec<LayoutBox> = lay.boxes.iter().filter(|b| b.id != 1).copied().collect();
    let used: i32 = nodes.iter().map(|b| b.rect.w).sum();
    assert!(
        used <= 120 - 8 - 2 * 4,
        "children fit inside inner width: {used}"
    );
    assert!(nodes.iter().all(|b| b.rect.h <= 52));
    let a = nodes[0].rect;
    let b = nodes[1].rect;
    let c = nodes[2].rect;
    assert!(a.x + a.w <= b.x && b.x + b.w <= c.x);

    // Tiny constraints and zero-width parents must not panic or leak boxes.
    let nested = View::new(1, Kind::Card).pad(9).gap(7).child(
        View::new(2, Kind::Column)
            .pad(8)
            .gap(6)
            .child(View::new(3, Kind::Button("Lang tekst")).width(90))
            .child(View::new(4, Kind::Row).child(View::new(5, Kind::Switch("S")))),
    );
    for &(mw, mh) in &[(0, 0), (1, 1), (3, 5), (17, 11), (40, 30)] {
        check_layout(&nested, &state, mw, mh, scale);
        check_layout(&nested, &state, mw, mh, Scale::new(2).unwrap());
    }
}

#[test]
fn fuzzed_constraint_trees_stay_within_bounds_and_do_not_overlap() {
    const LABELS: [&str; 3] = ["A", "hei", "blåbær"];
    const TABS: [&str; 3] = ["En", "To", "Tre"];
    fn make_view(seed: &mut u32, depth: u32, next_id: &mut Id) -> View {
        let mut rnd = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            *seed
        };
        let id = *next_id;
        *next_id += 1;
        let n = (rnd() as usize) % 12;
        let kind = match n {
            0 => Kind::Column,
            1 => Kind::Row,
            2 | 3 => Kind::Card,
            4 => Kind::Label(LABELS[(rnd() as usize) % LABELS.len()]),
            5 => Kind::Button(LABELS[(rnd() as usize) % LABELS.len()]),
            6 => Kind::TextField { placeholder: "x" },
            7 => Kind::Checkbox(LABELS[(rnd() as usize) % LABELS.len()]),
            8 => Kind::Radio {
                label: LABELS[(rnd() as usize) % LABELS.len()],
                group: 1,
            },
            9 => Kind::Switch(LABELS[(rnd() as usize) % LABELS.len()]),
            10 => Kind::Slider {
                label: "V",
                min: 0,
                max: 100,
            },
            _ => Kind::List(&TABS),
        };
        let mut v = View::new(id, kind);
        v.pad = (rnd() % 9) as u16;
        v.gap = (rnd() % 7) as u16;
        v.align = match rnd() % 3 {
            0 => Align::Start,
            1 => Align::Center,
            _ => Align::End,
        };
        if rnd() % 3 == 0 {
            v.width = Some((rnd() % 140) as u16);
        }
        if rnd() % 3 == 0 {
            v.height = Some((rnd() % 100) as u16);
        }
        v.grow = rnd() % 4 == 0;
        if depth > 0 && matches!(v.kind, Kind::Column | Kind::Row | Kind::Card) {
            let count = (rnd() % 4) as usize;
            for _ in 0..count {
                let child = make_view(seed, depth - 1, next_id);
                v.children.push(child);
            }
        }
        v
    }

    let state = State::new(Theme::Dark);
    let mut seed = 0xa5a5_1234u32;
    for case in 0..250 {
        let mut next_id = 1;
        let view = make_view(&mut seed, 3, &mut next_id);
        let max_w = ((seed ^ case) % 420) as i32;
        let max_h = ((seed.wrapping_mul(7) ^ case) % 320) as i32;
        let scale = if case % 2 == 0 {
            Scale::new(1).unwrap()
        } else {
            Scale::new(2).unwrap()
        };
        let lay = check_layout(&view, &state, max_w, max_h, scale);
        assert!(lay.width <= max_w && lay.height <= max_h);
    }
}
