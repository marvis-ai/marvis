//! Pure layout math for the bar window (pill ⇄ card) — no Tauri calls,
//! all logical pixels. Unit-tested exhaustively.

use super::{Dir, Rect};

/// Vertical gap between the bar's (or expanded card's) bottom edge and
/// the alert toast.
pub const PANEL_PAD: f64 = 8.0;
/// Margin kept between the bar and a work-area edge on `snap_edge`.
pub const EDGE_MARGIN: f64 = 12.0;

/// Expanded-card width (spec §Window model: chat/listen are 600 wide).
pub const EXPANDED_W: f64 = 600.0;
/// Minimum chat content height (spec: 40 → window ≥ pill + 40).
pub const MIN_CHAT_H: f64 = 40.0;
/// The unified card band as fractions of the work area's height —
/// every section (chat | listen | history) opens at the floor and
/// never grows past the cap; its body scrolls instead.
pub const CARD_MIN_FRACTION: f64 = 0.30;
pub const CARD_MAX_FRACTION: f64 = 0.60;

/// Which side the expanded card grows toward — the larger free side of
/// the bar's work area (top-docked grows down, bottom-docked grows up;
/// a tie goes down).
pub fn expand_dir_for(bar: Rect, work: Rect) -> Dir {
    if bar.y - work.y > work.bottom() - bar.bottom() {
        Dir::Up
    } else {
        Dir::Down
    }
}

/// Whether the pill can bloom from its center — the user's preferred
/// expansion when space allows. Centered growth needs half the opening
/// card (the 30% floor) free on BOTH sides of the pill's center; a pill
/// near an edge fails and falls back to one-directional anchored growth.
pub fn expand_centered_ok(bar: Rect, work: Rect) -> bool {
    let cy = bar.center_y();
    let need = work.h * CARD_MIN_FRACTION / 2.0;
    cy - work.y >= need && work.bottom() - cy >= need
}

/// The live window rect while expanded: `EXPANDED_W` wide, recentred on
/// the pill's center-x and clamped inside `work`; total height
/// `bar.h + chat_h` clamped to `[bar.h + MIN_CHAT_H, cap]` — the card
/// band's 60% cap keeps the window from swallowing the screen; the
/// section body scrolls instead. Two vertical styles:
///
/// - CENTERED (`centered`): the pill's center-y is fixed — the card
///   blooms symmetrically up AND down. The cap is `2 × the smaller
///   side-free distance from the pill center` (inside the band cap), so
///   the centered card never overflows `work` and never shift-clamps —
///   keeping `derive_pill_rect` an exact inverse.
/// - ANCHORED: one-directional growth — grow-down keeps `bar.y`,
///   grow-up keeps `bar.bottom()`; cap is the free space in `dir`.
pub fn expanded_rect(bar: Rect, dir: Dir, centered: bool, chat_h: f64, work: Rect) -> Rect {
    let min = bar.h + MIN_CHAT_H;
    let cy = bar.center_y();
    let max = if centered {
        let side = (cy - work.y).min(work.bottom() - cy);
        (2.0 * side).min(work.h * CARD_MAX_FRACTION).max(min)
    } else {
        let free = if dir == Dir::Up {
            bar.bottom() - work.y
        } else {
            work.bottom() - bar.y
        };
        free.min(work.h * CARD_MAX_FRACTION).max(min)
    };
    let h = (bar.h + chat_h).clamp(min, max);
    let y = if centered {
        cy - h / 2.0
    } else if dir == Dir::Up {
        bar.bottom() - h
    } else {
        bar.y
    };
    // Only the recentered x clamps inside `work` — a y-position clamp
    // would move the anchored edge (breaking `derive_pill_rect`'s
    // round-trip) whenever the floor height overflows the far edge.
    let x = if EXPANDED_W >= work.w {
        work.x
    } else {
        (bar.center_x() - EXPANDED_W / 2.0).clamp(work.x, work.right() - EXPANDED_W)
    };
    Rect {
        x,
        y,
        w: EXPANDED_W,
        h,
    }
}

/// The pill rect implied by the live expanded window — the inverse of
/// [`expanded_rect`]: `pill_w`×`pill_h`, centred on the card's center-x,
/// and vertically at the card's center (CENTERED — the bloom keeps the
/// pill center fixed) or pinned to the anchored edge (`dir`). Lets
/// `refresh_bar_rect` recover the canonical pill while a card is up so
/// persistence/edge math never see card geometry.
pub fn derive_pill_rect(card: Rect, pill_w: f64, pill_h: f64, dir: Dir, centered: bool) -> Rect {
    Rect {
        x: card.center_x() - pill_w / 2.0,
        y: if centered {
            card.center_y() - pill_h / 2.0
        } else if dir == Dir::Up {
            card.bottom() - pill_h
        } else {
            card.y
        },
        w: pill_w,
        h: pill_h,
    }
}

/// Keep `rect`'s position inside `work`. Position-only clamp — a rect larger
/// than the work area keeps its top-left edge inside and overflows.
pub fn clamp_to_work_area(rect: Rect, work: Rect) -> Rect {
    let x = if rect.w >= work.w {
        work.x
    } else {
        rect.x.clamp(work.x, work.right() - rect.w)
    };
    let y = if rect.h >= work.h {
        work.y
    } else {
        rect.y.clamp(work.y, work.bottom() - rect.h)
    };
    Rect { x, y, ..rect }
}

/// Bar position snapped to the named work-area edge with a 12 px margin.
/// `Left`/`Right` move x (y kept); `Up`/`Down` move y (x kept).
pub fn snap_edge(bar: Rect, dir: Dir, work: Rect) -> (f64, f64) {
    match dir {
        Dir::Left => (work.x + EDGE_MARGIN, bar.y),
        Dir::Right => (work.right() - bar.w - EDGE_MARGIN, bar.y),
        Dir::Up => (bar.x, work.y + EDGE_MARGIN),
        Dir::Down => (bar.x, work.bottom() - bar.h - EDGE_MARGIN),
    }
}

/// The preset palette's rect: `w`×`h`, `PANEL_PAD` off the bar —
/// below when the bar's lower side has more room (`expand_dir_for`'s
/// rule, the same side the card would grow toward), above otherwise —
/// with its LEFT edge at `anchor_x` (the input caret's logical screen
/// x), so the menu reads as growing out of the caret. Then clamped
/// inside `work` — a caret near the right edge keeps it on-screen.
pub fn palette_rect(bar: Rect, anchor_x: f64, w: f64, h: f64, work: Rect) -> Rect {
    let r = Rect {
        x: anchor_x,
        y: if expand_dir_for(bar, work) == Dir::Down {
            bar.bottom() + PANEL_PAD
        } else {
            bar.y - h - PANEL_PAD
        },
        w,
        h,
    };
    clamp_to_work_area(r, work)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: Rect = Rect {
        x: 100.0,
        y: 21.0,
        w: 441.0,
        h: 59.0,
    };
    const WORK: Rect = Rect {
        x: 0.0,
        y: 25.0,
        w: 1440.0,
        h: 875.0,
    };
    /// A pill narrower than the card, so the recenter math stays
    /// exercised (the 140-capsule expands identically — only center-x
    /// and the anchored edge matter).
    const PILL: Rect = Rect {
        x: 100.0,
        y: 33.0,
        w: 480.0,
        h: 64.0,
    };

    #[test]
    fn snap_right_lands_twelve_px_from_edge() {
        let (x, y) = snap_edge(BAR, Dir::Right, WORK);
        assert_eq!(x, WORK.right() - BAR.w - 12.0);
        assert_eq!(y, BAR.y);
    }

    #[test]
    fn snap_left_up_down_use_named_edge() {
        assert_eq!(snap_edge(BAR, Dir::Left, WORK), (WORK.x + 12.0, BAR.y));
        assert_eq!(snap_edge(BAR, Dir::Up, WORK), (BAR.x, WORK.y + 12.0));
        assert_eq!(
            snap_edge(BAR, Dir::Down, WORK),
            (BAR.x, WORK.bottom() - BAR.h - 12.0)
        );
    }

    #[test]
    fn palette_drops_below_or_above_by_free_space() {
        let (w, h) = (300.0, 320.0);
        // A bar near the top has more room below → the palette drops;
        // a bar near the bottom → it pops above.
        let top_bar = Rect {
            x: 100.0,
            y: WORK.y + 12.0,
            ..PILL
        };
        let top = palette_rect(top_bar, 500.0, w, h, WORK);
        assert_eq!(top.y, top_bar.bottom() + PANEL_PAD);
        let bot_bar = Rect {
            x: 100.0,
            y: WORK.bottom() - PILL.h - 12.0,
            ..PILL
        };
        let bottom = palette_rect(bot_bar, 500.0, w, h, WORK);
        assert_eq!(bottom.y, bot_bar.y - h - PANEL_PAD);
    }

    #[test]
    fn palette_left_edge_tracks_the_anchor_and_clamps() {
        let (w, h) = (300.0, 320.0);
        let bar = Rect {
            x: 100.0,
            y: WORK.y + 12.0,
            ..PILL
        };
        // The caret's screen x is the palette's left edge.
        let r = palette_rect(bar, 700.0, w, h, WORK);
        assert_eq!(r.x, 700.0);
        // A caret near the right edge would overflow — clamped back.
        let edge = palette_rect(bar, WORK.right() - 10.0, w, h, WORK);
        assert_eq!(edge.x, WORK.right() - w);
        // …and one left of the work area pins to its edge.
        let edge = palette_rect(bar, WORK.x - 10.0, w, h, WORK);
        assert_eq!(edge.x, WORK.x);
    }

    #[test]
    fn palette_clamps_inside_the_work_area() {
        let (w, h) = (300.0, 320.0);
        // A bar hugging the bottom edge has no room above — the clamp
        // keeps the palette fully on-screen anyway.
        let edge_bar = Rect {
            x: 100.0,
            y: WORK.bottom() - PILL.h,
            ..PILL
        };
        let r = palette_rect(edge_bar, 500.0, w, h, WORK);
        assert!(r.x >= WORK.x && r.right() <= WORK.right());
        assert!(r.y >= WORK.y && r.bottom() <= WORK.bottom());
    }

    #[test]
    fn clamp_keeps_rect_inside_work_area() {
        let off = Rect {
            x: -50.0,
            y: 10.0,
            w: 200.0,
            h: 100.0,
        };
        let c = clamp_to_work_area(off, WORK);
        assert_eq!(c.x, WORK.x);
        assert_eq!(c.y, WORK.y);

        let off = Rect {
            x: 2000.0,
            y: 5000.0,
            w: 200.0,
            h: 100.0,
        };
        let c = clamp_to_work_area(off, WORK);
        assert_eq!(c.right(), WORK.right());
        assert_eq!(c.bottom(), WORK.bottom());

        let inside = Rect {
            x: 100.0,
            y: 100.0,
            w: 200.0,
            h: 100.0,
        };
        assert_eq!(clamp_to_work_area(inside, WORK), inside);
    }

    #[test]
    fn clamp_oversized_rect_keeps_top_left_inside() {
        let big = Rect {
            x: 500.0,
            y: 600.0,
            w: 2000.0,
            h: 2000.0,
        };
        let c = clamp_to_work_area(big, WORK);
        assert_eq!((c.x, c.y), (WORK.x, WORK.y));
        assert!(c.w > WORK.w); // size untouched — position-only clamp
    }

    #[test]
    fn expand_dir_grows_toward_the_larger_free_side() {
        // Top-docked (bar near work top): more room below → Down.
        assert_eq!(expand_dir_for(PILL, WORK), Dir::Down);
        // Bottom-docked: more room above → Up.
        let bottom = Rect {
            y: WORK.bottom() - PILL.h - 12.0,
            ..PILL
        };
        assert_eq!(expand_dir_for(bottom, WORK), Dir::Up);
        // Exact middle → Down (tie goes down).
        let mid = Rect {
            y: WORK.y + (WORK.h - PILL.h) / 2.0,
            ..PILL
        };
        assert_eq!(expand_dir_for(mid, WORK), Dir::Down);
    }

    #[test]
    fn expanded_rect_grow_down_anchors_top_and_recenters() {
        let r = expanded_rect(PILL, Dir::Down, false, 200.0, WORK);
        assert_eq!(r.y, PILL.y);
        assert_eq!(r.w, 600.0);
        assert_eq!(r.center_x(), PILL.center_x());
        assert_eq!(r.h, PILL.h + 200.0);
    }

    #[test]
    fn expanded_rect_grow_up_anchors_bottom() {
        let r = expanded_rect(PILL, Dir::Up, false, 200.0, WORK);
        assert_eq!(r.bottom(), PILL.bottom());
        // Only 72 px free above the anchored bottom → the 104 px floor
        // wins and the card overflows the work-area top rather than
        // moving the anchored edge.
        assert_eq!(r.h, PILL.h + MIN_CHAT_H);
        assert_eq!(r.y, PILL.bottom() - (PILL.h + MIN_CHAT_H));
        assert_eq!(r.center_x(), PILL.center_x());
    }

    #[test]
    fn expanded_rect_clamps_height_to_band_and_free_space() {
        // Even a huge free space can't beat the 60% cap: 1200 → 720.
        let tall = Rect {
            x: 0.0,
            y: 0.0,
            w: 1440.0,
            h: 1200.0,
        };
        let r = expanded_rect(PILL, Dir::Down, false, 5000.0, tall);
        assert_eq!(r.h, tall.h * CARD_MAX_FRACTION);
        // In WORK the cap is min(867 free, 525) → 525.
        let r = expanded_rect(PILL, Dir::Down, false, 5000.0, WORK);
        assert_eq!(r.h, WORK.h * CARD_MAX_FRACTION);
        // Bar near the work bottom growing down: 300 px free.
        let low = Rect {
            y: WORK.bottom() - 300.0,
            ..PILL
        };
        let r = expanded_rect(low, Dir::Down, false, 5000.0, WORK);
        assert_eq!(r.h, 300.0);
        // …but never below the 104 floor even when free space is smaller.
        let floor = Rect {
            y: WORK.bottom() - 80.0,
            ..PILL
        };
        let r = expanded_rect(floor, Dir::Down, false, 5000.0, WORK);
        assert_eq!(r.h, PILL.h + MIN_CHAT_H);
    }

    #[test]
    fn expanded_rect_enforces_min_content_height() {
        let r = expanded_rect(PILL, Dir::Down, false, 0.0, WORK);
        assert_eq!(r.h, PILL.h + MIN_CHAT_H); // 64 + 40 = 104
    }

    #[test]
    fn expanded_rect_width_recenter_clamps_inside_work_area() {
        // Pill hugging the right edge: 600-wide recenter would overflow.
        let right = Rect {
            x: WORK.right() - PILL.w - 12.0,
            ..PILL
        };
        let r = expanded_rect(right, Dir::Down, false, 200.0, WORK);
        assert_eq!(r.right(), WORK.right());
        assert_eq!(r.w, 600.0);
    }

    #[test]
    fn derive_pill_rect_inverts_expanded_rect() {
        for dir in [Dir::Down, Dir::Up] {
            let card = expanded_rect(PILL, dir, false, 200.0, WORK);
            let pill = derive_pill_rect(card, PILL.w, PILL.h, dir, false);
            assert_eq!(pill, PILL, "dir {dir:?}");
        }
        // Centered: the round-trip is exact for any height (the bloom
        // never shift-clamps — the cap IS the fit).
        let mid = Rect {
            y: WORK.y + (WORK.h - PILL.h) / 2.0,
            ..PILL
        };
        assert!(expand_centered_ok(mid, WORK));
        for chat_h in [0.0, 200.0, 5000.0] {
            let card = expanded_rect(mid, Dir::Down, true, chat_h, WORK);
            let pill = derive_pill_rect(card, mid.w, mid.h, Dir::Down, true);
            assert_eq!(pill, mid, "centered chat_h {chat_h}");
        }
        // A dragged card derives a dragged pill (same center-x + anchor).
        let dragged = Rect {
            x: 500.0,
            y: 400.0,
            w: 600.0,
            h: 264.0,
        };
        let pill = derive_pill_rect(dragged, 140.0, 64.0, Dir::Up, false);
        assert_eq!(pill.x, dragged.center_x() - 70.0);
        assert_eq!(pill.bottom(), dragged.bottom());
        // …and a dragged centered pill sits at the card's center.
        let pill = derive_pill_rect(dragged, 140.0, 64.0, Dir::Up, true);
        assert_eq!(pill.center_y(), dragged.center_y());
    }

    #[test]
    fn expand_centered_ok_needs_the_floor_free_on_both_sides() {
        // Dead-center pill: hundreds of px free each side → centered.
        let mid = Rect {
            y: WORK.y + (WORK.h - PILL.h) / 2.0,
            ..PILL
        };
        assert!(expand_centered_ok(mid, WORK));
        // Edge-docked pill (12 px margin): nothing free above → anchored.
        let top = Rect {
            y: WORK.y + 12.0,
            ..PILL
        };
        assert!(!expand_centered_ok(top, WORK));
        let bottom = Rect {
            y: WORK.bottom() - PILL.h - 12.0,
            ..PILL
        };
        assert!(!expand_centered_ok(bottom, WORK));
        // The boundary: pill center exactly half the floor away from the
        // work top passes; one px closer fails.
        let need = WORK.h * CARD_MIN_FRACTION / 2.0;
        let boundary = Rect {
            y: WORK.y + need - PILL.h / 2.0,
            ..PILL
        };
        assert!(expand_centered_ok(boundary, WORK));
        let inside = Rect {
            y: boundary.y - 1.0,
            ..PILL
        };
        assert!(!expand_centered_ok(inside, WORK));
    }

    #[test]
    fn expanded_rect_centered_blooms_symmetrically() {
        let mid = Rect {
            y: WORK.y + (WORK.h - PILL.h) / 2.0,
            ..PILL
        };
        let r = expanded_rect(mid, Dir::Down, true, 200.0, WORK);
        // The pill's center-y is the card's center-y — both edges moved.
        assert_eq!(r.center_y(), mid.center_y());
        assert_eq!(r.h, mid.h + 200.0);
        assert_eq!(r.w, 600.0);
        assert_eq!(r.center_x(), mid.center_x());
        // Symmetric edge travel: top moved up exactly as far as the
        // bottom moved down.
        assert_eq!(mid.y - r.y, r.bottom() - mid.bottom());
    }

    #[test]
    fn expanded_rect_centered_caps_at_twice_the_smaller_side() {
        // Pill a quarter down the work area: side-free above the center
        // is the binding constraint — cap 2×side, below the 60% band.
        let high = Rect {
            y: WORK.y + WORK.h * 0.25 - PILL.h / 2.0,
            ..PILL
        };
        assert!(expand_centered_ok(high, WORK));
        let cy = high.center_y();
        let side = (cy - WORK.y).min(WORK.bottom() - cy);
        let r = expanded_rect(high, Dir::Down, true, 5000.0, WORK);
        assert_eq!(r.h, 2.0 * side);
        assert!(r.h < WORK.h * CARD_MAX_FRACTION);
        // …and the centered card never overflows the work area, even at
        // the cap.
        assert!(r.y >= WORK.y && r.bottom() <= WORK.bottom());
    }
}
