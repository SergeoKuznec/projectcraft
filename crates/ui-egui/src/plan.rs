//! The simple Russian-first Plan view. It is intentionally separate from the full task sheet:
//! the plan exposes only the columns a non-specialist needs, while every edit still goes through
//! an engine command owned by `App`.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use egui::{Align2, Key, Rect, RichText, Sense, Stroke, Vec2, pos2};
use projectcraft_engine::model::{CustomColumnId, Date, Outline, PlanColumn, Project, Schedule, TaskId};

use crate::theme::Tokens;
use crate::{App, timescale};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Field {
    Name,
    Percent,
    Resources,
    Start,
    Finish,
    Estimate,
    Accounting,
    PlannedFinish,
    LateDays,
    Custom(CustomColumnId),
}

#[derive(Default)]
pub(crate) struct State {
    /// Why the last thing done on this screen did not take.
    pub notice: String,
    pub editing: Option<(TaskId, Field, String)>,
    pub focus_editor: bool,
    pub column_editor: Option<ColumnEditor>,
    pub baseline_confirm: bool,
    /// View state only: collapsed summaries are never saved or undone.
    pub collapsed: std::collections::BTreeSet<TaskId>,
    // Open replaces both the saved snapshot and the live project. Commands only replace the
    // live project, and Save only replaces the snapshot. Observe both to distinguish a reopen
    // (including the same path) without changing the shell's open/import API.
    open_allocations: Option<(usize, usize)>,
    timeline_positioned: bool,
    timeline_request: Option<TimelineRequest>,
    timeline_offset: Vec2,
    #[cfg(test)]
    timeline_scroll: Option<(egui::Id, Vec2)>,
}

enum TimelineRequest {
    Task(TaskId),
    Today,
}

#[derive(Debug, Clone)]
pub(crate) struct ColumnEditor {
    pub id: Option<CustomColumnId>,
    pub name: String,
    pub confirm_delete: bool,
}

#[derive(Debug)]
pub(crate) enum Action {
    Add,
    Indent,
    Outdent,
    Link,
    Unlink,
    Delete,
    Undo,
    Done(TaskId, bool),
    Commit(TaskId, Field, String),
    View(crate::View),
    Currency(&'static str),
    PlanColumns(Vec<String>),
    ColumnSave(Option<CustomColumnId>, String),
    ColumnDelete(CustomColumnId),
    RememberBaseline(bool),
    ForgetBaseline,
    ToggleCollapsed(TaskId),
    CollapseAll,
    ExpandAll,
}

const NAME_W: f32 = 230.0;

pub(crate) const COLUMNS: [(Field, &str, f32); 9] = [
    (Field::Name, "Task Name", NAME_W),
    (Field::Percent, "% Complete", 92.0),
    (Field::Resources, "Resource Names", 130.0),
    (Field::Start, "Start", 90.0),
    (Field::Finish, "Finish", 90.0),
    (Field::PlannedFinish, "Planned finish", 112.0),
    (Field::LateDays, "Late, days", 84.0),
    (Field::Estimate, "Fixed Cost", 95.0),
    (Field::Accounting, "Accounting", 110.0),
];

const DONE_W: f32 = 48.0;
const ID_W: f32 = 40.0;
const PLAN_ROW_H: f32 = 34.0;
/// Every column of the list, side by side.
const CUSTOM_W: f32 = 150.0;

pub(crate) fn date_text(d: Date) -> String {
    let (year, month, day) = d.ymd();
    format!("{day:02}.{month:02}.{year:04}")
}

/// A single outline traversal, rather than rescanning every summary's subtree.
fn rollup_amounts(project: &Project, outline: &Outline, accounting: bool) -> Vec<i64> {
    // A sequence of saturating additions is clamp(x + shift, low, high). Compose
    // these transfers, rather than adding child totals: saturation is not associative.
    let mut transfers: Vec<_> = project
        .tasks
        .iter()
        .map(|t| (i128::from(if accounting { t.accounting } else { t.fixed_cost }), i128::from(i64::MIN), i128::from(i64::MAX)))
        .collect();
    for (row, kids) in outline.children().iter().enumerate().rev() {
        let Some(mut sum) = transfers.get(row).copied() else { continue };
        for child in kids {
            if let Some(&(shift, low, high)) = transfers.get(*child) {
                sum = (sum.0 + shift, (sum.1 + shift).clamp(low, high), (sum.2 + shift).clamp(low, high));
            }
        }
        if let Some(slot) = transfers.get_mut(row) {
            *slot = sum;
        }
    }
    transfers.into_iter().map(|(shift, low, high)| i64::try_from(shift.clamp(low, high)).unwrap_or(0)).collect()
}

/// Shared by the sheet and chart. The final partial row is included.
fn visible_rows(top: f32, clip: Rect, count: usize) -> Range<usize> {
    let first = ((clip.top() - top) / PLAN_ROW_H).floor().max(0.0) as usize;
    let end = ((clip.bottom() - top) / PLAN_ROW_H).ceil().max(0.0) as usize;
    first.min(count)..end.min(count).max(first.min(count))
}

pub(crate) fn initial_timeline_offset(
    project: &Project,
    schedule: Option<&Schedule>,
    today: Option<Date>,
    scale: timescale::Scale,
    width: f32,
) -> f32 {
    let Some(schedule) = schedule else { return 0.0 };
    let target = today
        .filter(|d| *d >= project.start && *d <= schedule.finish)
        .or_else(|| schedule.tasks.values().map(|d| d.start).min_by_key(|d| today.map_or(d.days_since(Date::EPOCH), |now| d.days_since(now).abs())));
    target.map_or(0.0, |date| (scale.x(date) - width * 0.25).max(0.0))
}

pub(crate) fn task_x_range(project: &Project, schedule: &Schedule, outline: &Outline, id: TaskId, scale: timescale::Scale) -> Option<(f32, f32)> {
    let row = project.tasks.iter().position(|task| task.id == id)?;
    let task = project.tasks.get(row)?;
    let dates = schedule.tasks.get(&id)?;
    let start = timescale::moment_x(scale, &project.calendar, dates.start_at);
    let finish = timescale::moment_x(scale, &project.calendar, dates.finish_at);
    if task.duration == 0 && !outline.is_summary(row) { Some((finish - 7.0, finish + 7.0)) } else { Some((start, finish.max(start + 2.0))) }
}

pub(crate) fn reveal_offset(range: (f32, f32), current: f32, viewport: f32, content: f32) -> f32 {
    let next = if range.0 < current {
        range.0
    } else if range.1 > current + viewport {
        range.1 - viewport
    } else {
        current
    };
    next.clamp(0.0, (content - viewport).max(0.0))
}

/// Index assignments once. Formatting uses the same public model primitives as Resource Names;
/// no per-row scans of all assignments or linear resource/task lookups.
struct People {
    text: HashMap<TaskId, String>,
    names: HashMap<TaskId, Vec<String>>,
    total_cost: i64,
}

impl People {
    fn new(project: &Project, rows: &HashMap<TaskId, usize>) -> Self {
        use projectcraft_engine::model::{FULL_TIME, Units, assignment_cost, assignment_work, quantity_text, units_text_as};
        let resources: HashMap<_, _> = project.resources.iter().map(|r| (r.id, r)).collect();
        let mut text: HashMap<TaskId, String> = HashMap::new();
        let mut names: HashMap<TaskId, Vec<String>> = HashMap::new();
        let mut costs: BTreeMap<_, _> = project.tasks.iter().map(|task| (task.id, task.fixed_cost)).collect();
        for assignment in &project.assignments {
            let resource = resources.get(&assignment.resource).copied();
            let name = resource.map_or("?", |r| r.name.as_str());
            names.entry(assignment.task).or_default().push(name.to_owned());
            let label = resource.map_or("", |r| r.material_label.as_str());
            let quantity = |q| if label.is_empty() { quantity_text(q) } else { format!("{} {label}", quantity_text(q)) };
            let units = match assignment.units {
                Units::Work(FULL_TIME) | Units::Cost(0) => String::new(),
                Units::Work(u) => units_text_as(u, project.options.units_format),
                Units::Fixed(q) => quantity(q),
                Units::Rate { quantity: q, per } => format!("{}/{}", quantity(q), per.suffix()),
                Units::Cost(m) => project.currency.format(m),
            };
            let value = text.entry(assignment.task).or_default();
            if !value.is_empty() {
                value.push_str(", ");
            }
            value.push_str(name);
            if !units.is_empty() {
                value.push('[');
                value.push_str(&units);
                value.push(']');
            }
            if let (Some(task), Some(resource), Some(cost)) =
                (rows.get(&assignment.task).and_then(|&row| project.tasks.get(row)), resource, costs.get_mut(&assignment.task))
            {
                *cost =
                    cost.saturating_add(assignment_cost(assignment.units, assignment_work(assignment, task.duration, &project.options), resource));
            }
        }
        Self { text, names, total_cost: costs.values().copied().fold(0i64, i64::saturating_add) }
    }
}

fn columns(project: &Project) -> Vec<(Field, String, f32)> {
    let mut out: Vec<(Field, String, f32)> = COLUMNS
        .iter()
        .filter(|(field, name, _)| {
            !PlanColumn::from_name(name).is_some_and(|column| project.plan_column_hidden(column))
                && (project.baseline.is_some() || !matches!(field, Field::PlannedFinish | Field::LateDays))
        })
        .map(|(f, name, width)| (*f, (*name).to_owned(), *width))
        .collect();
    out.extend(project.custom_columns.iter().map(|c| (Field::Custom(c.id), c.name.clone(), CUSTOM_W)));
    out
}

fn list_width(columns: &[(Field, String, f32)]) -> f32 {
    ID_W + DONE_W + columns.iter().map(|(_, _, width)| *width).fold(0.0, |sum, width| sum + width)
}

fn cell_text(
    project: &Project,
    schedule: Option<&Schedule>,
    row: usize,
    field: Field,
    estimate: &[i64],
    accounting: &[i64],
    progress: &std::collections::BTreeMap<TaskId, u8>,
    people: &People,
) -> String {
    let Some(task) = project.tasks.get(row) else { return String::new() };
    match field {
        Field::Name => task.name.clone(),
        Field::Percent => progress.get(&task.id).copied().unwrap_or(0).to_string(),
        Field::Resources => people.text.get(&task.id).cloned().unwrap_or_default(),
        Field::Start => schedule.and_then(|s| s.tasks.get(&task.id)).map_or_else(String::new, |d| date_text(d.start)),
        Field::Finish => schedule.and_then(|s| s.tasks.get(&task.id)).map_or_else(String::new, |d| date_text(d.finish)),
        Field::PlannedFinish => {
            project.baseline.as_ref().and_then(|baseline| baseline.tasks.get(&task.id)).map_or_else(String::new, |value| date_text(value.finish))
        }
        Field::LateDays => late_days(project, schedule, task.id).map_or_else(String::new, |days| days.to_string()),
        Field::Estimate => project.currency.format(estimate.get(row).copied().unwrap_or(0)),
        Field::Accounting => project.currency.format(accounting.get(row).copied().unwrap_or(0)),
        Field::Custom(id) => task.custom_values.get(&id).cloned().unwrap_or_default(),
    }
}

fn late_days(project: &Project, schedule: Option<&Schedule>, id: TaskId) -> Option<i64> {
    let actual = schedule?.tasks.get(&id)?.finish;
    let planned = project.baseline.as_ref()?.tasks.get(&id)?.finish;
    Some(actual.days_since(planned))
}

fn visible_order(project: &Project, outline: &Outline, collapsed: &std::collections::BTreeSet<TaskId>) -> Vec<(TaskId, usize)> {
    let mut hidden_below: Vec<u32> = Vec::new();
    let mut visible = Vec::with_capacity(project.tasks.len());
    for (row, task) in project.tasks.iter().enumerate() {
        let level = outline.level(row);
        while hidden_below.last().is_some_and(|open| *open >= level) {
            hidden_below.pop();
        }
        let hidden = !hidden_below.is_empty();
        if !hidden {
            visible.push((task.id, row));
            if outline.is_summary(row) && collapsed.contains(&task.id) {
                hidden_below.push(level);
            }
        }
    }
    visible
}

fn expand_ancestors(project: &Project, outline: &Outline, id: TaskId, collapsed: &mut std::collections::BTreeSet<TaskId>) {
    let Some(target) = project.tasks.iter().position(|task| task.id == id) else { return };
    for row in 0..target {
        if outline.is_summary(row)
            && outline.subtree_end(row) > target
            && let Some(task) = project.tasks.get(row)
        {
            collapsed.remove(&task.id);
        }
    }
}

fn timeline_origin(project: &Project, schedule: Option<&Schedule>, today: Option<Date>) -> Date {
    let Some(earliest) = schedule.and_then(|schedule| schedule.tasks.values().map(|dates| dates.start).min()) else { return project.start };
    let far_from_project_start = earliest.days_since(project.start) > 730;
    let near_present = today.is_none_or(|now| earliest.days_since(now).unsigned_abs() <= 730);
    if far_from_project_start && near_present { earliest } else { project.start }
}

fn initials(name: &str) -> String {
    name.split_whitespace().filter_map(|word| word.chars().next()).take(2).collect::<String>().to_uppercase()
}

fn avatar_colour(t: &Tokens, n: usize) -> crate::theme::Colour {
    match n % 3 {
        0 => t.avatar_a,
        1 => t.avatar_b,
        _ => t.avatar_c,
    }
}

fn action_button(ui: &mut egui::Ui, label: &str, enabled: bool, hint: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(crate::tl!(label))).on_hover_text(crate::tl!(hint)).clicked()
}

/// Draw the plan and return row actions. The command execution remains in `App`, so this module
/// never changes the project directly.
pub(crate) fn show(ui: &mut egui::Ui, app: &mut App) -> Vec<Action> {
    let mut actions = Vec::new();
    let t = Tokens::get(ui.ctx());
    let project = &app.session.project;
    let schedule = app.session.schedule.as_ref().ok();
    let state = &mut app.plan;
    let allocations = (project.name.as_ptr() as usize, app.saved.name.as_ptr() as usize);
    if state.open_allocations.is_some_and(|(live, saved)| live != allocations.0 && saved != allocations.1)
        && !app.session.can_undo()
        && !app.session.can_redo()
    {
        state.timeline_positioned = false;
    }
    state.open_allocations = Some(allocations);
    let selection = &mut app.sel;
    let table_w = &mut app.table_w;
    let scroll_y = &mut app.sheet_y;
    let day_w = &mut app.day_w;
    let order: Vec<TaskId> = project.tasks.iter().map(|task| task.id).collect();
    let outline = Outline::of(project);
    if let Some(TimelineRequest::Task(id)) = state.timeline_request.as_ref() {
        expand_ancestors(project, &outline, *id, &mut state.collapsed);
    }
    let visible_order = visible_order(project, &outline, &state.collapsed);
    // A collapsed stage removes its descendants from the working set.  Drop those IDs before
    // computing button state or starting an edit, so hidden rows cannot be changed indirectly.
    let visible_ids: Vec<TaskId> = visible_order.iter().map(|(id, _)| *id).collect();
    selection.prune(&visible_ids, None);
    if state.editing.as_ref().is_some_and(|(id, _, _)| !visible_ids.contains(id)) {
        state.editing = None;
        state.focus_editor = false;
    }
    let rows: HashMap<_, _> = order.iter().copied().enumerate().map(|(row, id)| (id, row)).collect();
    let people = People::new(project, &rows);
    let estimate = rollup_amounts(project, &outline, false);
    let accounting = rollup_amounts(project, &outline, true);
    let progress = project.percent_complete_rollup();
    let columns = columns(project);
    if state.editing.as_ref().is_some_and(|(_, field, _)| !columns.iter().any(|(shown, _, _)| shown == field)) {
        // A hide/undo/redo can remove the field while its editor is still alive.  Cancel that
        // editor rather than committing a value into a cell the owner can no longer see.
        state.editing = None;
        state.focus_editor = false;
    }
    let list_w = list_width(&columns);
    let finish = schedule.map_or(project.start, |s| s.finish);

    egui::Frame::new().fill(t.brand).inner_margin(egui::Margin::symmetric(18, 8)).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(&project.name).strong().size(18.0).color(t.brand_text));
            ui.add_space(12.0);
            ui.label(RichText::new(format!("{} — {}", date_text(project.start), date_text(finish))).color(t.brand_text));
            ui.add_space(12.0);
            ui.label(RichText::new(crate::tl!("Currency")).color(t.brand_text));
            for code in ["EUR", "USD"] {
                let on = project.currency.code.eq_ignore_ascii_case(code);
                let button = egui::Button::new(RichText::new(code).strong().color(if on { t.brand } else { t.brand_text })).fill(if on {
                    t.brand_text
                } else {
                    t.brand
                });
                if ui.add(button).clicked() {
                    actions.push(Action::Currency(code));
                }
            }
        });
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for (view, label) in [
            (crate::View::Plan, "Plan"),
            (crate::View::GanttChart, "All columns"),
            (crate::View::ResourceSheet, "Resource Sheet"),
            (crate::View::ResourceUsage, "Resource Usage"),
        ] {
            let selected = app.view == view;
            if ui.selectable_label(selected, crate::tl!(label)).clicked() {
                actions.push(Action::View(view));
            }
        }
    });
    ui.separator();

    let selected = selection.ids(&order);
    let can = !selected.is_empty();
    ui.horizontal(|ui| {
        if action_button(ui, "Subtask", can, "Select a task first") {
            actions.push(Action::Indent);
        }
        if action_button(ui, "Outdent", can, "Select a task first") {
            actions.push(Action::Outdent);
        }
        if action_button(ui, "Link", selected.len() >= 2, "Select at least two tasks") {
            actions.push(Action::Link);
        }
        if action_button(
            ui,
            "Unlink",
            selected.iter().any(|id| rows.get(id).and_then(|&row| project.tasks.get(row)).is_some_and(|task| !task.preds.is_empty())),
            "Select a linked task",
        ) {
            actions.push(Action::Unlink);
        }
        if action_button(ui, "Delete", can, "Select a task first") {
            actions.push(Action::Delete);
        }
        if action_button(ui, "Undo", app.session.can_undo(), "Nothing to undo") {
            actions.push(Action::Undo);
        }
        if ui.button(crate::tl!("+ Column")).on_hover_text(crate::tl!("Add a text column to the Plan")).clicked() {
            state.column_editor = Some(ColumnEditor { id: None, name: String::new(), confirm_delete: false });
        }
        ui.menu_button(crate::tl!("Columns"), |ui| {
            ui.label(RichText::new(crate::tl!("Plan columns")).strong());
            let mut menu_columns = vec![("ID", true), ("Done", true)];
            menu_columns.extend(COLUMNS.iter().map(|(field, name, _)| (*name, matches!(field, Field::Name | Field::Start | Field::Finish))));
            for (name, mandatory) in menu_columns {
                let Some(column) = PlanColumn::from_name(name) else { continue };
                let mut shown = !project.plan_column_hidden(column);
                let response = ui.add_enabled(!mandatory, egui::Checkbox::new(&mut shown, crate::tl!(name)));
                let response = if mandatory { response.on_disabled_hover_text(crate::tl!("Always shown")) } else { response };
                if response.changed() {
                    let hidden: Vec<String> = PlanColumn::ALL
                        .into_iter()
                        .filter(|candidate| {
                            !candidate.is_mandatory() && if *candidate == column { !shown } else { project.plan_column_hidden(*candidate) }
                        })
                        .map(|candidate| candidate.name().to_owned())
                        .collect();
                    actions.push(Action::PlanColumns(hidden));
                    ui.close();
                }
            }
        });
        if ui.button(crate::tl!("Collapse all")).on_hover_text(crate::tl!("Hide every stage's tasks")).clicked() {
            actions.push(Action::CollapseAll);
        }
        if ui.button(crate::tl!("Expand all")).on_hover_text(crate::tl!("Show every task")).clicked() {
            actions.push(Action::ExpandAll);
        }
        let has_baseline = project.baseline.is_some();
        if ui.button(crate::tl!("Remember the plan")).on_hover_text(crate::tl!("Save the current dates and costs as the original plan")).clicked() {
            if has_baseline {
                state.baseline_confirm = true;
            } else {
                actions.push(Action::RememberBaseline(false));
            }
        }
        if ui.add_enabled(has_baseline, egui::Button::new(crate::tl!("Forget"))).on_hover_text(crate::tl!("Remove the original plan")).clicked() {
            actions.push(Action::ForgetBaseline);
        }
        ui.add_space(12.0);
        ui.label(RichText::new(crate::tl!("Scale")).color(t.text_dim));
        let response = ui.add(egui::Slider::new(day_w, timescale::MIN_DAY_W..=timescale::MAX_DAY_W).show_value(false).trailing_fill(true));
        response.on_hover_text(crate::tl!("Zoom"));
        if ui.add_enabled(app.today.is_some(), egui::Button::new(crate::tl!("Today"))).clicked() {
            state.timeline_request = Some(TimelineRequest::Today);
        }
    });
    // Why the last edit didn't take, where it will be seen.
    if !state.notice.is_empty() {
        ui.label(RichText::new(&state.notice).color(t.warning));
    }
    ui.add_space(4.0);

    let area = ui.available_rect_before_wrap();
    let room = (area.width() - 6.0).max(0.0);
    let half = room / 2.0;
    let left_w = table_w.unwrap_or((list_w + 8.0).min(room * 0.68)).clamp(420.0_f32.min(half), (room - 280.0).max(half));
    let split_x = area.left() + left_w;
    let divider = Rect::from_min_max(pos2(split_x, area.top()), pos2(split_x + 6.0, area.bottom()));
    let left = Rect::from_min_max(area.min, pos2(split_x, area.bottom()));
    let right = Rect::from_min_max(pos2(split_x + 6.0, area.top()), area.max);
    let header_h = timescale::TIER_H * 2.0;

    let list_body = Rect::from_min_max(pos2(left.left(), left.top() + header_h), left.max);
    let mut list_ui = ui.new_child(egui::UiBuilder::new().max_rect(list_body));
    list_ui.set_clip_rect(list_body.intersect(ui.clip_rect()));
    let list_out = egui::ScrollArea::both().id_salt("plan-list").auto_shrink([false, false]).vertical_scroll_offset(*scroll_y).show_viewport(
        &mut list_ui,
        |ui, viewport| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let visible = visible_rows(0.0, viewport, visible_order.len());
            ui.set_min_size(Vec2::new(list_w.max(left_w), PLAN_ROW_H * (visible_order.len() as f32 + 2.0)));
            ui.skip_ahead_auto_ids(visible.start);
            ui.allocate_space(Vec2::new(0.0, visible.start as f32 * PLAN_ROW_H));
            for row in visible.clone() {
                let Some(&(id, original_row)) = visible_order.get(row) else { continue };
                let Some(task) = project.tasks.get(original_row) else { continue };
                let summary = outline.is_summary(original_row);
                let selected = selection.is_selected(id);
                let fill = if selected {
                    t.row_selected
                } else if row % 2 == 1 {
                    t.stripe
                } else {
                    t.surface
                };
                let (row_rect, _) = ui.allocate_exact_size(Vec2::new(list_w.max(left_w), PLAN_ROW_H), Sense::hover());
                ui.painter().rect_filled(row_rect, 0.0, fill);
                let row_response = ui.interact(row_rect, ui.id().with(("plan-row", id)), Sense::click());
                row_response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, (row + 1).to_string()));
                let id_rect = Rect::from_min_size(row_rect.min, Vec2::new(ID_W, PLAN_ROW_H));
                ui.painter().text(
                    id_rect.center(),
                    Align2::CENTER_CENTER,
                    (row + 1).to_string(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    t.text_dim,
                );
                let name_rect = Rect::from_min_size(pos2(row_rect.left() + ID_W + DONE_W, row_rect.top()), Vec2::new(NAME_W, PLAN_ROW_H));
                let indent = outline.level(original_row).saturating_sub(1) as f32 * 16.0;
                let triangle_rect = Rect::from_min_size(name_rect.left_top() + Vec2::new(indent, 0.0), Vec2::new(16.0, PLAN_ROW_H));
                let triangle_response = ui.interact(triangle_rect, ui.id().with(("plan-collapse", id)), Sense::click());
                if summary {
                    draw_triangle(ui.painter(), triangle_rect.center(), state.collapsed.contains(&id), t.text);
                }
                if row_response.clicked() && !triangle_response.clicked() {
                    selection.click(id, &order, ui.input(|i| i.modifiers.shift), ui.input(|i| i.modifiers.command));
                    state.timeline_request = Some(TimelineRequest::Task(id));
                }
                let done_rect = Rect::from_min_size(pos2(row_rect.left() + ID_W, row_rect.top()), Vec2::new(DONE_W, PLAN_ROW_H));
                // A summary is ticked when everything under it is.
                let complete = if summary { progress.get(&id) == Some(&100) } else { task.done };
                let done_response = ui.interact(done_rect, ui.id().with(("plan-done", id)), Sense::click());
                done_response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Checkbox, true, format!("Done {}", task.name)));
                ui.painter().circle_stroke(done_rect.center(), 7.0, Stroke::new(1.5, if complete { t.accent } else { t.border_strong }));
                if complete {
                    ui.painter().circle_filled(done_rect.center(), 5.0, t.accent);
                    ui.painter().text(done_rect.center(), Align2::CENTER_CENTER, "✓", egui::FontId::proportional(9.0), t.surface);
                }
                if done_response.clicked() && !summary {
                    actions.push(Action::Done(id, !task.done));
                    selection.select_only(id);
                    state.timeline_request = Some(TimelineRequest::Task(id));
                }
                let mut x = row_rect.left() + ID_W + DONE_W;
                for (field, _, width) in &columns {
                    let cell_rect = Rect::from_min_size(pos2(x, row_rect.top()), Vec2::new(*width, PLAN_ROW_H));
                    let value = cell_text(project, schedule, original_row, *field, &estimate, &accounting, &progress, &people);
                    let editable = !summary || matches!(field, Field::Name | Field::Resources | Field::Custom(_));
                    let editable = editable && !matches!(field, Field::Estimate | Field::Accounting | Field::PlannedFinish | Field::LateDays)
                        || (!summary && matches!(field, Field::Estimate | Field::Accounting | Field::Percent));
                    let mut response = ui.interact(cell_rect, ui.id().with(("plan-cell", id, *field)), Sense::click());
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &value));
                    if state.editing.as_ref().is_some_and(|(eid, ef, _)| *eid == id && *ef == *field) {
                        let mut edited_text = state.editing.as_ref().map_or_else(String::new, |(_, _, text)| text.clone());
                        let edit = ui.put(cell_rect.shrink(1.0), egui::TextEdit::singleline(&mut edited_text).desired_width(*width - 4.0));
                        if std::mem::take(&mut state.focus_editor) {
                            edit.request_focus();
                            // The old text selected, so that typing replaces it.
                            let mut editor = egui::TextEdit::load_state(ui.ctx(), edit.id).unwrap_or_default();
                            let all =
                                egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(edited_text.chars().count()));
                            editor.cursor.set_char_range(Some(all));
                            editor.store(ui.ctx(), edit.id);
                        }
                        let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
                        if enter || escape || edit.lost_focus() || !edit.has_focus() {
                            let old = state.editing.take();
                            if !escape && let Some((eid, ef, _)) = old {
                                actions.push(Action::Commit(eid, ef, edited_text));
                            }
                        } else if let Some((_, _, text)) = state.editing.as_mut() {
                            *text = edited_text;
                        }
                    } else {
                        let colour = if *field == Field::LateDays && late_days(project, schedule, id).is_some_and(|days| days > 0) {
                            t.overallocated
                        } else if editable {
                            t.text
                        } else {
                            t.text_dim
                        };
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        if *field == Field::Name {
                            let indent = outline.level(original_row).saturating_sub(1) as f32 * 16.0 + if summary { 16.0 } else { 0.0 };
                            let at = cell_rect.left_center() + Vec2::new(5.0 + indent, 0.0);
                            let painter = ui.painter().with_clip_rect(cell_rect.intersect(ui.clip_rect()));
                            painter.text(at, Align2::LEFT_CENTER, &value, font.clone(), colour);
                            if summary {
                                // Heavier: drawn twice, half a point apart.
                                painter.text(at + Vec2::new(0.5, 0.0), Align2::LEFT_CENTER, &value, font, colour);
                            }
                        } else if *field == Field::Resources {
                            draw_people(ui, cell_rect, people.names.get(&id).map(Vec::as_slice).unwrap_or_default(), &t);
                        } else if matches!(*field, Field::Estimate | Field::Accounting | Field::Percent) {
                            ui.painter().text(cell_rect.right_center() - Vec2::new(5.0, 0.0), Align2::RIGHT_CENTER, &value, font, colour);
                        } else {
                            ui.painter().text(cell_rect.left_center() + Vec2::new(5.0, 0.0), Align2::LEFT_CENTER, &value, font, colour);
                        }
                        if selected {
                            ui.painter().rect_stroke(cell_rect.shrink(1.0), 2.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
                        }
                        if summary && matches!(*field, Field::Start | Field::Finish | Field::Estimate | Field::Accounting | Field::Percent) {
                            response = response.on_hover_text(crate::tl!("A summary task is rolled up from its subtasks and cannot be edited"));
                        }
                        if response.clicked() {
                            if let Some((old_id, old_field, old_text)) = state.editing.take() {
                                actions.push(Action::Commit(old_id, old_field, old_text));
                            }
                            selection.click(id, &order, ui.input(|i| i.modifiers.shift), ui.input(|i| i.modifiers.command));
                            state.timeline_request = Some(TimelineRequest::Task(id));
                            if editable {
                                state.editing = Some((id, *field, value));
                                state.focus_editor = true;
                            }
                        }
                    }
                    x += *width;
                    if triangle_response.clicked() {
                        actions.push(Action::ToggleCollapsed(id));
                        break;
                    }
                }
            }
            ui.allocate_space(Vec2::new(0.0, visible_order.len().saturating_sub(visible.end) as f32 * PLAN_ROW_H));
            let add_rect = ui.allocate_exact_size(Vec2::new(left_w, PLAN_ROW_H), Sense::click()).0;
            let add_response = ui.interact(add_rect, ui.id().with("plan-add"), Sense::click());
            ui.painter().text(
                add_rect.left_center() + Vec2::new(ID_W + DONE_W + 5.0, 0.0),
                Align2::LEFT_CENTER,
                crate::tl!("Add new task"),
                egui::TextStyle::Body.resolve(ui.style()),
                t.accent_text,
            );
            if add_response.clicked() {
                actions.push(Action::Add);
            }
            let total_estimate = project.tasks.iter().fold(0i64, |sum, task| sum.saturating_add(task.fixed_cost));
            let total_accounting = project.tasks.iter().fold(0i64, |sum, task| sum.saturating_add(task.accounting));
            let cost_difference = project.baseline.as_ref().map(|baseline| project.total_cost().saturating_sub(baseline.total_cost(project)));
            let difference = cost_difference.map_or_else(String::new, |amount| project.currency.format(amount));
            let difference = if difference.is_empty() {
                String::new()
            } else {
                crate::i18n::fmt(crate::tl!("Cost vs plan: {difference}"), &[("difference", &difference)])
            };
            let mut total_parts = Vec::new();
            if columns.iter().any(|(field, _, _)| *field == Field::Estimate) {
                total_parts
                    .push(crate::i18n::fmt(crate::tl!("Total estimate: {estimate}"), &[("estimate", &project.currency.format(total_estimate))]));
            }
            if columns.iter().any(|(field, _, _)| *field == Field::Accounting) {
                total_parts
                    .push(crate::i18n::fmt(crate::tl!("Accounting: {accounting}"), &[("accounting", &project.currency.format(total_accounting))]));
            }
            total_parts.push(crate::i18n::fmt(crate::tl!("Total with people: {total}"), &[("total", &project.currency.format(people.total_cost))]));
            if !difference.is_empty() {
                total_parts.push(difference);
            }
            let totals = total_parts.join(" · ");
            // As wide as the pane seen, from its top left: the columns may run far past it.
            let totals_rect = ui.allocate_exact_size(Vec2::new(left_w, PLAN_ROW_H * 2.0), Sense::hover()).0;
            let mut totals_ui = ui.new_child(egui::UiBuilder::new().max_rect(totals_rect.shrink(4.0)));
            totals_ui.add(egui::Label::new(RichText::new(totals).strong()).wrap());
        },
    );

    // The table heading is a separate, clipped child.  It follows the body's horizontal offset,
    // but never its vertical offset, so rows cannot paint over it or receive its clicks.
    let list_header = Rect::from_min_size(left.min, Vec2::new(left.width(), header_h));
    ui.painter().rect_filled(list_header, 0.0, t.window);
    let shifted = list_header.translate(Vec2::new(-list_out.state.offset.x, 0.0));
    let mut header_ui = ui.new_child(egui::UiBuilder::new().max_rect(shifted));
    header_ui.set_clip_rect(list_header.intersect(ui.clip_rect()));
    header_ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_sized([ID_W, header_h], egui::Label::new(RichText::new(crate::tl!("ID")).strong()));
        ui.add_sized([DONE_W, header_h], egui::Label::new(RichText::new(crate::tl!("Done")).strong()));
        for (field, label, width) in &columns {
            let mut response = ui.add_sized([*width, header_h], egui::Label::new(RichText::new(crate::tl!(label.as_str())).strong()));
            if let Field::Custom(id) = field {
                response = response.on_hover_text(crate::tl!("Click the header to rename or delete this column"));
                if response.clicked()
                    && let Some(column) = project.custom_columns.iter().find(|column| column.id == *id)
                {
                    state.column_editor = Some(ColumnEditor { id: Some(column.id), name: column.name.clone(), confirm_delete: false });
                }
            }
        }
    });

    let timeline_body = Rect::from_min_max(pos2(right.left(), right.top() + header_h), right.max);
    let mut timeline_ui = ui.new_child(egui::UiBuilder::new().max_rect(timeline_body));
    timeline_ui.set_clip_rect(timeline_body.intersect(ui.clip_rect()));
    let scale = timescale::Scale::for_project(timeline_origin(project, schedule, app.today), *day_w);
    let chart_finish = app.today.map_or(finish, |today| finish.max(today));
    let chart_w = timescale::chart_width(scale, chart_finish, right.width());
    let mut timeline_scroll = egui::ScrollArea::both().id_salt("plan-timeline").auto_shrink([false, false]).vertical_scroll_offset(*scroll_y);
    let requested = state.timeline_request.take();
    let requested_offset = match requested {
        Some(TimelineRequest::Today) => app.today.map(|today| (scale.x(today) - right.width() * 0.25).clamp(0.0, (chart_w - right.width()).max(0.0))),
        Some(TimelineRequest::Task(id)) => schedule
            .and_then(|schedule| task_x_range(project, schedule, &outline, id, scale))
            .map(|range| reveal_offset(range, state.timeline_offset.x, right.width(), chart_w)),
        None => None,
    };
    if let Some(offset) =
        requested_offset.or_else(|| (!state.timeline_positioned).then(|| initial_timeline_offset(project, schedule, app.today, scale, right.width())))
    {
        timeline_scroll = timeline_scroll.horizontal_scroll_offset(offset);
        state.timeline_positioned = true;
    }
    let timeline_out = timeline_scroll.show(&mut timeline_ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let total_h = PLAN_ROW_H * (visible_order.len() as f32 + 3.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(chart_w, total_h), Sense::hover());
        draw_timeline(ui, rect, project, schedule, &outline, &visible_order, &state.collapsed, scale, app.today, &progress, &t)
            .into_iter()
            .for_each(|id| actions.push(Action::ToggleCollapsed(id)));
    });
    #[cfg(test)]
    {
        state.timeline_scroll = Some((timeline_out.id, timeline_out.state.offset));
    }
    state.timeline_offset = timeline_out.state.offset;
    let timeline_header = Rect::from_min_size(right.min, Vec2::new(right.width(), header_h));
    ui.painter().rect_filled(timeline_header, 0.0, t.window);
    let mut timeline_header_ui =
        ui.new_child(egui::UiBuilder::new().max_rect(timeline_header.translate(Vec2::new(-timeline_out.state.offset.x, 0.0))));
    timeline_header_ui.set_clip_rect(timeline_header.intersect(ui.clip_rect()));
    draw_russian_header(
        timeline_header_ui.painter(),
        Rect::from_min_size(timeline_header_ui.min_rect().min, Vec2::new(chart_w, header_h)),
        scale,
        &t,
    );
    let y = if list_out.state.offset.y != *scroll_y { list_out.state.offset.y } else { timeline_out.state.offset.y };
    if (y - *scroll_y).abs() > 0.1 {
        *scroll_y = y;
        ui.ctx().request_repaint();
    }

    let divider_response = ui.interact(divider, ui.id().with("plan-divider"), Sense::click_and_drag());
    if divider_response.dragged()
        && let Some(at) = divider_response.interact_pointer_pos()
    {
        *table_w = Some((at.x - area.left()).clamp(260.0, (room - 180.0).max(260.0)));
    }
    if divider_response.double_clicked() {
        *table_w = None;
    }
    ui.painter().vline(divider.center().x, divider.y_range(), Stroke::new(1.0, if divider_response.hovered() { t.accent } else { t.border_strong }));

    if state.baseline_confirm {
        let mut close = false;
        egui::Window::new(crate::tl!("Remember the plan")).collapsible(false).resizable(false).show(ui.ctx(), |ui| {
            ui.label(crate::tl!("Replace the saved original plan?"));
            ui.horizontal(|ui| {
                if ui.button(crate::tl!("Replace")).clicked() {
                    actions.push(Action::RememberBaseline(true));
                    close = true;
                }
                if ui.button(crate::tl!("Cancel")).clicked() {
                    close = true;
                }
            });
        });
        if close {
            state.baseline_confirm = false;
        }
    }

    if let Some(editor) = state.column_editor.as_mut() {
        let mut close = false;
        let title = if editor.id.is_some() { crate::tl!("Custom Column") } else { crate::tl!("Add Column") };
        egui::Window::new(title).collapsible(false).resizable(false).show(ui.ctx(), |ui| {
            if editor.confirm_delete {
                ui.label(crate::tl!("Delete this column and all its task values?"));
                ui.horizontal(|ui| {
                    if ui.button(crate::tl!("Delete")).clicked() {
                        if let Some(id) = editor.id {
                            actions.push(Action::ColumnDelete(id));
                        }
                        close = true;
                    }
                    if ui.button(crate::tl!("Cancel")).clicked() {
                        close = true;
                    }
                });
            } else {
                let label = ui.label(crate::tl!("Column name"));
                ui.add(egui::TextEdit::singleline(&mut editor.name).desired_width(240.0)).labelled_by(label.id);
                ui.horizontal(|ui| {
                    if ui.button(crate::tl!("Save")).clicked() {
                        actions.push(Action::ColumnSave(editor.id, editor.name.clone()));
                        close = true;
                    }
                    if ui.button(crate::tl!("Cancel")).clicked() {
                        close = true;
                    }
                    if editor.id.is_some() && ui.button(crate::tl!("Delete")).clicked() {
                        editor.confirm_delete = true;
                    }
                });
            }
        });
        if close {
            state.column_editor = None;
        }
    }
    actions
}

fn draw_people(ui: &mut egui::Ui, rect: Rect, people: &[String], t: &Tokens) {
    let painter = ui.painter().with_clip_rect(rect.shrink2(Vec2::new(3.0, 0.0)).intersect(ui.clip_rect()));
    let mut x = rect.left() + 14.0;
    for (i, person) in people.iter().take(3).enumerate() {
        let circle = pos2(x, rect.center().y);
        painter.circle_filled(circle, 10.0, avatar_colour(t, i));
        painter.text(circle, Align2::CENTER_CENTER, initials(person), egui::FontId::proportional(8.0), t.brand_text);
        x += 24.0;
    }
    if let Some(first) = people.first() {
        painter.text(pos2(x, rect.center().y), Align2::LEFT_CENTER, first, egui::TextStyle::Small.resolve(ui.style()), t.text);
    }
}

fn draw_triangle(p: &egui::Painter, center: egui::Pos2, collapsed: bool, colour: crate::theme::Colour) {
    let half = 4.5;
    let points = if collapsed {
        vec![pos2(center.x - 2.0, center.y - half), pos2(center.x - 2.0, center.y + half), pos2(center.x + 4.0, center.y)]
    } else {
        vec![pos2(center.x - half, center.y - 2.0), pos2(center.x + half, center.y - 2.0), pos2(center.x, center.y + 4.0)]
    };
    p.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
}

fn draw_timeline(
    ui: &mut egui::Ui,
    rect: Rect,
    project: &Project,
    schedule: Option<&Schedule>,
    outline: &Outline,
    order: &[(TaskId, usize)],
    collapsed: &std::collections::BTreeSet<TaskId>,
    scale: timescale::Scale,
    today: Option<Date>,
    progress: &std::collections::BTreeMap<TaskId, u8>,
    t: &Tokens,
) -> Option<TaskId> {
    let mut collapse_request = None;
    let p = ui.painter_at(rect);
    let clip = ui.clip_rect().intersect(rect);
    let body_top = rect.top();
    let visible = visible_rows(body_top, clip, order.len());
    let ends = |row: usize| -> Option<crate::chart::Ends> {
        let (_, original_row) = order.get(row)?;
        let task = project.tasks.get(*original_row)?;
        let dates = schedule?.tasks.get(&task.id)?;
        let x0 = rect.left() + timescale::moment_x(scale, &project.calendar, dates.start_at);
        let x1 = rect.left() + timescale::moment_x(scale, &project.calendar, dates.finish_at);
        let (x0, x1) = if task.duration == 0 && !outline.is_summary(*original_row) { (x1 - 7.0, x1 + 7.0) } else { (x0, x1.max(x0 + 2.0)) };
        Some(crate::chart::Ends { x0, x1, y: body_top + (row as f32 + 0.5) * PLAN_ROW_H, critical: dates.critical })
    };
    for (_, x0, _) in timescale::spans(scale, timescale::Unit::Week, clip.left() - rect.left(), clip.right() - rect.left()) {
        // Too many to tell apart when zoomed far out.
        if scale.day_w >= 4.0 {
            p.vline(rect.left() + x0, body_top.max(clip.top())..=clip.bottom(), Stroke::new(1.0, t.border));
        }
    }
    for row in visible.clone() {
        let Some(&(id, original_row)) = order.get(row) else { continue };
        let top = rect.top() + timescale::TIER_H * 2.0 + row as f32 * PLAN_ROW_H;
        let row_rect = Rect::from_min_size(pos2(rect.left(), top), Vec2::new(rect.width(), PLAN_ROW_H));
        p.hline(row_rect.x_range(), row_rect.bottom(), Stroke::new(1.0, t.border));
        let Some(dates) = schedule.and_then(|s| s.tasks.get(&id)) else { continue };
        let summary = outline.is_summary(original_row);
        let x0 = rect.left() + timescale::moment_x(scale, &project.calendar, dates.start_at);
        let x1 = rect.left()
            + timescale::moment_x(scale, &project.calendar, dates.finish_at).max(timescale::moment_x(scale, &project.calendar, dates.start_at) + 2.0);
        let is_milestone = project.tasks.get(original_row).is_some_and(|task| task.duration == 0) && !summary;
        if summary {
            let line = Rect::from_min_max(pos2(x0, row_rect.center().y - 2.0), pos2(x1, row_rect.center().y + 2.0));
            p.rect_filled(line, 2.0, t.bar_plan);
            let done_x = x0 + (x1 - x0) * f32::from(progress.get(&id).copied().unwrap_or(0)) / 100.0;
            if done_x > x0 {
                p.rect_filled(Rect::from_min_max(line.min, pos2(done_x.min(x1), line.max.y)), 2.0, t.bar);
            }
        } else if is_milestone {
            let c = pos2(x1, row_rect.center().y);
            let s = 7.0;
            p.add(egui::Shape::convex_polygon(
                vec![pos2(c.x, c.y - s), pos2(c.x + s, c.y), pos2(c.x, c.y + s), pos2(c.x - s, c.y)],
                t.surface,
                Stroke::new(1.5, t.bar),
            ));
        } else {
            let bar = Rect::from_min_max(pos2(x0, row_rect.top() + 7.0), pos2(x1, row_rect.bottom() - 7.0));
            p.rect_filled(bar, 5.0, t.bar_plan);
            let done_x = x0 + (x1 - x0) * f32::from(progress.get(&id).copied().unwrap_or(0)) / 100.0;
            if done_x > x0 {
                p.rect_filled(Rect::from_min_max(bar.min, pos2(done_x.min(x1), bar.max.y)), 5.0, t.bar);
            }
            p.rect_stroke(bar, 5.0, Stroke::new(1.5, t.bar), egui::StrokeKind::Inside);
        }
        if let Some(base) = project.baseline.as_ref().and_then(|baseline| baseline.tasks.get(&id)) {
            let bx0 = rect.left() + scale.x(base.start);
            let bx1 = (rect.left() + scale.x(base.finish) + scale.day_w).max(bx0 + 2.0);
            let baseline_bar = Rect::from_min_max(pos2(bx0, row_rect.bottom() - 5.0), pos2(bx1, row_rect.bottom() - 2.0));
            p.rect_filled(baseline_bar, 1.0, t.baseline);
        }
        if summary {
            let name_x = rect.left() + 4.0 + outline.level(original_row).saturating_sub(1) as f32 * 16.0;
            let triangle = Rect::from_min_size(pos2(name_x, row_rect.top()), Vec2::new(18.0, PLAN_ROW_H));
            draw_triangle(&p, triangle.center(), collapsed.contains(&id), t.text);
            if ui.interact(triangle, ui.id().with(("timeline-collapse", id)), Sense::click()).clicked() {
                collapse_request = Some(id);
            }
        }
    }
    let mut arrows = 0usize;
    let display_rows: HashMap<_, _> = order.iter().enumerate().map(|(display, (id, _))| (*id, display)).collect();
    'links: for row in visible.clone() {
        let Some(&(_, original_row)) = order.get(row) else { continue };
        let Some(task) = project.tasks.get(original_row) else { continue };
        for link in &task.preds {
            let Some(&pred_row) = display_rows.get(&link.pred) else { continue };
            let (Some(from), Some(to)) = (ends(pred_row), ends(row)) else { continue };
            let path = crate::chart::link_path(link.kind, from, to);
            if path.windows(2).any(|segment| Rect::from_two_pos(segment[0], segment[1]).expand(4.0).intersects(clip)) {
                crate::chart::arrow(&p, path, t.border_strong);
                arrows += 1;
                if arrows >= 4_000 {
                    break 'links;
                }
            }
        }
    }
    if let Some(today) = today {
        let x = rect.left() + scale.x(today);
        if x >= clip.left() && x <= clip.right() {
            p.line_segment([pos2(x, clip.top()), pos2(x, clip.bottom())], Stroke::new(1.0, t.today));
        }
    }
    collapse_request
}

pub(crate) fn draw_russian_header(p: &egui::Painter, rect: Rect, scale: timescale::Scale, t: &Tokens) {
    let clip = p.clip_rect().intersect(rect);
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    for (d, x0, x1) in timescale::spans(scale, timescale::Unit::Month, clip.left() - rect.left(), clip.right() - rect.left()) {
        let (year, month, _) = d.ymd();
        let x0 = rect.left() + x0;
        p.line_segment([pos2(x0, rect.top()), pos2(x0, rect.top() + timescale::TIER_H)], Stroke::new(1.0, t.border));
        let label = format!("{} {}", crate::tl!(months.get(month.saturating_sub(1) as usize).copied().unwrap_or("")), year);
        // A sliver of a month at an edge keeps its line but not its name, which would run over
        // the next one's.
        let at = x0.max(clip.left()) + 4.0;
        if rect.left() + x1 - at >= 52.0 {
            p.text(pos2(at, rect.top() + 9.0), Align2::LEFT_CENTER, label, egui::FontId::proportional(11.0), t.text);
        }
    }
    draw_days(p, rect, scale, t);
    p.line_segment(
        [pos2(clip.left(), rect.top() + timescale::TIER_H * 2.0 - 1.0), pos2(clip.right(), rect.top() + timescale::TIER_H * 2.0 - 1.0)],
        Stroke::new(1.0, t.border),
    );
}

/// The narrowest day that still has room for its own number.
const DAY_NUMBER_W: f32 = 14.0;

/// The second header tier: every day's number when there is room, otherwise the date each week
/// starts on (every few weeks when zoomed far out).
fn draw_days(p: &egui::Painter, rect: Rect, scale: timescale::Scale, t: &Tokens) {
    let clip = p.clip_rect().intersect(rect);
    let (left, right) = (clip.left() - rect.left(), clip.right() - rect.left());
    let top = rect.top() + timescale::TIER_H;
    p.line_segment([pos2(clip.left(), top), pos2(clip.right(), top)], Stroke::new(1.0, t.border));
    let font = egui::FontId::proportional(10.0);
    let middle = top + timescale::TIER_H / 2.0;
    if scale.day_w >= DAY_NUMBER_W {
        for (d, x0, x1) in timescale::spans(scale, timescale::Unit::Day, left, right) {
            let colour = if d.weekday() >= 5 { t.text_dim } else { t.text };
            if d.weekday() == 0 {
                p.line_segment([pos2(rect.left() + x0, top), pos2(rect.left() + x0, rect.bottom())], Stroke::new(1.0, t.border_strong));
            }
            p.text(pos2(rect.left() + (x0 + x1) / 2.0, middle), Align2::CENTER_CENTER, d.ymd().2.to_string(), font.clone(), colour);
        }
        return;
    }
    let week_w = scale.day_w * 7.0;
    let step = (24.0 / week_w).ceil().max(1.0) as i64;
    for (d, x0, _) in timescale::spans(scale, timescale::Unit::Week, left, right) {
        if (d.days_since(Date::EPOCH) / 7).rem_euclid(step) != 0 {
            continue;
        }
        let x = rect.left() + x0;
        p.line_segment([pos2(x, top), pos2(x, rect.bottom())], Stroke::new(1.0, t.border));
        let (_, month, day) = d.ymd();
        let label = if week_w * step as f32 >= 40.0 { format!("{day:02}.{month:02}") } else { day.to_string() };
        p.text(pos2(x + 3.0, middle), Align2::LEFT_CENTER, label, font.clone(), t.text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use projectcraft_engine::{
        Session,
        model::{Constraint, Link, LinkKind},
    };

    fn fixture(count: usize) -> App {
        let mut project = Project::new("Plan render fixture", "2010-01-04".parse().unwrap());
        let work: Date = "2026-12-01".parse().unwrap();
        for row in 0..count {
            let id = project.add_task(format!("Task {row}"), 480).unwrap();
            let task = project.tasks.last_mut().unwrap();
            task.constraint = Constraint::StartNoEarlierThan(work);
            if row > 0 {
                task.preds.push(Link {
                    pred: TaskId(id.0 - 1),
                    kind: LinkKind::SS,
                    lag: 0,
                    lag_unit: projectcraft_engine::model::DurationUnit::Days,
                });
            }
        }
        // Include assignments on every row, so the timing exercises resource and cost indexing.
        let first = project.tasks.first().unwrap().id;
        project.set_resource_names(first, "Planner[50%], Reviewer[25%]").unwrap();
        let crew = project.assignments.clone();
        for task in project.tasks.iter().skip(1) {
            project.assignments.extend(crew.iter().cloned().map(|mut a| {
                a.task = task.id;
                a
            }));
        }
        let mut app = App::new(Session::new(project), None);
        app.today = Some(work);
        app
    }

    fn frame(ctx: &egui::Context, app: &mut App) -> egui::FullOutput {
        let mut output = ctx.run_ui(
            egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(1440.0, 900.0))), ..Default::default() },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let _ = show(ui, app);
                });
            },
        );
        // These headless tests exercise CPU layout/painting, not texture upload. Consume the
        // font atlas delta so epaint does not report an unapplied texture update on drop.
        output.textures_delta.clear();
        output
    }

    #[test]
    fn visible_rows_include_partial_rows_and_clamp_at_bottom() {
        let clip = Rect::from_min_max(pos2(0.0, 100.0), pos2(100.0, 169.0));
        assert_eq!(visible_rows(0.0, clip, 1500), 2..5);
        assert_eq!(visible_rows(-100_000.0, clip, 1500), 1500..1500);
    }

    #[test]
    fn hidden_plan_columns_are_absent_but_mandatory_columns_remain() {
        let mut project = Project::new("Columns", "2026-12-01".parse().unwrap());
        project.hidden_plan_columns =
            projectcraft_engine::model::HiddenPlanColumns::from_names(["% Complete", "Resource Names", "Fixed Cost", "Accounting"]).unwrap();
        let shown: Vec<Field> = columns(&project).into_iter().map(|(field, _, _)| field).collect();
        assert_eq!(shown, vec![Field::Name, Field::Start, Field::Finish]);
        for field in [Field::Name, Field::Start, Field::Finish] {
            assert!(shown.contains(&field));
        }
        for field in [Field::Percent, Field::Resources, Field::Estimate, Field::Accounting] {
            assert!(!shown.contains(&field));
        }
    }

    #[test]
    fn hiding_a_column_cancels_its_pending_editor() {
        let mut app = fixture(1);
        let id = app.session.project.tasks[0].id;
        app.plan.editing = Some((id, Field::Percent, "50".to_owned()));
        app.session.project.hidden_plan_columns = projectcraft_engine::model::HiddenPlanColumns::from_names(["% Complete"]).unwrap();
        let ctx = egui::Context::default();
        let _ = frame(&ctx, &mut app);
        assert!(app.plan.editing.is_none());
        assert!(!app.plan.focus_editor);
    }

    #[test]
    fn indexed_people_and_totals_match_model() {
        let app = fixture(12);
        let project = &app.session.project;
        let rows = project.tasks.iter().enumerate().map(|(row, t)| (t.id, row)).collect();
        let people = People::new(project, &rows);
        for task in &project.tasks {
            assert_eq!(people.text.get(&task.id), Some(&project.resource_names(task.id)));
        }
        assert_eq!(people.total_cost, project.total_cost());
    }

    #[test]
    fn timeline_positions_once_and_repositions_on_reopen() {
        let mut app = fixture(12);
        // Keep enough work on the chart for a stored horizontal offset to be meaningful after
        // the empty project-start years are trimmed from the origin.
        if let Some(task) = app.session.project.tasks.last_mut() {
            task.duration = 480 * 100;
        }
        app.session = Session::new(app.session.project.clone());
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let _ = frame(&ctx, &mut app);
        }
        let (id, offset) = app.plan.timeline_scroll.unwrap();
        assert!(offset.x < 100.0, "a 16-year empty start is trimmed from the chart origin");
        let initial_offset = offset.x;
        let mut scroll = egui::scroll_area::State::load(&ctx, id).unwrap();
        scroll.offset.x = 100.0;
        scroll.store(&ctx, id);
        for _ in 0..3 {
            let _ = frame(&ctx, &mut app);
        }
        assert!((app.plan.timeline_scroll.unwrap().1.x - 100.0).abs() < 1.0);
        app.session.run("task.rename", &serde_json::json!({"id": 1, "name": "Renamed"})).unwrap();
        let _ = frame(&ctx, &mut app);
        assert!((app.plan.timeline_scroll.unwrap().1.x - 100.0).abs() < 1.0);
        app.saved = app.session.project.clone();
        app.session = Session::new(app.session.project.clone());
        let _ = frame(&ctx, &mut app);
        assert!((app.plan.timeline_scroll.unwrap().1.x - initial_offset).abs() < 1.0);
    }

    #[test]
    fn initial_position_uses_nearest_work_outside_plan_and_handles_no_schedule() {
        let app = fixture(1);
        let project = &app.session.project;
        let schedule = app.session.schedule.as_ref().unwrap();
        let scale = timescale::Scale::for_project(project.start, 20.0);
        let now = Some("2030-01-01".parse().unwrap());
        assert!(initial_timeline_offset(project, Some(schedule), now, scale, 500.0) > 10_000.0);
        assert_eq!(initial_timeline_offset(project, None, now, scale, 500.0), 0.0);
    }

    #[test]
    fn task_reveal_only_moves_when_its_bar_is_outside_the_view() {
        assert_eq!(reveal_offset((20.0, 40.0), 0.0, 100.0, 500.0), 0.0);
        assert_eq!(reveal_offset((20.0, 40.0), 30.0, 100.0, 500.0), 20.0);
        assert_eq!(reveal_offset((180.0, 220.0), 0.0, 100.0, 500.0), 120.0);
        assert_eq!(reveal_offset((-20.0, 20.0), 100.0, 100.0, 500.0), 0.0);
    }

    #[test]
    fn collapsed_summaries_hide_only_descendants_and_keep_original_rows() {
        let mut project = Project::new("Outline", "2026-12-01".parse().unwrap());
        let stage = project.add_task("Stage", 0).unwrap();
        let child = project.add_task("Child", 480).unwrap();
        let other = project.add_task("Other", 480).unwrap();
        project.task_mut(stage).unwrap().outline_level = 1;
        project.task_mut(child).unwrap().outline_level = 2;
        project.task_mut(other).unwrap().outline_level = 1;
        let outline = Outline::of(&project);
        let mut collapsed = std::collections::BTreeSet::new();
        assert_eq!(visible_order(&project, &outline, &collapsed), vec![(stage, 0), (child, 1), (other, 2)]);
        collapsed.insert(stage);
        assert_eq!(visible_order(&project, &outline, &collapsed), vec![(stage, 0), (other, 2)]);
        expand_ancestors(&project, &outline, child, &mut collapsed);
        assert!(collapsed.is_empty());
    }

    #[test]
    fn collapsing_a_stage_prunes_hidden_selection_before_actions() {
        let mut project = Project::new("Outline", "2026-12-01".parse().unwrap());
        let stage = project.add_task("Stage", 0).unwrap();
        let child = project.add_task("Child", 480).unwrap();
        let other = project.add_task("Other", 480).unwrap();
        project.task_mut(stage).unwrap().outline_level = 1;
        project.task_mut(child).unwrap().outline_level = 2;
        project.task_mut(other).unwrap().outline_level = 1;
        let outline = Outline::of(&project);
        let collapsed = std::collections::BTreeSet::from([stage]);
        let visible = visible_order(&project, &outline, &collapsed);
        let mut selection = crate::Selection::default();
        selection.select_only(child);
        selection.prune(&visible.iter().map(|(id, _)| *id).collect::<Vec<_>>(), None);
        assert!(selection.ids(&project.tasks.iter().map(|task| task.id).collect::<Vec<_>>()).is_empty());
    }

    #[test]
    fn timeline_origin_skips_a_long_empty_start_but_not_a_distant_plan() {
        let mut project = Project::new("Late plan", "2010-01-04".parse().unwrap());
        let task = project.add_task("Now", 480).unwrap();
        project.task_mut(task).unwrap().constraint = projectcraft_engine::model::Constraint::StartNoEarlierThan("2026-12-01".parse().unwrap());
        let session = Session::new(project.clone());
        let schedule = session.schedule.as_ref().unwrap();
        assert_eq!(timeline_origin(&project, Some(schedule), Some("2026-12-16".parse().unwrap())), "2026-12-01".parse().unwrap());
        assert_eq!(timeline_origin(&project, Some(schedule), Some("2040-01-01".parse().unwrap())), project.start);
    }

    #[test]
    fn renders_1500_tasks_with_bounded_shapes_at_top_middle_and_bottom() {
        let ctx = egui::Context::default();
        let mut app = fixture(1500);
        for row in [0, 700, 1490] {
            app.sheet_y = row as f32 * PLAN_ROW_H;
            for _ in 0..3 {
                let output = frame(&ctx, &mut app);
                assert!(output.shapes.len() < 2500, "offscreen rows must not create shapes: {}", output.shapes.len());
                assert!(!ctx.tessellate(output.shapes, output.pixels_per_point).is_empty());
            }
        }
    }

    /// Run with: cargo test -p projectcraft-ui-egui --release plan::tests::plan_1500_frame_time -- --ignored --nocapture
    /// Includes Plan layout, paint and CPU tessellation; excludes fixture construction, GPU and desktop startup.
    #[test]
    #[ignore = "release-mode frame timing"]
    #[cfg(not(debug_assertions))]
    fn plan_1500_frame_time() {
        let ctx = egui::Context::default();
        let mut app = fixture(1500);
        for _ in 0..10 {
            let _ = frame(&ctx, &mut app);
        }
        let mut timings = Vec::new();
        for step in 0..120 {
            app.sheet_y = (step * 11 % 1470) as f32 * PLAN_ROW_H;
            let start = std::time::Instant::now();
            let output = frame(&ctx, &mut app);
            let _ = std::hint::black_box(ctx.tessellate(output.shapes, output.pixels_per_point));
            timings.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        timings.sort_by(f64::total_cmp);
        eprintln!(
            "Plan 1500 tasks, 120 scrolling frames, layout+paint+tessellation: median={:.3}ms p95={:.3}ms max={:.3}ms",
            timings[60], timings[114], timings[119]
        );
    }
}
