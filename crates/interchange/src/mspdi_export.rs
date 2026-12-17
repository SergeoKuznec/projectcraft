//! Microsoft Project XML (MSPDI) export, by Microsoft's published schema documentation
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/project-element>), in the order
//! its schema (`mspdi_pj12.xsd`) gives each element's children.
//!
//! Supported scheduling fields are written, in exactly the conventions the importer reads
//! ([`crate::mspdi`]), so a file exported and imported again is the same project and exports
//! byte for byte the same:
//!
//! - The project's name (`Title`), start, hours per day and week, days per month, default task
//!   type, whether new tasks are effort-driven, and its currency (`CurrencyCode`,
//!   `CurrencySymbol`, `CurrencyDigits`).
//! - The project calendar (UID 1, `Standard`): its seven weekdays (`DayType` 1 Sunday … 7
//!   Saturday) with their working times, and its exceptions, a run of days with the same times
//!   to an `Exception` (daily, `Type` 1). A `ToTime` of midnight is the end of the day.
//! - Each task with its Unique ID as `UID` and its row as `ID`: name, outline level, duration
//!   (an `xs:duration` of working time, `PT16H0M0S`) in its unit (`DurationFormat` 3 m, 5 h,
//!   7 d, 9 w, 11 mo), task type, effort-driven, fixed cost (a decimal amount of the currency),
//!   constraint and its date, deadline, priority (0 to 1,000), leveling delay (`LevelingDelay`
//!   in tenths of a minute, as MSPDI's other spans and Project Server's `ASSN_LEVELING_DELAY`,
//!   shown in days), and its links (`PredecessorLink`: `Type` 0 FF, 1 FS,
//!   2 SF, 3 SS; `LinkLag` in tenths of a minute; `LagFormat` the lag's unit). ProjectCraft's own
//!   computed Start, Finish, total slack (tenths of a minute), critical, summary, milestone and
//!   cost are written too, for the program that reads the file; the importer recomputes them.
//!   `PercentComplete` holds duration progress, with summaries rolled up from leaf durations.
//! - Each resource with its Unique ID and row: name, type (`Type` 0 material, 1 work; a cost
//!   resource is `IsCostResource`), initials, group, material label, Max Units (`1` is 100%),
//!   rates per hour (per unit of a material's label) and cost per use as decimal amounts, Accrue
//!   At (1 start, 2 end, 3 prorated), and a work resource's own calendar (based on the project
//!   calendar; only the weekdays that differ from it, and its own exceptions).
//! - Each assignment: units (`0.5` is 50%; a material's quantity of its label), work, and a cost
//!   resource's amount as its `Cost`.
//!
//! A material used at a rate (`2 tons/d`) has no field in the published schema: it is written as
//! the quantity it uses over its task, which is how it imports. The task sheet's columns and the
//! assignment units format are views, not part of the plan, and are not written. Custom columns
//! are written as MSPDI ExtendedAttributes; accounting is omitted. Callers can inspect
//! `export_omissions` before exporting.
//!
//! Nothing comes from the clock: the same project and schedule give the same bytes.

use std::collections::HashSet;
use std::fmt::Write as _;

use crate::model::{
    self, AccrueAt, Constraint, CustomColumnId, CustomColumnSource, CustomFieldType, Date, DurationUnit, LinkKind, MINUTES_IN_DAY, Moment, Outline,
    Project, Resource, ResourceCalendar, ResourceType, Schedule, Task, TaskType, Units, WorkingTime, assignment_work,
};
use crate::mspdi::{NAMESPACE, task_guard};

/// The schema version written: Project 2007's, the one Microsoft documents.
const SAVE_VERSION: u32 = 12;
/// The project calendar's Unique ID; resource calendars follow it.
const PROJECT_CALENDAR: u32 = 1;
/// What the importer names a project whose file gives no title.
const UNNAMED: &str = "Imported project";
/// A day's start and end when it has no working time to take them from: 8:00 and 17:00.
const DAY_START: u16 = 8 * 60;
const DAY_END: u16 = 17 * 60;

/// The project as Microsoft Project XML, with `schedule`'s dates when there is one.
pub(crate) fn export(p: &Project, schedule: Option<&Schedule>) -> String {
    let mut w = Writer::default();
    w.out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    let _ = writeln!(w.out, "<Project xmlns=\"{NAMESPACE}\">");
    w.depth = 1;
    project_fields(&mut w, p, schedule);
    custom_fields(&mut w, p);
    preserved_project(&mut w, p);
    calendars(&mut w, p);
    let custom = custom_exports(p);
    tasks(&mut w, p, schedule, &custom);
    resources(&mut w, p);
    assignments(&mut w, p);
    w.out.push_str("</Project>\n");
    w.out
}

/// Builds the file a line an element, two spaces an indent.
#[derive(Default)]
struct Writer {
    out: String,
    depth: usize,
}

impl Writer {
    fn indent(&mut self) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
    }

    fn open(&mut self, name: &str) {
        self.indent();
        let _ = writeln!(self.out, "<{name}>");
        self.depth += 1;
    }

    fn close(&mut self, name: &str) {
        self.depth = self.depth.saturating_sub(1);
        self.indent();
        let _ = writeln!(self.out, "</{name}>");
    }

    /// An element holding `value`, escaped.
    fn field(&mut self, name: &str, value: impl std::fmt::Display) {
        self.indent();
        let _ = write!(self.out, "<{name}>");
        let _ = write!(Escaped(&mut self.out), "{value}");
        let _ = writeln!(self.out, "</{name}>");
    }

    fn flag(&mut self, name: &str, on: bool) {
        self.field(name, u8::from(on));
    }

    fn raw(&mut self, xml: &str) {
        for line in xml.lines().filter(|line| !line.trim().is_empty()) {
            self.indent();
            self.out.push_str(line.trim());
            self.out.push('\n');
        }
    }
}

/// Escapes what is written through it as XML text: `&`, `<`, `>`, quotes, and a carriage return
/// (which a reader would otherwise fold into a line feed); characters XML 1.0 can't hold at all
/// (most control characters, U+FFFE and U+FFFF) are left out.
struct Escaped<'a>(&'a mut String);

impl std::fmt::Write for Escaped<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for c in s.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                '\'' => self.0.push_str("&apos;"),
                '\r' => self.0.push_str("&#13;"),
                '\t' | '\n' => self.0.push(c),
                c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
                c => self.0.push(c),
            }
        }
        Ok(())
    }
}

/// Text as the importer reads it back: trimmed, without characters XML can't hold.
pub(crate) fn text(s: &str) -> String {
    s.chars()
        .filter(|c| !((*c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r')) && *c != '\u{FFFE}' && *c != '\u{FFFF}')
        .collect::<String>()
        .trim()
        .to_owned()
}

/// `2026-11-02T08:00:00`; minute 1440 is the end of the day, `T24:00:00`.
fn date_time(m: Moment) -> String {
    format!("{}T{:02}:{:02}:00", m.date, m.minute / 60, m.minute % 60)
}

/// `08:00:00`; the end of the day is midnight, `00:00:00`, as Project writes it.
fn clock(minute: u16) -> String {
    let m = if minute >= MINUTES_IN_DAY { 0 } else { minute };
    format!("{:02}:{:02}:00", m / 60, m % 60)
}

/// Working minutes as an `xs:duration` in hours and minutes: `PT16H0M0S`, `-PT1H30M0S`.
fn duration(minutes: i64) -> String {
    let sign = if minutes < 0 { "-" } else { "" };
    let m = minutes.unsigned_abs();
    format!("{sign}PT{}H{}M0S", m / 60, m % 60)
}

/// `value` in units of `10^-places` as a decimal: `4237` at 2 places is `42.37`. Trailing zeros
/// of the fraction are kept when `keep`, else dropped with the point (`1.5`, `1`).
fn decimal(value: i64, places: u32, keep: bool) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let v = value.unsigned_abs();
    let scale = 10u64.checked_pow(places).unwrap_or(1);
    let (whole, frac) = (v / scale, v % scale);
    if places == 0 || scale == 1 {
        return format!("{sign}{v}");
    }
    let mut f = format!("{frac:0width$}", width = places as usize);
    if !keep {
        f = f.trim_end_matches('0').to_owned();
    }
    if f.is_empty() { format!("{sign}{whole}") } else { format!("{sign}{whole}.{f}") }
}

/// The `DurationFormat` and `LagFormat` code of a working-time unit.
fn format_code(unit: DurationUnit) -> u8 {
    match unit {
        DurationUnit::Minutes => 3,
        DurationUnit::Hours => 5,
        DurationUnit::Days => 7,
        DurationUnit::Weeks => 9,
        DurationUnit::Months => 11,
    }
}

fn task_type_code(t: TaskType) -> u8 {
    match t {
        TaskType::FixedUnits => 0,
        TaskType::FixedDuration => 1,
        TaskType::FixedWork => 2,
    }
}

/// The first and last working minute of a day of the project calendar (8:00 and 17:00 on a day
/// off), to give a constraint or deadline the time of day Project gives it.
fn day_bounds(p: &Project, d: crate::model::Date) -> (u16, u16) {
    let times = p.calendar.times_on(d);
    (times.first().map_or(DAY_START, |t| t.from), times.last().map_or(DAY_END, |t| t.to))
}

fn project_fields(w: &mut Writer, p: &Project, schedule: Option<&Schedule>) {
    w.field("SaveVersion", SAVE_VERSION);
    let name = text(&p.name);
    w.field("Title", if name.is_empty() { UNNAMED } else { name.as_str() });
    w.flag("ScheduleFromStart", true);
    let (from, _) = day_bounds(p, p.start);
    w.field("StartDate", date_time(Moment { date: p.start, minute: from }));
    if let Some(s) = schedule {
        let (_, to) = day_bounds(p, s.finish);
        w.field("FinishDate", date_time(Moment { date: s.finish, minute: to }));
    }
    w.field("CurrencyDigits", p.currency.digits);
    w.field("CurrencySymbol", &p.currency.symbol);
    w.field("CurrencyCode", &p.currency.code);
    w.field("CalendarUID", PROJECT_CALENDAR);
    w.field("MinutesPerDay", p.options.minutes_per_day);
    w.field("MinutesPerWeek", p.options.minutes_per_week);
    w.field("DaysPerMonth", p.options.days_per_month);
    w.field("DefaultTaskType", task_type_code(p.options.task_type));
    w.flag("NewTasksEffortDriven", p.options.effort_driven);
}

#[derive(Debug, Clone)]
struct ExportCustom {
    column: CustomColumnId,
    source: CustomColumnSource,
}

const TEXT_FIELD_IDS: [u32; 30] = [
    188743731, 188743734, 188743737, 188743740, 188743743, 188743746, 188743747, 188743748, 188743749, 188743750, 188743997, 188743998, 188743999,
    188744000, 188744001, 188744002, 188744003, 188744004, 188744005, 188744006, 188744007, 188744008, 188744009, 188744010, 188744011, 188744012,
    188744013, 188744014, 188744015, 188744016,
];

fn text_field_name(slot: usize) -> String {
    format!("Text{}", slot.saturating_add(1))
}

fn text_slot(name: &str) -> Option<usize> {
    let number = name.strip_prefix("Text")?.parse::<usize>().ok()?;
    (1..=TEXT_FIELD_IDS.len()).contains(&number).then_some(number - 1)
}

fn custom_exports(p: &Project) -> Vec<ExportCustom> {
    let mut occupied_slots = HashSet::new();
    let mut occupied_ids = HashSet::new();
    for column in &p.custom_columns {
        if let Some(source) = &column.source {
            occupied_ids.insert(source.field_id.clone());
            if let Some(slot) = text_slot(&source.field_name) {
                occupied_slots.insert(slot);
            }
            if let Some(slot) = TEXT_FIELD_IDS.iter().position(|id| source.field_id == id.to_string()) {
                occupied_slots.insert(slot);
            }
        }
    }
    let mut out = Vec::new();
    for column in &p.custom_columns {
        let source = match &column.source {
            Some(source) => source.clone(),
            None => {
                let Some(slot) = (0..TEXT_FIELD_IDS.len())
                    .find(|slot| !occupied_slots.contains(slot) && !occupied_ids.contains(&TEXT_FIELD_IDS[*slot].to_string()))
                else {
                    continue;
                };
                occupied_slots.insert(slot);
                occupied_ids.insert(TEXT_FIELD_IDS[slot].to_string());
                CustomColumnSource {
                    field_id: TEXT_FIELD_IDS[slot].to_string(),
                    field_type: CustomFieldType::Text,
                    field_name: text_field_name(slot),
                    alias: Some(column.name.clone()),
                    lookup_values: Vec::new(),
                    duration_format: None,
                }
            }
        };
        out.push(ExportCustom { column: column.id, source });
    }
    out
}

pub(crate) fn custom_field_slots_exhausted(p: &Project) -> bool {
    custom_exports(p).len() < p.custom_columns.len()
}

pub(crate) fn has_invalid_custom_values(p: &Project) -> bool {
    p.custom_columns.iter().any(|column| {
        let Some(source) = column.source.as_ref() else { return false };
        p.tasks.iter().any(|task| {
            let Some(current) = task.custom_values.get(&column.id) else { return false };
            let Some(raw) = task.custom_raw_values.get(&column.id) else { return false };
            if display_raw(raw, source, &p.options) == *current {
                return false;
            }
            match source.field_type {
                CustomFieldType::Date | CustomFieldType::Start | CustomFieldType::Finish => {
                    date_from_display(current).or_else(|| custom_date(current)).is_none()
                }
                CustomFieldType::Flag => !matches!(current.trim().to_ascii_lowercase().as_str(), "yes" | "true" | "1" | "no" | "false" | "0" | ""),
                CustomFieldType::Duration => model::parse_duration(current, &p.options).is_err(),
                CustomFieldType::Cost | CustomFieldType::Number => current.trim().parse::<f64>().ok().filter(|value| value.is_finite()).is_none(),
                CustomFieldType::Text | CustomFieldType::OutlineCode => false,
            }
        })
    })
}

fn field_type_code(kind: CustomFieldType) -> u8 {
    match kind {
        CustomFieldType::Cost => 0,
        CustomFieldType::Date => 1,
        CustomFieldType::Duration => 2,
        CustomFieldType::Finish => 3,
        CustomFieldType::Flag => 4,
        CustomFieldType::Number => 5,
        CustomFieldType::Start => 6,
        CustomFieldType::Text | CustomFieldType::OutlineCode => 7,
    }
}

fn custom_fields(w: &mut Writer, p: &Project) {
    let fields = custom_exports(p);
    if fields.is_empty() {
        return;
    }
    w.open("ExtendedAttributes");
    for field in fields {
        w.open("ExtendedAttribute");
        w.field("FieldID", &field.source.field_id);
        w.field("FieldName", &field.source.field_name);
        w.field("CFType", field_type_code(field.source.field_type));
        if let Some(alias) = field.source.alias.as_deref() {
            w.field("Alias", alias);
        }
        if let Some(format) = field.source.duration_format {
            w.field("DurationFormat", format);
        }
        if !field.source.lookup_values.is_empty() {
            w.open("ValueList");
            for value in &field.source.lookup_values {
                w.open("Value");
                w.field("ID", &value.id);
                w.field("Value", &value.value);
                w.field("Description", &value.description);
                w.close("Value");
            }
            w.close("ValueList");
        }
        w.close("ExtendedAttribute");
    }
    w.close("ExtendedAttributes");
}

fn preserved_project(w: &mut Writer, p: &Project) {
    raw_elements(w, &p.mspdi.project, |_| true);
}

fn raw_elements(w: &mut Writer, object: &model::PreservedObject, keep: impl Fn(&str) -> bool) {
    let mut elements: Vec<&model::PreservedElement> = object.elements.iter().filter(|e| keep(&e.name)).collect();
    elements.sort_by_key(|e| e.order);
    for element in elements {
        w.raw(&element.xml);
    }
}

/// MSPDI's `DayType` of weekday `i` (0 Monday): 1 Sunday … 7 Saturday.
fn day_type(i: usize) -> usize {
    (i + 1) % 7 + 1
}

fn working_times(w: &mut Writer, times: &[WorkingTime]) {
    if times.is_empty() {
        return;
    }
    w.open("WorkingTimes");
    for t in times {
        w.open("WorkingTime");
        w.field("FromTime", clock(t.from));
        w.field("ToTime", clock(t.to));
        w.close("WorkingTime");
    }
    w.close("WorkingTimes");
}

fn weekday(w: &mut Writer, i: usize, times: &[WorkingTime]) {
    w.open("WeekDay");
    w.field("DayType", day_type(i));
    w.flag("DayWorking", !times.is_empty());
    working_times(w, times);
    w.close("WeekDay");
}

/// Exception days as runs of consecutive days with the same times, each an `Exception` from its
/// first day to its last.
fn exceptions<'a>(w: &mut Writer, days: impl Iterator<Item = (crate::model::Date, &'a [WorkingTime])>) {
    let mut runs: Vec<(crate::model::Date, crate::model::Date, u32, &[WorkingTime])> = Vec::new();
    for (d, times) in days {
        match runs.last_mut() {
            Some((_, to, n, t)) if *t == times && to.add_days(1) == Some(d) => {
                *to = d;
                *n = n.saturating_add(1);
            }
            _ => runs.push((d, d, 1, times)),
        }
    }
    if runs.is_empty() {
        return;
    }
    w.open("Exceptions");
    for (from, to, n, times) in runs {
        w.open("Exception");
        w.flag("EnteredByOccurrences", false);
        w.open("TimePeriod");
        w.field("FromDate", date_time(Moment { date: from, minute: 0 }));
        w.field("ToDate", format!("{to}T23:59:00"));
        w.close("TimePeriod");
        w.field("Occurrences", n);
        // Daily, every day of the period.
        w.field("Type", 1);
        w.flag("DayWorking", !times.is_empty());
        working_times(w, times);
        w.close("Exception");
    }
    w.close("Exceptions");
}

/// The resources with a calendar of their own, each with the UID its calendar gets.
fn resource_calendars(p: &Project) -> Vec<(&Resource, u32)> {
    let mut next = PROJECT_CALENDAR.saturating_add(1);
    p.resources
        .iter()
        .filter(|r| r.kind == ResourceType::Work && !own_calendar(p, &r.calendar).is_empty())
        .filter_map(|r| {
            while next != u32::MAX && p.mspdi.calendars.contains_key(&i64::from(next)) {
                next = next.saturating_add(1);
            }
            if next == u32::MAX {
                return None;
            }
            let uid = next;
            next = next.saturating_add(1);
            Some((r, uid))
        })
        .collect()
}

/// A resource calendar as the importer builds it: a weekday with the project's own times follows
/// the project calendar.
fn own_calendar(p: &Project, c: &ResourceCalendar) -> ResourceCalendar {
    let mut c = c.clone();
    for (i, day) in c.week.iter_mut().enumerate() {
        if day.as_deref().is_some_and(|t| t == p.calendar.weekday_times(i)) {
            *day = None;
        }
    }
    c
}

fn calendars(w: &mut Writer, p: &Project) {
    w.open("Calendars");
    w.open("Calendar");
    w.field("UID", PROJECT_CALENDAR);
    w.field("Name", "Standard");
    w.flag("IsBaseCalendar", true);
    w.open("WeekDays");
    // Sunday first, as `DayType` counts.
    for i in [6, 0, 1, 2, 3, 4, 5] {
        weekday(w, i, p.calendar.weekday_times(i));
    }
    w.close("WeekDays");
    if let Some(object) = p.mspdi.calendars.get(&i64::from(PROJECT_CALENDAR)) {
        raw_elements(w, object, |name| name == "WorkWeeks");
    }
    exceptions(w, p.calendar.exceptions.keys().map(|d| (*d, p.calendar.times_on(*d))));
    w.close("Calendar");
    for (uid, object) in &p.mspdi.calendars {
        if *uid != i64::from(PROJECT_CALENDAR)
            && !p.mspdi.resource_calendar_uids.values().any(|source_uid| source_uid == uid)
            && object.elements.iter().any(|e| e.name == "Calendar")
        {
            raw_elements(w, object, |name| name == "Calendar");
        }
    }
    for (r, uid) in resource_calendars(p) {
        let c = own_calendar(p, &r.calendar);
        w.open("Calendar");
        w.field("UID", uid);
        w.field("Name", text(&r.name));
        w.flag("IsBaseCalendar", false);
        w.field("BaseCalendarUID", PROJECT_CALENDAR);
        let days: Vec<(usize, &Vec<WorkingTime>)> =
            [6, 0, 1, 2, 3, 4, 5].into_iter().filter_map(|i| c.week.get(i).and_then(Option::as_ref).map(|t| (i, t))).collect();
        if !days.is_empty() {
            w.open("WeekDays");
            for (i, t) in days {
                weekday(w, i, t);
            }
            w.close("WeekDays");
        }
        if let Some(source_uid) = p.mspdi.resource_calendar_uids.get(&r.id)
            && let Some(object) = p.mspdi.calendars.get(source_uid)
        {
            raw_elements(w, object, |_| true);
        }
        exceptions(w, c.exceptions.iter().map(|(d, t)| (*d, t.as_slice())));
        w.close("Calendar");
    }
    w.close("Calendars");
}

fn link_code(kind: LinkKind) -> u8 {
    match kind {
        LinkKind::FF => 0,
        LinkKind::FS => 1,
        LinkKind::SF => 2,
        LinkKind::SS => 3,
    }
}

/// `ConstraintType` code and date, with the time of day Project gives it: a start constraint at
/// the day's first working minute, a finish constraint at its last.
fn constraint(p: &Project, c: Constraint) -> (u8, Option<Moment>) {
    let at = |d, start: bool| {
        let (from, to) = day_bounds(p, d);
        Some(Moment { date: d, minute: if start { from } else { to } })
    };
    match c {
        Constraint::Asap => (0, None),
        Constraint::AsLateAsPossible => (1, None),
        Constraint::MustStartOn(d) => (2, at(d, true)),
        Constraint::MustFinishOn(d) => (3, at(d, false)),
        Constraint::StartNoEarlierThan(d) => (4, at(d, true)),
        Constraint::StartNoLaterThan(d) => (5, at(d, true)),
        Constraint::FinishNoEarlierThan(d) => (6, at(d, false)),
        Constraint::FinishNoLaterThan(d) => (7, at(d, false)),
    }
}

fn tasks(w: &mut Writer, p: &Project, schedule: Option<&Schedule>, custom: &[ExportCustom]) {
    if p.tasks.is_empty() {
        return;
    }
    let outline = Outline::of(p);
    let costs = p.cost_by_task();
    let progress = p.percent_complete_rollup();
    w.open("Tasks");
    for (row, t) in p.tasks.iter().enumerate() {
        let dates = schedule.and_then(|s| s.tasks.get(&t.id));
        let summary = outline.is_summary(row);
        let preserved = p.mspdi.tasks.get(&t.id);
        let task_edited = preserved
            .is_some_and(|saved| saved.object.guard != task_guard(p, t) || saved.duration != t.duration || saved.duration_unit != t.duration_unit);
        // Computed MSPDI children are valid only while the scheduled result is still the one
        // that came from the imported file.  Checking only the task's inputs misses an edit to a
        // predecessor, calendar or resource that moves this task.
        let computed_ok = preserved.is_none_or(|saved| {
            !task_edited
                && saved.source_start.is_none_or(|start| dates.is_some_and(|d| d.start == start))
                && saved.source_finish.is_none_or(|finish| dates.is_some_and(|d| d.finish == finish))
        });
        let manual_ok = preserved.is_some_and(|saved| saved.manual && !task_edited && computed_ok);
        w.open("Task");
        w.field("UID", t.id.0);
        w.field("ID", row.saturating_add(1));
        w.field("Name", text(&t.name));
        raw_task_elements(w, preserved, &[("Contact", true), ("WBS", true), ("OutlineNumber", true), ("CreateDate", true), ("IsNull", true)]);
        w.field("Type", task_type_code(t.task_type));
        w.field("OutlineLevel", outline.level(row));
        w.field("Priority", t.priority);
        if manual_ok {
            raw_task_elements(w, preserved, &[("Start", true), ("Finish", true)]);
        } else if let Some(d) = dates {
            w.field("Start", date_time(d.start_at));
            w.field("Finish", date_time(d.finish_at));
        }
        w.field("Duration", duration(t.duration));
        w.field("DurationFormat", format_code(t.duration_unit));
        if !manual_ok {
            raw_task_elements(w, preserved, &[("Manual", !preserved.is_some_and(|saved| saved.manual))]);
        } else {
            raw_task_elements(w, preserved, &[("Manual", true)]);
        }
        raw_task_elements(w, preserved, &[("Stop", computed_ok), ("Resume", computed_ok), ("ResumeValid", computed_ok)]);
        w.flag("EffortDriven", t.effort_driven);
        raw_task_elements(w, preserved, &[("Estimated", true), ("Recurring", true), ("OverAllocated", true)]);
        w.flag("Milestone", t.duration == 0 && !summary);
        w.flag("Summary", summary);
        raw_task_elements(
            w,
            preserved,
            &[
                ("EarlyStart", computed_ok),
                ("EarlyFinish", computed_ok),
                ("LateStart", computed_ok),
                ("LateFinish", computed_ok),
                ("StartVariance", computed_ok),
                ("FinishVariance", computed_ok),
                ("WorkVariance", computed_ok),
                ("FreeSlack", computed_ok),
            ],
        );
        if let Some(d) = dates {
            w.flag("Critical", d.critical);
            w.field("TotalSlack", d.slack.saturating_mul(10));
        }
        w.field("FixedCost", decimal(t.fixed_cost, p.currency.digits, true));
        raw_task_elements(w, preserved, &[("FixedCostAccrual", true)]);
        w.field("PercentComplete", progress.get(&t.id).copied().unwrap_or(0));
        raw_task_elements(
            w,
            preserved,
            &[
                ("PercentWorkComplete", true),
                ("PhysicalPercentComplete", true),
                ("EarnedValueMethod", true),
                ("ActualStart", true),
                ("ActualFinish", true),
                ("ActualDuration", true),
                ("ActualCost", true),
                ("ActualWork", true),
                ("ActualOvertimeWork", true),
                ("ActualOvertimeCost", true),
                ("RemainingDuration", true),
                ("RemainingCost", true),
                ("RemainingWork", true),
                ("RemainingOvertimeCost", true),
                ("RemainingOvertimeWork", true),
                ("ACWP", true),
                ("CV", true),
                ("SV", true),
            ],
        );
        w.field("Cost", decimal(costs.get(&t.id).copied().unwrap_or(0), p.currency.digits, true));
        raw_task_elements(w, preserved, &[("CalendarUID", true)]);
        let (code, date) = constraint(p, t.constraint);
        w.field("ConstraintType", code);
        if let Some(m) = date {
            w.field("ConstraintDate", date_time(m));
        }
        if let Some(d) = t.deadline {
            let (_, to) = day_bounds(p, d);
            w.field("Deadline", date_time(Moment { date: d, minute: to }));
        }
        // Tenths of a minute, as MSPDI's other spans; shown in days.
        w.field("LevelingDelay", t.leveling_delay.saturating_mul(10));
        w.field("LevelingDelayFormat", format_code(DurationUnit::Days));
        raw_task_elements(
            w,
            preserved,
            &[
                ("LevelAssignments", true),
                ("LevelingCanSplit", true),
                ("PreLeveledStart", computed_ok),
                ("PreLeveledFinish", computed_ok),
                ("Hyperlink", true),
                ("HyperlinkAddress", true),
                ("HyperlinkSubAddress", true),
                ("IgnoreResourceCalendar", true),
                ("Notes", true),
                ("HideBar", true),
                ("Rollup", true),
                ("BCWS", computed_ok),
                ("BCWP", computed_ok),
            ],
        );
        for l in &t.preds {
            w.open("PredecessorLink");
            w.field("PredecessorUID", l.pred.0);
            w.field("Type", link_code(l.kind));
            w.flag("CrossProject", false);
            w.field("LinkLag", l.lag.saturating_mul(10));
            w.field("LagFormat", format_code(l.lag_unit));
            w.close("PredecessorLink");
        }
        raw_task_elements(w, preserved, &[("ActualWorkProtected", true), ("ActualOvertimeWorkProtected", true)]);
        custom_values(w, p, t, custom);
        baseline(w, p, t, preserved);
        raw_task_elements(
            w,
            preserved,
            &[("EnterpriseExtendedAttribute", true), ("Baseline", true), ("OutlineCode", true), ("TimephasedData", computed_ok)],
        );
        raw_task_remainder(w, preserved, computed_ok);
        w.close("Task");
    }
    w.close("Tasks");
}

fn baseline(w: &mut Writer, p: &Project, task: &Task, preserved: Option<&model::PreservedTask>) {
    let Some(value) = p.baseline.as_ref().and_then(|baseline| baseline.tasks.get(&task.id)).copied() else { return };
    if let Some(saved) = preserved
        && saved.baseline_zero_values == Some(value)
        && let Some(xml) = saved.baseline_zero.as_deref()
    {
        w.raw(xml);
        return;
    }
    w.open("Baseline");
    w.field("Number", 0);
    w.field("Start", date_time(Moment { date: value.start, minute: day_bounds(p, value.start).0 }));
    w.field("Finish", date_time(Moment { date: value.finish, minute: day_bounds(p, value.finish).1 }));
    w.field("Cost", decimal(value.cost, p.currency.digits, true));
    w.close("Baseline");
}

fn raw_task_elements(w: &mut Writer, saved: Option<&model::PreservedTask>, wanted: &[(&str, bool)]) {
    let Some(saved) = saved else { return };
    let mut elements: Vec<&model::PreservedElement> =
        saved.object.elements.iter().filter(|element| wanted.iter().any(|(name, keep)| *keep && *name == element.name)).collect();
    elements.sort_by_key(|element| element.order);
    for element in elements {
        w.raw(&element.xml);
    }
}

fn raw_task_remainder(w: &mut Writer, saved: Option<&model::PreservedTask>, computed_ok: bool) {
    let Some(saved) = saved else { return };
    const KNOWN: &[&str] = &[
        "Manual",
        "Contact",
        "WBS",
        "OutlineNumber",
        "CreateDate",
        "IsNull",
        "Start",
        "Finish",
        "Stop",
        "Resume",
        "ResumeValid",
        "Estimated",
        "Recurring",
        "OverAllocated",
        "EarlyStart",
        "EarlyFinish",
        "LateStart",
        "LateFinish",
        "StartVariance",
        "FinishVariance",
        "WorkVariance",
        "FreeSlack",
        "CalendarUID",
        "LevelAssignments",
        "LevelingCanSplit",
        "PreLeveledStart",
        "PreLeveledFinish",
        "Hyperlink",
        "HyperlinkAddress",
        "HyperlinkSubAddress",
        "IgnoreResourceCalendar",
        "Notes",
        "HideBar",
        "Rollup",
        "BCWS",
        "BCWP",
        "PhysicalPercentComplete",
        "EarnedValueMethod",
        "PercentWorkComplete",
        "ActualStart",
        "ActualFinish",
        "ActualDuration",
        "ActualCost",
        "ActualWork",
        "ActualOvertimeWork",
        "ActualOvertimeCost",
        "RemainingDuration",
        "RemainingCost",
        "RemainingWork",
        "RemainingOvertimeCost",
        "RemainingOvertimeWork",
        "ACWP",
        "CV",
        "SV",
        "ActualWorkProtected",
        "ActualOvertimeWorkProtected",
        "EnterpriseExtendedAttribute",
        "Baseline",
        "OutlineCode",
        "TimephasedData",
        "FixedCostAccrual",
    ];
    let mut elements: Vec<&model::PreservedElement> = saved
        .object
        .elements
        .iter()
        .filter(|element| !KNOWN.contains(&element.name.as_str()) && (computed_ok || !task_computed_name(&element.name)))
        .collect();
    elements.sort_by_key(|element| element.order);
    for element in elements {
        w.raw(&element.xml);
    }
}

fn task_computed_name(name: &str) -> bool {
    matches!(
        name,
        "EarlyStart"
            | "EarlyFinish"
            | "LateStart"
            | "LateFinish"
            | "StartVariance"
            | "FinishVariance"
            | "WorkVariance"
            | "FreeSlack"
            | "TotalSlack"
            | "Critical"
            | "PreLeveledStart"
            | "PreLeveledFinish"
            | "TimephasedData"
            | "Stop"
            | "Resume"
            | "ResumeValid"
    )
}

fn custom_values(w: &mut Writer, p: &Project, task: &Task, fields: &[ExportCustom]) {
    for field in fields {
        let current = task.custom_values.get(&field.column).map(String::as_str);
        let raw = task.custom_raw_values.get(&field.column);
        if current.is_none() && raw.is_none() {
            continue;
        }
        let current = current.unwrap_or_default();
        let unchanged = raw.is_some_and(|raw| display_raw(raw, &field.source, &p.options) == current);
        w.open("ExtendedAttribute");
        w.field("FieldID", &field.source.field_id);
        if unchanged {
            if let Some(raw) = raw {
                if !raw.value.is_empty() {
                    w.field("Value", &raw.value);
                }
                if let Some(value_id) = raw.value_id.as_deref() {
                    w.field("ValueID", value_id);
                }
                if let Some(value_guid) = raw.value_guid.as_deref() {
                    w.field("ValueGUID", value_guid);
                }
                if let Some(format) = raw.duration_format {
                    w.field("DurationFormat", format);
                }
            }
        } else {
            if let Some((value, format)) = edited_value(current, field.source.field_type, field.source.duration_format, &p.options) {
                w.field("Value", value);
                if let Some(format) = format {
                    w.field("DurationFormat", format);
                }
            } else if let Some(raw) = raw {
                if !raw.value.is_empty() {
                    w.field("Value", &raw.value);
                }
                if let Some(value_id) = raw.value_id.as_deref() {
                    w.field("ValueID", value_id);
                }
                if let Some(value_guid) = raw.value_guid.as_deref() {
                    w.field("ValueGUID", value_guid);
                }
                if let Some(format) = raw.duration_format {
                    w.field("DurationFormat", format);
                }
            }
        }
        w.close("ExtendedAttribute");
    }
}

fn display_raw(raw: &model::CustomRawValue, source: &CustomColumnSource, options: &model::Options) -> String {
    let value = raw.value.as_str();
    if let Some(description) = source
        .lookup_values
        .iter()
        .find(|entry| raw.value_id.as_deref() == Some(entry.id.as_str()) || value == entry.value)
        .map(|entry| entry.description.as_str())
    {
        return description.to_owned();
    }
    match source.field_type {
        CustomFieldType::Date | CustomFieldType::Start | CustomFieldType::Finish => custom_date(value).map_or_else(|| value.to_owned(), date_display),
        CustomFieldType::Flag => if value.trim() == "1" || value.trim().eq_ignore_ascii_case("true") { "Yes" } else { "No" }.to_owned(),
        CustomFieldType::Duration => {
            let unit = custom_unit(raw.duration_format.or(source.duration_format));
            crate::mspdi::duration_minutes(value).map_or_else(|| value.to_owned(), |minutes| model::duration_text(minutes, unit, options))
        }
        CustomFieldType::Cost | CustomFieldType::Number | CustomFieldType::Text | CustomFieldType::OutlineCode => value.to_owned(),
    }
}

fn date_display(date: Date) -> String {
    let (year, month, day) = date.ymd();
    format!("{day:02}.{month:02}.{year:04}")
}

fn custom_date(text: &str) -> Option<Date> {
    text.trim().get(..10)?.parse().ok()
}

fn date_from_display(text: &str) -> Option<Date> {
    let mut parts = text.trim().split('.');
    let day = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let year = parts.next()?.parse().ok()?;
    (parts.next().is_none()).then(|| Date::from_ymd(year, month, day)).flatten()
}

fn edited_value(text: &str, kind: CustomFieldType, duration_format: Option<i64>, options: &model::Options) -> Option<(String, Option<i64>)> {
    match kind {
        CustomFieldType::Date | CustomFieldType::Start | CustomFieldType::Finish => {
            let date = date_from_display(text).or_else(|| custom_date(text));
            date.map(|date: Date| (format!("{date}T00:00:00"), None))
        }
        CustomFieldType::Flag => match text.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" | "1" => Some(("1".into(), None)),
            "no" | "false" | "0" | "" => Some(("0".into(), None)),
            _ => None,
        },
        CustomFieldType::Duration => match model::parse_duration(text, options) {
            Ok((minutes, unit)) => Some((duration(minutes), Some(duration_format.unwrap_or(format_code(unit).into())))),
            Err(_) => None,
        },
        CustomFieldType::Cost | CustomFieldType::Number => {
            text.trim().parse::<f64>().ok().filter(|value| value.is_finite()).map(|_| (text.trim().to_owned(), None))
        }
        CustomFieldType::Text | CustomFieldType::OutlineCode => Some((text.to_owned(), None)),
    }
}

fn custom_unit(format: Option<i64>) -> DurationUnit {
    match format.map(|format| if (35..=52).contains(&format) { format - 32 } else { format }) {
        Some(3 | 4) => DurationUnit::Minutes,
        Some(5 | 6) => DurationUnit::Hours,
        Some(9 | 10) => DurationUnit::Weeks,
        Some(11 | 12) => DurationUnit::Months,
        _ => DurationUnit::Days,
    }
}

fn accrue_code(a: AccrueAt) -> u8 {
    match a {
        AccrueAt::Start => 1,
        AccrueAt::End => 2,
        AccrueAt::Prorated => 3,
    }
}

fn resources(w: &mut Writer, p: &Project) {
    if p.resources.is_empty() {
        return;
    }
    let calendars = resource_calendars(p);
    let digits = p.currency.digits;
    w.open("Resources");
    for (row, r) in p.resources.iter().enumerate() {
        w.open("Resource");
        w.field("UID", r.id.0);
        w.field("ID", row.saturating_add(1));
        w.field("Name", text(&r.name));
        w.field("Type", u8::from(r.kind != ResourceType::Material));
        w.field("Initials", text(&r.initials));
        // Kept whatever the type, as the resource keeps it, so switching back loses nothing.
        w.field("MaterialLabel", text(&r.material_label));
        w.field("Group", text(&r.group));
        w.field("MaxUnits", decimal(i64::from(r.max_units), 4, false));
        w.field("AccrueAt", accrue_code(r.accrue_at));
        w.field("StandardRate", decimal(r.standard_rate, digits, true));
        // Per hour, or per unit of a material's label.
        w.field("StandardRateFormat", if r.kind == ResourceType::Material { 8 } else { 2 });
        w.field("OvertimeRate", decimal(r.overtime_rate, digits, true));
        w.field("OvertimeRateFormat", 2);
        w.field("CostPerUse", decimal(r.cost_per_use, digits, true));
        if let Some((_, uid)) = calendars.iter().find(|(c, _)| c.id == r.id) {
            w.field("CalendarUID", uid);
        }
        w.flag("IsCostResource", r.kind == ResourceType::Cost);
        if let Some(object) = p.mspdi.resources.get(&r.id)
            && object.guard == crate::mspdi::resource_guard(r)
        {
            raw_elements(w, object, |name| name != "CalendarUID");
        }
        w.close("Resource");
    }
    w.close("Resources");
}

fn assignments(w: &mut Writer, p: &Project) {
    if p.assignments.is_empty() {
        return;
    }
    let digits = p.currency.digits;
    let mut used_preserved = HashSet::new();
    let mut used_uids = HashSet::new();
    let mut next_uid = 1u32;
    w.open("Assignments");
    for a in &p.assignments {
        let duration = p.task(a.task).map_or(0, |t| t.duration);
        let prefix = format!("{}/{}", a.task.0, a.resource.0);
        let preserved_key = p
            .mspdi
            .assignments
            .iter()
            .find(|(key, object)| {
                (key.as_str() == prefix || key.strip_prefix(&format!("{prefix}/")).is_some())
                    && !used_preserved.contains(key.as_str())
                    && object.guard == vec![crate::mspdi::assignment_guard(a)]
            })
            .map(|(key, _)| key.clone());
        if let Some(key) = &preserved_key {
            used_preserved.insert(key.clone());
        }
        let preserved = preserved_key.as_ref().and_then(|key| p.mspdi.assignments.get(key));
        let unchanged = preserved.is_some_and(|object| object.guard == vec![crate::mspdi::assignment_guard(a)]);
        let source_uid = preserved
            .and_then(|object| object.elements.iter().find(|element| element.name == "UID"))
            .and_then(|element| element.xml.strip_prefix("<UID>")?.strip_suffix("</UID>")?.trim().parse::<u32>().ok());
        let uid = source_uid.filter(|uid| *uid > 0 && used_uids.insert(*uid)).unwrap_or_else(|| {
            while used_uids.contains(&next_uid) {
                next_uid = next_uid.saturating_add(1);
            }
            let uid = next_uid;
            used_uids.insert(uid);
            next_uid = next_uid.saturating_add(1);
            uid
        });
        w.open("Assignment");
        w.field("UID", uid);
        w.field("TaskUID", a.task.0);
        w.field("ResourceUID", a.resource.0);
        w.field("Cost", decimal(p.assignment_cost(a), digits, true));
        match a.units {
            Units::Work(u) => {
                w.field("Units", decimal(i64::from(u), 4, false));
                w.field("Work", self::duration(a.work.max(0)));
            }
            Units::Fixed(_) | Units::Rate { .. } => {
                let q = match assignment_work(a, duration, &p.options) {
                    crate::model::AssignmentWork::Quantity(q) => q,
                    _ => 0,
                };
                w.field("Units", decimal(q, 2, false));
            }
            Units::Cost(_) => {}
        }
        if let Some(object) = preserved
            && unchanged
        {
            raw_elements(w, object, |name| name != "UID" && (name != "TimephasedData" || assignment_task_is_unchanged(p, a.task)));
        }
        w.close("Assignment");
    }
    w.close("Assignments");
}

fn assignment_task_is_unchanged(p: &Project, task_id: crate::model::TaskId) -> bool {
    let Ok(task) = p.task(task_id) else { return false };
    let Some(saved) = p.mspdi.tasks.get(&task_id) else { return true };
    saved.object.guard == crate::mspdi::task_guard(p, task) && saved.duration == task.duration && saved.duration_unit == task.duration_unit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_are_exact() {
        assert_eq!(decimal(4237, 2, true), "42.37");
        assert_eq!(decimal(1500, 2, true), "15.00");
        assert_eq!(decimal(5, 2, true), "0.05");
        assert_eq!(decimal(-5, 2, true), "-0.05");
        assert_eq!(decimal(7, 0, true), "7");
        assert_eq!(decimal(10_000, 4, false), "1");
        assert_eq!(decimal(5_000, 4, false), "0.5");
        assert_eq!(decimal(12_345, 4, false), "1.2345");
        assert_eq!(decimal(i64::MIN, 2, true), "-92233720368547758.08");
    }

    #[test]
    fn durations_and_times_are_written_as_the_importer_reads_them() {
        assert_eq!(duration(960), "PT16H0M0S");
        assert_eq!(duration(90), "PT1H30M0S");
        assert_eq!(duration(-90), "-PT1H30M0S");
        for m in [0, 1, 59, 960, 1_000_000_000] {
            assert_eq!(crate::mspdi::duration_minutes(&duration(m)), Some(m));
        }
        assert_eq!(clock(480), "08:00:00");
        assert_eq!(clock(1440), "00:00:00");
        assert_eq!(day_type(0), 2, "Monday");
        assert_eq!(day_type(6), 1, "Sunday");
    }

    #[test]
    fn text_is_escaped_and_cleaned() {
        let mut s = String::new();
        let _ = write!(Escaped(&mut s), "a<b>&\"c'\r\n\t\u{1}\u{FFFF}é");
        assert_eq!(s, "a&lt;b&gt;&amp;&quot;c&apos;&#13;\n\té");
        assert_eq!(text("  Dig \u{7} "), "Dig");
    }
}
