// SPDX-License-Identifier: Apache-2.0
//! Host tests for the layer compositor, damage tracking and vsync gate.

use super::*;
use crate::{Canvas, Color, Rect, mix, rgb};
use std::vec;
use std::vec::Vec;

fn canvas(buf: &mut [u32], w: u32, h: u32) -> Canvas<'_> {
    Canvas::new(buf, w, h).unwrap()
}

fn len(p: &[Rect]) -> usize {
    p.len()
}

#[test]
fn damage_tracker_clips_merges_and_falls_back() {
    let mut d = DamageTracker::new(100, 80);
    assert!(d.is_empty());
    assert_eq!(d.bounds(), None);
    d.mark(Rect::new(-10, -5, 20, 10));
    assert_eq!(d.rects(), &[Rect::new(0, 0, 10, 5)]);
    // Fully outside the surface is ignored.
    d.mark(Rect::new(100, 0, 5, 5));
    d.mark(Rect::new(0, 80, 5, 5));
    assert_eq!(d.len(), 1);
    // A rectangle with a gap stays separate.
    d.mark(Rect::new(12, 0, 4, 4));
    assert_eq!(d.len(), 2);
    // A rectangle bridging both merges everything into one union.
    d.mark(Rect::new(10, 0, 2, 4));
    assert_eq!(d.rects(), &[Rect::new(0, 0, 16, 5)]);
    assert_eq!(d.bounds(), Some(Rect::new(0, 0, 16, 5)));

    let mut many = DamageTracker::new(100, 100);
    for i in 0..(MAX_DAMAGE_RECTS - 1) {
        many.mark(Rect::new(i as i32 * 2, 0, 1, 1));
    }
    assert_eq!(many.len(), MAX_DAMAGE_RECTS - 1);
    many.mark(Rect::new(90, 90, 2, 2));
    assert_eq!(many.len(), MAX_DAMAGE_RECTS);
    many.mark(Rect::new(95, 90, 2, 2));
    assert!(many.len() <= MAX_DAMAGE_RECTS);
    assert_eq!(many.bounds(), Some(Rect::new(0, 0, 100, 100)));
    many.mark_all();
    assert_eq!(many.rects(), &[Rect::new(0, 0, 100, 100)]);
    many.mark(Rect::new(1, 1, 1, 1));
    assert_eq!(many.rects(), &[Rect::new(0, 0, 100, 100)]);
    many.clear();
    assert!(many.is_empty());

    let mut src = DamageTracker::new(50, 50);
    src.mark(Rect::new(1, 1, 4, 4));
    src.mark(Rect::new(20, 20, 5, 5));
    let mut dst = DamageTracker::new(50, 50);
    dst.mark(Rect::new(22, 22, 1, 1));
    src.drain_into(&mut dst);
    assert!(src.is_empty());
    assert_eq!(
        dst.rects(),
        &[Rect::new(1, 1, 4, 4), Rect::new(20, 20, 5, 5)]
    );
    assert_eq!(dst.bounds(), Some(Rect::new(1, 1, 24, 24)));
}

#[test]
fn layers_compose_in_order_with_clipping_and_opacity() {
    let (w, h) = (32u32, 32u32);
    let mut b = vec![0x0011_2233u32; (w * h) as usize];
    let mut c = canvas(&mut b, w, h);

    let bg = Color::rgb(10, 20, 30);
    let mut comp = Compositor::new(w as i32, h as i32).unwrap();
    assert_eq!(comp.background(), Some(Color::rgb(0, 0, 0)));
    comp.set_background(Some(bg));
    // Create layers directly and position them before adding.
    let mut back = Layer::new(8, 8).unwrap();
    back.fill(Color::rgb(0, 0, 200));
    back.set_position(2, 2);
    let mut front = Layer::new(4, 4).unwrap();
    front.fill(Color::rgb(0, 200, 0));
    front.set_opacity(128);
    front.set_position(4, 4);
    let i_back = comp.add_layer(back);
    let i_front = comp.add_layer(front);
    assert_eq!(comp.layers().len(), 2);
    assert_eq!(comp.layer(i_back).unwrap().position(), (2, 2));
    assert!(comp.composite(&mut c));
    // Front is drawn over back with 50 % opacity, rounded like `mix`.
    let expected = mix(rgb(Color::rgb(0, 0, 200)), rgb(Color::rgb(0, 200, 0)), 128);
    assert_eq!(c.get(5, 5), Some(expected));
    // Back shows where the front does not cover it (blue = 0x000000C8).
    assert_eq!(c.get(3, 3), Some(0x0000_00C8));
    // Background shows outside the layers.
    assert_eq!(c.get(1, 1), Some(rgb(bg)));
    assert_eq!(c.get(20, 20), Some(rgb(bg)));

    // Hiding the front restores the back pixel.
    assert!(comp.set_layer_visible(i_front, false));
    assert!(comp.composite(&mut c));
    assert_eq!(c.get(5, 5), Some(0x0000_00C8));

    // Fully transparent layers leave the background; 255 is opaque.
    assert!(comp.set_layer_visible(i_front, true));
    assert!(comp.set_layer_opacity(i_front, 0));
    assert!(comp.composite(&mut c));
    assert_eq!(c.get(5, 5), Some(0x0000_00C8));
    assert!(comp.set_layer_opacity(i_front, 255));
    assert!(comp.composite(&mut c));
    assert_eq!(c.get(5, 5), Some(0x0000_C800));

    // Removing the front restores the back; removing the back restores the background.
    let removed = comp.remove_layer(i_front).unwrap();
    assert_eq!(removed.width(), 4);
    assert!(comp.composite(&mut c));
    assert_eq!(c.get(5, 5), Some(0x0000_00C8));
    assert!(comp.remove_layer(0).is_some());
    assert!(comp.remove_layer(0).is_none());
    assert!(comp.composite(&mut c));
    assert_eq!(c.get(3, 3), Some(rgb(bg)));
}

#[test]
fn damage_repaints_only_marked_regions_and_restores_moved_layers() {
    let (w, h) = (32u32, 32u32);
    let sentinel = 0x0011_2233u32;
    let mut b = vec![sentinel; (w * h) as usize];
    let mut c = canvas(&mut b, w, h);

    let bg = 0u32;
    let mut comp = Compositor::new(w as i32, h as i32).unwrap();
    let mut layer = Layer::new(6, 6).unwrap();
    layer.fill(Color::rgb(240, 10, 20));
    layer.set_position(2, 2);
    comp.add_layer(layer);
    assert!(comp.composite(&mut c));
    assert_eq!(c.get(3, 3), Some(0x00F0_0A14));
    // The first composition only touched the layer rectangle: pixels far away
    // keep the sentinel.
    assert_eq!(c.get(20, 20), Some(sentinel));

    // Move the layer: old and new rectangles are damaged. The old position
    // must be restored to the background, not left with stale layer pixels.
    let mut b2 = vec![sentinel; (w * h) as usize];
    let mut c2 = canvas(&mut b2, w, h);
    let mut fresh = Compositor::new(w as i32, h as i32).unwrap();
    let mut l = Layer::new(6, 6).unwrap();
    l.fill(Color::rgb(240, 10, 20));
    l.set_position(2, 2);
    let i = fresh.add_layer(l);
    assert!(fresh.composite(&mut c2));
    assert!(fresh.move_layer(i, 8, 8));
    // Pending damage after the move is the union of old (2,2,6,6) and new (8,8,6,6).
    let pending: Vec<Rect> = fresh.pending().to_vec();
    assert_eq!(pending, vec![Rect::new(2, 2, 12, 12)]);
    assert!(fresh.composite(&mut c2));
    assert_eq!(c2.get(3, 3), Some(bg), "old position restored");
    assert_eq!(c2.get(10, 10), Some(0x00F0_0A14), "new position painted");
    assert_eq!(c2.get(20, 20), Some(sentinel), "outside damage untouched");

    // Editing a layer's pixels needs an explicit invalidation.
    fresh.layer_mut(i).unwrap().pixels_mut().fill(0x0000_00FF);
    assert!(fresh.invalidate_layer(i));
    assert!(fresh.composite(&mut c2));
    assert_eq!(c2.get(10, 10), Some(0x0000_00FF));
    assert!(!fresh.invalidate_layer(99));
    assert!(!fresh.move_layer(99, 0, 0));
    assert!(!fresh.set_layer_opacity(99, 1));
    assert!(!fresh.set_layer_visible(99, false));

    // Layer coordinates partly or completely outside the canvas are clipped.
    let mut off = Compositor::new(16, 16).unwrap();
    let mut l = Layer::new(8, 8).unwrap();
    l.fill(Color::rgb(255, 255, 255));
    l.set_position(-4, -4);
    off.add_layer(l);
    let mut b3 = vec![0x0000_0000u32; 16 * 16];
    let mut c3 = canvas(&mut b3, 16, 16);
    assert!(off.composite(&mut c3));
    assert_eq!(c3.get(0, 0), Some(0x00FF_FFFF));
    assert_eq!(c3.get(4, 4), Some(0));
    assert!(off.move_layer(0, 100, 100));
    assert!(off.composite(&mut c3));
    assert_eq!(c3.get(0, 0), Some(0));
}

#[test]
fn overlay_compositor_preserves_the_canvas() {
    let (w, h) = (16u32, 16u32);
    let scene = 0x00AA_BBCCu32;
    let mut b = vec![scene; (w * h) as usize];
    let mut c = canvas(&mut b, w, h);
    let mut comp = Compositor::overlay(w as i32, h as i32).unwrap();
    assert_eq!(comp.background(), None);
    let mut layer = Layer::new(6, 6).unwrap();
    layer.fill(Color::rgb(255, 0, 0));
    layer.set_opacity(128);
    layer.set_position(4, 4);
    comp.add_layer(layer);
    assert!(comp.composite(&mut c));
    let expected = mix(scene, 0x00FF_0000, 128);
    assert_eq!(c.get(5, 5), Some(expected));
    assert_eq!(c.get(0, 0), Some(scene));
    assert_eq!(c.get(15, 15), Some(scene));

    // Overlay mode assumes the caller repaints the base under moved, removed
    // or opacity-changed layers; a background colour makes it self-contained.
    assert!(comp.set_layer_opacity(0, 255));
    assert!(comp.composite(&mut c));
    assert_eq!(c.get(5, 5), Some(0x00FF_0000));

    // Switching to a background colour repaints the whole surface.
    comp.set_background(Some(Color::rgb(1, 2, 3)));
    comp.set_layer_opacity(0, 128);
    assert!(comp.composite(&mut c));
    assert_eq!(c.get(0, 0), Some(0x0001_0203));
    assert_eq!(c.get(5, 5), Some(mix(0x0001_0203, 0x00FF_0000, 128)));
}

#[test]
fn vsync_present_coalesces_early_frames_and_reports_late_ones() {
    let (w, h) = (16u32, 16u32);
    let mut b = vec![0u32; (w * h) as usize];
    let mut c = canvas(&mut b, w, h);
    let mut comp = Compositor::new(w as i32, h as i32).unwrap();
    let mut layer = Layer::new(4, 4).unwrap();
    layer.fill(Color::rgb(255, 255, 255));
    let idx = comp.add_layer(layer);

    let mut flushes: Vec<Vec<Rect>> = Vec::new();
    assert!(!comp.present(0, |r| flushes.push(r.to_vec())));
    assert!(comp.composite(&mut c));
    assert_eq!(len(comp.ready()), 1);
    assert_eq!(comp.vsync().stats().presented, 0);

    // First frame at t = 0 is due immediately.
    assert!(comp.present(0, |r| flushes.push(r.to_vec())));
    assert_eq!(flushes, vec![vec![Rect::new(0, 0, 4, 4)]]);
    assert!(comp.ready().is_empty());
    assert_eq!(comp.frames(), 1);
    let s = comp.vsync().stats();
    assert_eq!(s.interval_us, FRAME_INTERVAL_US);
    assert_eq!((s.presented, s.coalesced, s.late), (1, 0, 0));
    assert_eq!(s.next_deadline_us, FRAME_INTERVAL_US);

    // A frame drawn before the next deadline is held, not lost.
    assert!(comp.set_layer_opacity(idx, 128));
    assert!(comp.composite(&mut c));
    assert!(!comp.present(5_000, |r| flushes.push(r.to_vec())));
    assert_eq!(flushes.len(), 1);
    assert_eq!(len(comp.ready()), 1);
    // Another draw before the deadline coalesces into the same queued frame.
    assert!(comp.set_layer_opacity(idx, 64));
    assert!(comp.composite(&mut c));
    assert!(!comp.present(10_000, |r| flushes.push(r.to_vec())));
    assert_eq!(comp.vsync().stats().coalesced, 2);

    // At the deadline the queued frame is presented once.
    assert!(comp.present(FRAME_INTERVAL_US, |r| flushes.push(r.to_vec())));
    assert_eq!(flushes.len(), 2);
    assert_eq!(flushes[1], vec![Rect::new(0, 0, 4, 4)]);
    let s = comp.vsync().stats();
    assert_eq!((s.presented, s.coalesced, s.late), (2, 2, 0));
    assert_eq!(s.next_deadline_us, 2 * FRAME_INTERVAL_US);

    // Missing a deadline by more than one interval is counted as late.
    assert!(comp.set_layer_opacity(idx, 200));
    assert!(comp.composite(&mut c));
    assert!(comp.present(60_000, |r| flushes.push(r.to_vec())));
    assert_eq!(comp.vsync().stats().late, 1);

    // A forced presentation ignores the deadline and realigns the schedule.
    assert!(comp.set_layer_opacity(idx, 255));
    assert!(comp.composite(&mut c));
    let now = 61_000u64;
    assert!(!comp.present(now, |r| flushes.push(r.to_vec())));
    assert!(comp.present_now(now, |r| flushes.push(r.to_vec())));
    assert_eq!(flushes.len(), 4);
    assert_eq!(comp.frames(), 4);
    assert_eq!(
        comp.vsync().stats().next_deadline_us,
        now + FRAME_INTERVAL_US
    );
    assert!(comp.ready().is_empty());
    // A forced present with nothing ready does nothing.
    assert!(!comp.present_now(now + 1, |r| flushes.push(r.to_vec())));
    assert_eq!(flushes.len(), 4);
}

#[test]
fn compositor_validates_sizes_and_counts_compositions() {
    assert!(Compositor::new(0, 10).is_none());
    assert!(Compositor::new(10, -1).is_none());
    assert!(Layer::new(0, 4).is_none());
    assert!(Layer::new(4, 0).is_none());
    assert_eq!(Vsync::new(0).stats().interval_us, 1);
    assert!(Vsync::new(FRAME_INTERVAL_US).due(0));

    let mut b = vec![0u32; 16];
    let mut c = canvas(&mut b, 4, 4);
    let mut comp = Compositor::new(4, 4).unwrap();
    assert!(!comp.composite(&mut c));
    assert_eq!(comp.composite_count(), 0);
    comp.mark_damage(Rect::new(1, 1, 2, 2));
    assert!(comp.composite(&mut c));
    assert_eq!(comp.composite_count(), 1);
    assert!(!comp.composite(&mut c));
    assert_eq!(comp.composite_count(), 1);
    assert_eq!(comp.frames(), 0);
    // A full-screen damage mark through `set_background` repaints one rect.
    comp.set_background(None);
    assert_eq!(comp.pending(), &[Rect::new(0, 0, 4, 4)]);
    assert_eq!(comp.ready(), &[Rect::new(1, 1, 2, 2)]);
}
