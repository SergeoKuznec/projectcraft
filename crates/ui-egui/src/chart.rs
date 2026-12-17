//! The Gantt Chart's pane: the timescale header, one row per task level with the task sheet's
//! rows, the bars, and the arrows of the links between them.

use std::collections::HashMap;

use egui::{Pos2, Rect, Sense, Stroke, Vec2, pos2};
use projectcraft_engine::model::{Calendar, LinkKind, Project, TaskDates, TaskId};
use projectcraft_engine::time::Date;

use crate::ROW_H;
use crate::theme::Tokens;
use crate::timescale;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bar {
    Task,
    Milestone,
    /// A thin bar over its subtasks' span with a point down at each end.
    Summary,
}

/// One row of the chart, at the height of the same row of the task sheet.
pub(crate) struct Row {
    pub id: TaskId,
    /// The sheet row's top, in points below the sheet's top, and its height.
    pub top: f32,
    pub height: f32,
    /// The row's background, as the sheet's: selected or striped.
    pub fill: Option<crate::theme::Colour>,
    pub dates: Option<TaskDates>,
    pub shape: Bar,
    pub deadline: Option<Date>,
    pub names: String,
    pub progress: u8,
}

/// Where a row's bar begins and ends, and the row's middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ends {
    pub(crate) x0: f32,
    pub(crate) x1: f32,
    pub(crate) y: f32,
    pub(crate) critical: bool,
}

/// Half the height of a task bar (and about that of a milestone diamond).
const BAR_HALF: f32 = ROW_H / 2.0 - 5.0;
/// Half the width of a milestone diamond.
const DIAMOND: f32 = ROW_H * 0.3;
/// How far a link's line stands clear of the bar it leaves or reaches.
const STUB: f32 = 8.0;
/// Most link lines drawn in a frame: far more than can be told apart on a screen, few enough to
/// draw however many links a file holds.
const MAX_ARROWS: usize = 4_000;

/// The points of a link's line, from the predecessor's bar to the successor's, in right angles.
/// The last two points give the direction of the arrowhead.
pub(crate) fn link_path(kind: LinkKind, from: Ends, to: Ends) -> Vec<Pos2> {
    let down = if to.y >= from.y { 1.0 } else { -1.0 };
    // Between the predecessor's row and the next one towards the successor.
    let mid = from.y + down * ROW_H / 2.0;
    match kind {
        LinkKind::FS => {
            let drop = to.x0 + ((to.x1 - to.x0) / 2.0).min(DIAMOND);
            // Half a point of slack: a milestone and what follows it meet at one moment.
            if drop >= from.x1 - 0.5 {
                vec![pos2(from.x1, from.y), pos2(drop, from.y), pos2(drop, to.y - down * BAR_HALF)]
            } else {
                // The successor starts before the predecessor ends (a lead): round between the rows.
                let (out, back) = (from.x1 + STUB, to.x0 - STUB);
                vec![pos2(from.x1, from.y), pos2(out, from.y), pos2(out, mid), pos2(back, mid), pos2(back, to.y), pos2(to.x0, to.y)]
            }
        }
        LinkKind::SS => {
            let x = from.x0.min(to.x0) - STUB;
            vec![pos2(from.x0, from.y), pos2(x, from.y), pos2(x, to.y), pos2(to.x0, to.y)]
        }
        LinkKind::FF => {
            let x = from.x1.max(to.x1) + STUB;
            vec![pos2(from.x1, from.y), pos2(x, from.y), pos2(x, to.y), pos2(to.x1, to.y)]
        }
        LinkKind::SF => {
            let out = from.x0 - STUB;
            if to.x1 + STUB <= out {
                vec![pos2(from.x0, from.y), pos2(out, from.y), pos2(out, to.y), pos2(to.x1, to.y)]
            } else {
                let back = to.x1 + STUB;
                vec![pos2(from.x0, from.y), pos2(out, from.y), pos2(out, mid), pos2(back, mid), pos2(back, to.y), pos2(to.x1, to.y)]
            }
        }
    }
}

pub(crate) fn arrow(p: &egui::Painter, points: Vec<Pos2>, colour: crate::theme::Colour) {
    let [.., before, tip] = points.as_slice() else { return };
    let (tip, along) = (*tip, (*tip - *before).normalized());
    let across = Vec2::new(-along.y, along.x) * 3.0;
    let base = tip - along * 5.0;
    p.add(egui::Shape::line(points, Stroke::new(1.0, colour)));
    p.add(egui::Shape::convex_polygon(vec![tip, base + across, base - across], colour, Stroke::NONE));
}

/// Draws the chart's fixed timescale header.  The caller owns the horizontal scroll offset and
/// places this child above the independently scrolling chart body.
pub(crate) fn header(ui: &mut egui::Ui, rect: Rect, scale: timescale::Scale) {
    timescale::header(ui, rect, scale);
}

/// Draws the whole chart into `ui`: `header_h` points of timescale, then `rows`, `height` points
/// in all so that it scrolls as far as the sheet does. `rows` are `project`'s tasks in order.
/// Returns where its top landed.
pub(crate) fn show(ui: &mut egui::Ui, scale: timescale::Scale, chart_w: f32, height: f32, project: &Project, rows: &[Row]) -> f32 {
    let calendar: &Calendar = &project.calendar;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(chart_w, height), Sense::hover());
    let t = Tokens::get(ui.ctx());
    let clip = ui.clip_rect();
    let p = ui.painter();
    let gap = ui.spacing().item_spacing.y;
    let row_rect = |r: &Row| Rect::from_min_size(pos2(rect.left(), rect.top() + r.top), Vec2::new(chart_w, r.height));
    let seen = |r: Rect| r.bottom() >= clip.top() && r.top() <= clip.bottom();
    for r in rows {
        let at = row_rect(r).expand2(Vec2::new(0.0, gap / 2.0));
        if let Some(fill) = r.fill
            && seen(at)
        {
            p.rect_filled(at, 0.0, fill);
        }
    }
    if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
        let body = Rect::from_min_max(row_rect(first).min, row_rect(last).max).expand2(Vec2::new(0.0, gap / 2.0));
        timescale::shade(ui, body, scale, calendar);
    }

    // Calendar days, so weekends show as gaps; within a day, at the moment's share of its working
    // time (see `timescale::moment_x`). Kept within the chart, whatever a file's dates.
    let ends = |r: &Row| -> Option<Ends> {
        let d = r.dates?;
        let x0 = rect.left() + timescale::moment_x(scale, calendar, d.start_at).clamp(0.0, chart_w);
        let x1 = rect.left() + timescale::moment_x(scale, calendar, d.finish_at).clamp(0.0, chart_w);
        let (x0, x1) = match r.shape {
            Bar::Milestone => (x1 - DIAMOND, x1 + DIAMOND),
            Bar::Task => (x0, x1.max(x0 + 2.0)),
            Bar::Summary => (x0, x1.max(x0 + 1.0)),
        };
        Some(Ends { x0, x1, y: row_rect(r).center().y, critical: d.critical })
    };
    // Links first, so that bars and names sit on top of their lines.
    let index: HashMap<TaskId, usize> = rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
    let mut drawn = 0;
    for (r, task) in rows.iter().zip(&project.tasks) {
        for link in &task.preds {
            if drawn >= MAX_ARROWS {
                break;
            }
            let Some(pred) = index.get(&link.pred).and_then(|i| rows.get(*i)) else { continue };
            let (a, b) = (row_rect(pred), row_rect(r));
            // Only the lines that cross the part on screen.
            if !seen(a.union(b)) {
                continue;
            }
            let (Some(from), Some(to)) = (ends(pred), ends(r)) else { continue };
            let colour = if from.critical && to.critical { t.bar_critical } else { t.text_dim };
            let path = link_path(link.kind, from, to);
            let bounds = path.iter().fold(Rect::NOTHING, |mut b, at| {
                b.extend_with(*at);
                b
            });
            if bounds.expand(STUB).intersects(clip) {
                arrow(p, path, colour);
                drawn += 1;
            }
        }
    }

    for r in rows {
        let row = row_rect(r);
        let (true, Some(e), Some(d)) = (seen(row), ends(r), r.dates) else { continue };
        let colour = if d.critical { t.bar_critical } else { t.bar };
        let percent = r.progress;
        match r.shape {
            Bar::Summary => {
                let (top, bottom) = (row.top() + 7.0, row.top() + 12.0);
                let full = Rect::from_min_max(pos2(e.x0, top), pos2(e.x1, bottom));
                p.rect_filled(full, 0.0, t.bar_plan);
                let done_x = e.x0 + (e.x1 - e.x0) * f32::from(percent) / 100.0;
                if done_x > e.x0 {
                    p.rect_filled(Rect::from_min_max(full.min, pos2(done_x.min(e.x1), bottom)), 0.0, t.bar_summary);
                }
                let point = 6.0;
                for (outer, inner) in [(e.x0, e.x0 + point), (e.x1, e.x1 - point)] {
                    let tip = pos2(outer, bottom + point);
                    p.add(egui::Shape::convex_polygon(vec![pos2(outer, bottom), pos2(inner, bottom), tip], t.bar_summary, Stroke::NONE));
                }
            }
            Bar::Milestone => {
                let c = pos2((e.x0 + e.x1) / 2.0, row.center().y); // its moment
                let s = DIAMOND;
                p.add(egui::Shape::convex_polygon(
                    vec![c + Vec2::new(0.0, -s), c + Vec2::new(s, 0.0), c + Vec2::new(0.0, s), c + Vec2::new(-s, 0.0)],
                    colour,
                    Stroke::NONE,
                ));
            }
            // At least 2 points wide, so a task of minutes still shows at the coarsest zoom.
            Bar::Task => {
                let full = Rect::from_min_max(pos2(e.x0, row.top() + 5.0), pos2(e.x1, row.bottom() - 5.0));
                p.rect_filled(full, 2.0, t.bar_plan);
                let done_x = e.x0 + (e.x1 - e.x0) * f32::from(percent) / 100.0;
                if done_x > e.x0 {
                    p.rect_filled(Rect::from_min_max(full.min, pos2(done_x.min(e.x1), full.max.y)), 2.0, colour);
                }
            }
        }
        if !r.names.is_empty() {
            let gap = if r.shape == Bar::Milestone { 4.0 } else { 6.0 };
            let at = pos2(e.x1 + gap, row.center().y);
            let font = egui::TextStyle::Small.resolve(ui.style());
            p.with_clip_rect(rect).text(at, egui::Align2::LEFT_CENTER, &r.names, font, t.text);
        }
        // The deadline marker sits at the end of its day, as a finish does; a date off the chart
        // (a hostile one in year 9999) isn't drawn.
        if let Some(x) = r.deadline.and_then(|dl| timescale::end_of_day_x(scale, dl, chart_w)) {
            deadline_marker(p, pos2(rect.left() + x, row.top()), &t, d.deadline_missed);
        }
    }
    rect.top()
}

/// The deadline marker, drawn in code: a short stem with a downward-pointing head whose tip
/// rests on the top edge of the bar, at the deadline's x. Missed, it takes the missed colour.
fn deadline_marker(p: &egui::Painter, top: Pos2, t: &Tokens, missed: bool) {
    let colour = if missed { t.deadline_missed } else { t.deadline };
    // Stem from the row top, head from 4 to 14 pt down: over the bar's top edge, outlined in
    // the surface colour so it reads on a bar of any colour.
    let (x, half) = (top.x, 6.0);
    p.line_segment([pos2(x, top.y), pos2(x, top.y + 5.0)], Stroke::new(2.5, colour));
    p.add(egui::Shape::convex_polygon(
        vec![pos2(x - half, top.y + 4.0), pos2(x + half, top.y + 4.0), pos2(x, top.y + 14.0)],
        colour,
        Stroke::new(1.0, t.surface),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ends(x0: f32, x1: f32, row: f32) -> Ends {
        Ends { x0, x1, y: row * ROW_H, critical: false }
    }

    /// Every segment is horizontal or vertical, and the arrow reaches the successor from the side
    /// its link type ties: the start for FS and SS, the finish for FF and SF.
    #[test]
    fn link_lines_turn_at_right_angles_and_arrive_at_the_tied_end() {
        let spans = [(0.0, 40.0), (40.0, 90.0), (10.0, 20.0), (-200.0, -150.0), (300.0, 300.0)];
        for kind in [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF] {
            for (a, b) in spans {
                for (c, d) in spans {
                    for (r1, r2) in [(1.0, 3.0), (3.0, 1.0)] {
                        let (from, to) = (ends(a, b, r1), ends(c, d, r2));
                        let path = link_path(kind, from, to);
                        assert!(path.windows(2).all(|w| w[0].x == w[1].x || w[0].y == w[1].y), "{kind:?} {path:?}");
                        let [.., before, tip] = path.as_slice() else { panic!("too short") };
                        match kind {
                            LinkKind::FS if before.x == tip.x => assert!(tip.x >= to.x0 && tip.x <= to.x1),
                            LinkKind::FS | LinkKind::SS => assert!(tip.x == to.x0 && before.x < tip.x),
                            LinkKind::FF | LinkKind::SF => assert!(tip.x == to.x1 && before.x > tip.x),
                        }
                    }
                }
            }
        }
    }
}
