//! Critical-path scheduling: a forward pass for the early dates, a backward pass for the late
//! dates, slack as the difference. Times are offsets in working minutes from the first working
//! minute on or after the project start, counted on the plan's working time (the project calendar,
//! with any resource calendar's time outside it added: see [`Crews`]); at the end each is turned
//! into a [`Moment`] (a date and a minute of the day) through it. Durations, lags and slack are
//! working minutes; lags and slack count on the project calendar. Integer arithmetic only. A late
//! start before the early one only by time outside the project calendar (a Saturday morning a
//! resource works) is no slack, so the late dates are then never before the early ones.
//!
//! Constraints: Start No Earlier Than raises the early start to its date, Finish No Earlier Than
//! the early finish (ES = max(ES, CD), EF = max(EF, CD)). A constraint date is a day: a start type
//! means the start of that day's working time, a finish type its end. On a non-working day that is
//! the start of the next working day for a start type and the end of the previous one for a finish
//! type.
//!
//! Hard constraints win over links, Project's default "Tasks will always honor their constraint
//! dates". Per Microsoft's definitions
//! (https://learn.microsoft.com/en-us/office/troubleshoot/project/definition-of-project-constraints):
//! Start No Later Than sets LS = CD if CD < LS, Finish No Later Than LF = CD if CD < LF; Must Start
//! On sets ES, LS and the scheduled start to CD, Must Finish On EF, LF and the scheduled finish.
//! A task whose links would take it past an SNLT or FNLT date is held at the date; its early start
//! stays where the links put it, so its slack (LS − ES) goes negative. The late dates carry the cap
//! back to its predecessors, so their slack goes negative too. Either way the task is flagged
//! ([`TaskDates::constraint_conflict`]) on every run.
//!
//! A milestone is a moment, not a day: at the end of a working day (after a finish-to-start link,
//! on its predecessor's finish date) or at the start of one (constrained to start on a date, on
//! that date). The end of one working day and the start of the next are the same working minute
//! offset; which side it is decides the moment. A task finish-to-finish after a milestone at the
//! start of a day finishes at that moment too, never at the end of the day before. See [`moments`].
//!
//! A deadline is not a constraint: it never moves a task, but caps its late finish
//! (LF = min(LF, deadline)), so slack counts from the deadline when that is earlier, and a finish
//! after it gives negative slack that the late dates carry back to the predecessors, as Microsoft's
//! Deadline field and "Show slack" pages describe. A deadline is the end of its day's working
//! time; on a non-working day, the end of the previous working day. The task is flagged ([`TaskDates::deadline_missed`]) when it finishes
//! after the deadline. On a summary, the cap reaches every subtask.
//!
//! Summary tasks ([`Outline`]) are rolled up, not scheduled: a summary starts at its earliest
//! subtask's start and finishes at its latest subtask's finish, and its duration is the working
//! time between. Each subtask comes before its summary in [`order`], so a summary's dates are
//! known before its successors are scheduled. The roll-up steps are marked "Roll-up".
//!
//! A summary's own links and constraint (Project allows both:
//! https://learn.microsoft.com/en-us/archive/technet-wiki/29569.ms-project-linking-andor-assigning-resources-to-summary-tasks)
//! give it a **hold**: the earliest any of its subtasks may start, worked out as for a task (links,
//! then the constraint) and never earlier than its own summary's hold. One forward pass does it:
//! the hold is a node of its own in [`order`], after the summary's predecessors and before its
//! subtasks. A subtask held later than its own links is driven by [`Driver::ParentSummary`]. In
//! the backward pass a summary's late start and finish (from its subtasks) bound its predecessors,
//! and a hard constraint on a summary caps the late finish of every subtask. A link between a
//! summary and one of its own subtasks is a loop through the outline, so [`order`] refuses it.
//!
//! A finish-type link or constraint on a summary (FF, SF, Finish No Earlier/Later Than, Must
//! Finish On) is about the summary's finish, which its subtasks set, so the hold is searched for:
//! the earliest hold at which the summary finishes on or after the date (for Finish No Later Than,
//! the latest at which it finishes by it), trying a hold by scheduling the summary's subtasks again
//! from it. A later hold never makes the finish earlier, and moves it at most a minute per minute, so a
//! few tries land on the date exactly, even when a subtask's own link or constraint makes the span
//! depend on the hold. The search is bounded (see `HOLD_STEPS`).
//!
//! As Late As Possible, per Microsoft's definition (ES = calculated LS): the task is scheduled as
//! late as it can without delaying its successors or the project finish. The rule here:
//! 1. One forward and one backward pass with every As Late As Possible task as soon as possible
//!    give each one its late start, which doesn't depend on its own early dates (only on its
//!    successors' late dates, its deadline and the project finish).
//! 2. Another forward pass holds each such task at that late start (never before where its links
//!    put it); its successors follow from there, so it uses up their slack too (as in Project, a
//!    successor of an As Late As Possible task can become critical).
//! 3. A summary starts with its earliest subtask, and the late dates take a summary's late start
//!    as its late finish less its span, which doesn't hold a subtask that moves. So for these
//!    holds a subtask may also start no later than its summaries' start-to-start and
//!    start-to-finish successors let the summary start (its start cap, see `backward`), and its
//!    predecessors are bound by that. Moving a subtask can change its summary's span, so the
//!    holds are worked out again from the new dates until they settle, a few rounds at most
//!    (`ALAP_ROUNDS`).
//! 4. A last backward pass gives the late dates shown. The task's early start for slack is where
//!    it is held, so its slack is 0 unless something holds it before its late start (its start
//!    cap) or its links hold it after (negative, as for any task).
//! 5. Last resort: if the holds would still make the project finish later (a finish-type link
//!    into a summary holds all its subtasks, so one moved subtask can move the others), they give
//!    way and the plan is scheduled as soon as possible, the same on every run.
//!
//! Plans with no As Late As Possible task make one pass each way, as before.
//!
//! Worked example (Monday 2026-01-05, 8-hour days): A (5d) alone sets the finish, Friday 9th. B
//! (1d, As Late As Possible) is linked to C (2d), B → C. Backward: C's late start is Thursday, so
//! B's late finish is Wednesday evening and its late start Wednesday. B is held there, Wednesday;
//! C follows it, Thursday to Friday, with no slack left. A deadline caps the late finish, so an
//! As Late As Possible task finishes on its deadline when that is earlier. A levelling delay puts
//! it off from its late start. On a summary the constraint holds nothing (its subtasks keep their
//! own constraints), and a summary over As Late As Possible subtasks rolls up where they end up.
//!
//! ponytail: schedules forward from the project start, with no actual progress and no resource
//! levelling; each is its own step on the roadmap. A Must Start On before the project start is
//! held at the project start.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use crate::resource_calendar::{Counted, OnProject, ResView, Work, count_to, counts_to, moment_at, moment_from, plan_time};
use crate::{Constraint, Date, LinkKind, MAX_MINUTES, ModelError, Outline, Project, ResourceId, Task, TaskId, Units};

/// A point in time on the calendar: a date and a minute of that day (0 is midnight, 1440 the
/// midnight after). A task starts at the start of a working minute and finishes at the end of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Moment {
    pub date: Date,
    pub minute: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskDates {
    /// The day of [`TaskDates::start_at`].
    pub start: Date,
    /// The last working day of the task, the day of [`TaskDates::finish_at`]; the start for a milestone.
    pub finish: Date,
    /// When it starts: the start of its first working minute (a milestone: its moment).
    pub start_at: Moment,
    /// When it finishes: the end of its last working minute (a milestone: its moment).
    pub finish_at: Moment,
    pub late_start: Date,
    pub late_finish: Date,
    /// Total slack in working minutes.
    pub slack: i64,
    pub critical: bool,
    /// A link can't be honoured because a hard constraint holds the task earlier: show a warning.
    pub constraint_conflict: bool,
    /// It finishes after its deadline: show the missed-deadline indicator.
    pub deadline_missed: bool,
    /// What set the start.
    pub driver: Driver,
}

/// What drove a task's start: the scheduler's answer to "why this date?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// Nothing later: it starts at the project start.
    ProjectStart,
    /// The link from this predecessor (by Unique ID); the first in the list when several tie.
    Link(TaskId),
    /// Its constraint: a Start/Finish No Earlier Than date later than the links, a No Later Than
    /// date holding it earlier, or a Must Start/Finish On date.
    Constraint,
    /// The hold of a summary it sits in (by Unique ID): the summary whose own link or constraint
    /// allows no earlier start, the innermost when several tie.
    ParentSummary(TaskId),
    /// Its levelling delay ([`crate::Task::leveling_delay`]) put it off from where its links and
    /// constraint allow.
    LevelingDelay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub tasks: HashMap<TaskId, TaskDates>,
    pub finish: Date,
    /// Each summary task's duration in working minutes, rolled up from its subtasks.
    pub rolled_up: BTreeMap<TaskId, i64>,
    /// When each work assignment of a task worked on its resources' calendars starts and
    /// finishes. Other tasks' assignments run from the task's start for their own duration on the
    /// project calendar, so they aren't listed.
    pub assignments: BTreeMap<(TaskId, ResourceId), (Moment, Moment)>,
}

/// The outline as the scheduler uses it: each row's direct subtasks, its summary, and where its
/// subtree ends.
struct Tree {
    kids: Vec<Vec<usize>>,
    parent: Vec<Option<usize>>,
    outline: Outline,
}

impl Tree {
    fn of(p: &Project) -> Tree {
        let outline = Outline::of(p);
        let kids = outline.children();
        let mut parent = vec![None; kids.len()];
        for (s, ks) in kids.iter().enumerate() {
            for &k in ks {
                if let Some(x) = parent.get_mut(k) {
                    *x = Some(s);
                }
            }
        }
        Tree { kids, parent, outline }
    }

    fn summary(&self, i: usize) -> Option<&[usize]> {
        self.kids.get(i).map(Vec::as_slice).filter(|k| !k.is_empty())
    }

    fn parent(&self, i: usize) -> Option<usize> {
        self.parent.get(i).copied().flatten()
    }

    /// The rows below a summary that aren't summaries themselves, at any depth.
    fn leaves(&self, s: usize) -> impl Iterator<Item = usize> + '_ {
        (s + 1..self.outline.subtree_end(s)).filter(|&r| self.summary(r).is_none())
    }
}

/// Nodes in an order where every predecessor comes before its successors and every subtask before
/// its summary. Nodes `0..n` are the tasks (by row); node `n + s` is summary `s`'s hold. A
/// summary's predecessors come before its hold, its own summary's hold before its hold, and its
/// hold before each of its subtasks.
pub(crate) fn order(p: &Project) -> Result<Vec<usize>, ModelError> {
    order_with(p, &Tree::of(p))
}

fn order_with(p: &Project, tree: &Tree) -> Result<Vec<usize>, ModelError> {
    let n = p.tasks.len();
    let index: HashMap<TaskId, usize> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let mut waiting = vec![0usize; 2 * n];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); 2 * n];
    let mut edge = |from: usize, to: usize| {
        if let (Some(w), Some(s)) = (waiting.get_mut(to), succs.get_mut(from)) {
            *w += 1;
            s.push(to);
        }
    };
    for (i, t) in p.tasks.iter().enumerate() {
        let kids = tree.summary(i);
        for l in &t.preds {
            if let Some(&j) = index.get(&l.pred) {
                // A summary's predecessors feed its hold.
                edge(j, if kids.is_some() { n + i } else { i });
            }
        }
        if let Some(kids) = kids {
            if let Some(up) = tree.parent(i) {
                edge(n + up, n + i);
            }
            for &k in kids {
                // Roll-up: a summary waits for its subtasks. Its hold comes before them.
                edge(k, i);
                edge(n + i, k);
            }
        }
    }
    let mut ready: Vec<usize> = (0..2 * n).filter(|&i| waiting.get(i) == Some(&0)).rev().collect();
    let mut out = Vec::with_capacity(2 * n);
    while let Some(i) = ready.pop() {
        out.push(i);
        for &s in succs.get(i).into_iter().flatten() {
            if let Some(w) = waiting.get_mut(s) {
                *w -= 1;
                if *w == 0 {
                    ready.push(s);
                }
            }
        }
    }
    if out.len() == 2 * n {
        return Ok(out);
    }
    let stuck = (0..2 * n)
        .find(|i| waiting.get(*i).is_some_and(|w| *w > 0))
        .and_then(|i| p.tasks.get(i.checked_sub(n).unwrap_or(i)))
        .map_or(TaskId(0), |t| t.id);
    Err(ModelError::Cycle(stuck))
}

/// Each constraint and deadline date's offsets, worked out once from the calendar: the passes
/// (and the finish-type hold searches, which run them many times) only look them up. With the
/// lags, worked on the project calendar.
struct Days<'a> {
    /// The project start: a date before it is offset 0.
    start: Date,
    /// Date on or after the start → (start of its working time, end of its working time).
    at: HashMap<Date, (i64, i64)>,
    lags: Lags<'a>,
}

impl<'a> Days<'a> {
    /// Counted on `lags.line`, the plan's working time indexed once, so each date costs a binary
    /// search however many exceptions the calendar has.
    fn of(p: &Project, lags: Lags<'a>) -> Days<'a> {
        let mut at = HashMap::new();
        for cd in p.tasks.iter().flat_map(|t| t.constraint.date().into_iter().chain(t.deadline)).filter(|cd| *cd >= p.start) {
            at.entry(cd).or_insert_with(|| {
                let start = lags.line.minutes_between(p.start, cd);
                (start, start + lags.line.cal.minutes_on(cd))
            });
        }
        Days { start: p.start, at, lags }
    }
}

/// The line the scheduler counts offsets on: the plan's working time ([`plan_time`]), and the
/// project calendar when that is something else (a resource works outside the project's working
/// time). Lags are working time on the project calendar, as durations of tasks without resources.
#[derive(Clone, Copy)]
struct Lags<'a> {
    r: Date,
    line: &'a Counted<'a>,
    /// The project calendar, when it isn't the line.
    project: Option<&'a Counted<'a>>,
}

impl Lags<'_> {
    /// The offset `lag` working minutes of the project calendar after the point at offset `off`:
    /// a finish (the end of the working minute before) when `finish`, else a start. On the
    /// project calendar's own line, `off + lag`.
    /// Where it lands is the earliest moment that far on (the end of the working minute before):
    /// a successor's earliest start or finish.
    fn after(&self, off: i64, lag: i64, finish: bool) -> i64 {
        self.shift(off, lag, finish, false)
    }

    /// The offset `lag` working minutes of the project calendar before the point at offset `off`,
    /// landing on the latest moment that far back (the start of the next working minute): a
    /// predecessor's latest finish.
    fn before(&self, off: i64, lag: i64, finish: bool) -> i64 {
        self.shift(off, lag.saturating_neg(), finish, true)
    }

    fn shift(&self, off: i64, lag: i64, finish: bool, late: bool) -> i64 {
        let Some(pc) = self.project.filter(|_| lag != 0) else { return off.saturating_add(lag) };
        let Some(from) = moment_at(self.line, self.r, off, !(finish && off > 0)) else { return off.saturating_add(lag) };
        let k = count_to(pc, self.r, from).saturating_add(lag);
        if k <= 0 {
            return k;
        }
        moment_at(pc, self.r, k, late).map_or(off.saturating_add(lag), |m| count_to(self.line, self.r, m))
    }
}

/// The offset of the start of `cd`'s working time (on a day off, the next working day's): where a
/// task constrained to start on `cd` begins. Before the project start, 0.
fn start_offset(o: &Days, cd: Date) -> i64 {
    if cd <= o.start { 0 } else { o.at.get(&cd).map_or(0, |x| x.0) }
}

/// The offset of the end of `cd`'s working time (on a day off, the previous working day's): where
/// a task constrained to finish on `cd` ends. Before the project start, 0.
fn finish_offset(o: &Days, cd: Date) -> i64 {
    if cd < o.start { 0 } else { o.at.get(&cd).map_or(0, |x| x.1) }
}

/// The early dates from one forward pass, by row.
struct Forward {
    es: Vec<i64>,
    ef: Vec<i64>,
    /// Early start for slack: where the links put the task before a hard constraint held it.
    early: Vec<i64>,
    conflict: Vec<bool>,
    driver: Vec<Driver>,
    /// Where it is held to start: a task on its resources' calendars is worked from here.
    held: Vec<i64>,
}

/// Where a task's links put its start, and which link did it. `back` is where it starts to finish
/// at an offset: the offset less its duration, or worked back on its resources' calendars.
fn link_start(t: &Task, o: &Days, index: &HashMap<TaskId, usize>, es: &[i64], ef: &[i64], back: &impl Fn(i64) -> i64) -> (i64, Driver) {
    let mut start = 0i64;
    let mut why = Driver::ProjectStart;
    for l in &t.preds {
        let Some(&j) = index.get(&l.pred) else { continue };
        let (pes, pef) = (es.get(j).copied().unwrap_or(0), ef.get(j).copied().unwrap_or(0));
        let lag = l.lag.clamp(-MAX_MINUTES, MAX_MINUTES);
        let s = match l.kind {
            LinkKind::FS => o.lags.after(pef, lag, true),
            LinkKind::SS => o.lags.after(pes, lag, false),
            LinkKind::FF => back(o.lags.after(pef, lag, true)),
            LinkKind::SF => back(o.lags.after(pes, lag, false)),
        };
        if s > start || (s == start && why == Driver::ProjectStart) {
            (start, why) = (s, Driver::Link(l.pred));
        }
    }
    (start, why)
}

/// What a constraint makes of a start the links put at `start` (driven by `why`), for a task that
/// starts at `back(f)` to finish at `f`: the start it is held at, its early start for slack, what
/// drove it, and whether a link can't be honoured.
///
/// A levelling delay (`delay`, working minutes of the project calendar) puts the start off from
/// there, before a No Later Than date caps it; Must Start/Finish On ignore it.
///
/// `late` is an As Late As Possible task's late start, once the first passes have worked it out:
/// it is held there, or where its links put it if that is later, and that is its early start too.
fn constrain(
    o: &Days,
    c: Constraint,
    start: i64,
    why: Driver,
    back: &impl Fn(i64) -> i64,
    delay: i64,
    late: Option<i64>,
) -> (i64, i64, Driver, bool) {
    // Where the links (and a No Earlier Than date, or an As Late As Possible task's late start)
    // put it, and any levelling delay; then what a hard constraint makes of it.
    let natural = match c {
        Constraint::StartNoEarlierThan(cd) => start.max(start_offset(o, cd)),
        Constraint::FinishNoEarlierThan(cd) => start.max(back(finish_offset(o, cd))),
        Constraint::AsLateAsPossible => late.map_or(start, |ls| start.max(ls)),
        _ => start,
    };
    let undelayed = natural;
    let natural = if delay > 0 { o.lags.after(natural, delay.min(MAX_MINUTES), false) } else { natural };
    let must = matches!(c, Constraint::MustStartOn(_) | Constraint::MustFinishOn(_));
    let held = match c {
        Constraint::StartNoLaterThan(cd) => natural.min(start_offset(o, cd)),
        Constraint::FinishNoLaterThan(cd) => natural.min(back(finish_offset(o, cd))),
        Constraint::MustStartOn(cd) => start_offset(o, cd),
        Constraint::MustFinishOn(cd) => back(finish_offset(o, cd)),
        _ => natural,
    }
    .max(0);
    let why = if held != natural || must {
        Driver::Constraint
    } else if natural > undelayed {
        Driver::LevelingDelay
    } else if undelayed > start {
        Driver::Constraint
    } else {
        why
    };
    // Must Start/Finish On set the early dates too (ES = CD); the No Later Than types leave them.
    let soft_early = if must { held } else { natural };
    (held, soft_early, why, start > held)
}

/// Bounds on the search for a finish-type hold (below), so a damaged file can't make the pass
/// spin. Each summary's hold is searched for in the pass itself until `HOLD_STEPS` scheduling
/// steps are taken in all; a summary inside one being searched for is searched for again at each
/// try, so nested searches stop `HOLD_DEPTH` deep or after `HOLD_NESTED_STEPS` steps. A step counts
/// one plus the task's links. Past a bound a summary keeps its start-type hold, the same way on
/// every run. The bounds keep the worst file a full-size plan can hold to a few hundred
/// milliseconds a reschedule in release (`cargo xtask perf` times it).
const HOLD_DEPTH: u32 = 8;
const HOLD_NESTED_STEPS: u64 = 2_000_000;
const HOLD_STEPS: u64 = 8_000_000;
/// What walking one assignment on its resource's calendar counts for, in steps: a few dozen
/// binary searches, against one step for a link.
const WALK_STEPS: u64 = 48;
/// Jumps straight to the earliest hold the finish allows, before halving what range is left.
const HOLD_JUMPS: u32 = 8;

/// The forward pass: each node in [`order`] in turn, and each summary's hold.
struct Pass<'a> {
    p: &'a Project,
    o: &'a Days<'a>,
    tree: &'a Tree,
    order: &'a [usize],
    /// Where each node sits in `order`.
    at: Vec<usize>,
    index: HashMap<TaskId, usize>,
    dur: &'a [i64],
    crews: &'a Crews<'a>,
    /// By row: an As Late As Possible task's late start, in the second forward pass.
    alap: &'a [Option<i64>],
    f: Forward,
    /// Each summary's hold, and the summary whose own link or constraint set it (none: the
    /// project start).
    hold: Vec<i64>,
    source: Vec<Option<usize>>,
    /// Scheduling steps taken, finish-type hold searches included.
    steps: u64,
}

/// One forward pass. `alap` holds As Late As Possible tasks at their late starts (empty: as soon
/// as possible).
fn forward<'a>(
    p: &'a Project,
    o: &'a Days<'a>,
    tree: &'a Tree,
    order: &'a [usize],
    dur: &'a [i64],
    crews: &'a Crews<'a>,
    alap: &'a [Option<i64>],
) -> Forward {
    let n = p.tasks.len();
    let mut at = vec![0usize; 2 * n];
    for (k, &node) in order.iter().enumerate() {
        if let Some(x) = at.get_mut(node) {
            *x = k;
        }
    }
    // Offsets stay small: at most MAX_TASKS chains of MAX_MINUTES-bounded steps fit in i64.
    let f = Forward {
        es: vec![0; n],
        ef: vec![0; n],
        early: vec![0; n],
        conflict: vec![false; n],
        driver: vec![Driver::ProjectStart; n],
        held: vec![0; n],
    };
    let index = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let mut pass = Pass { p, o, tree, order, at, index, dur, crews, alap, f, hold: vec![0; n], source: vec![None; n], steps: 0 };
    pass.run(0, order.len(), 0);
    pass.f
}

impl Pass<'_> {
    /// The nodes at `from..to` in `order`.
    fn run(&mut self, from: usize, to: usize, depth: u32) {
        for k in from..to {
            let Some(&node) = self.order.get(k) else { break };
            let row = node.checked_sub(self.p.tasks.len()).unwrap_or(node);
            let links = self.p.tasks.get(row).map_or(0, |t| t.preds.len());
            // A task on its resources' calendars costs a walk of each assignment as well.
            let crew = if node < self.p.tasks.len() { self.crews.crew(node).map_or(0, <[_]>::len) } else { 0 };
            let walks = u64::try_from(crew).unwrap_or(u64::MAX).saturating_mul(WALK_STEPS);
            self.steps = self.steps.saturating_add(1).saturating_add(u64::try_from(links).unwrap_or(u64::MAX)).saturating_add(walks);
            self.step(node, depth);
        }
    }

    fn id(&self, i: usize) -> TaskId {
        self.p.tasks.get(i).map_or(TaskId(0), |t| t.id)
    }

    /// A subtask's start from its summary's hold, if that is later than `start`.
    fn held_by(&self, i: usize, start: i64) -> Option<(i64, Option<usize>)> {
        let up = self.tree.parent(i)?;
        let h = self.hold.get(up).copied().unwrap_or(0);
        (h > start).then(|| (h, self.source.get(up).copied().flatten()))
    }

    fn step(&mut self, node: usize, depth: u32) {
        let (p, o, tree) = (self.p, self.o, self.tree);
        if let Some(s) = node.checked_sub(p.tasks.len()) {
            self.summary_hold(s, depth);
            return;
        }
        let i = node;
        let Some(t) = p.tasks.get(i) else { return };
        if let Some(k) = tree.summary(i) {
            let f = &mut self.f;
            roll_up(k, &mut f.es, &mut f.ef, i);
            let (s, e) = (f.es.get(i).copied().unwrap_or(0), f.ef.get(i).copied().unwrap_or(0));
            // The subtasks' own links can still take the summary past a No Later Than or Must date.
            let missed = match t.constraint {
                Constraint::StartNoLaterThan(cd) => s > start_offset(o, cd),
                Constraint::FinishNoLaterThan(cd) => e > finish_offset(o, cd),
                Constraint::MustStartOn(cd) => s > start_offset(o, cd),
                Constraint::MustFinishOn(cd) => e > finish_offset(o, cd),
                _ => false,
            };
            if let (Some(a), Some(c)) = (f.early.get_mut(i), f.conflict.get_mut(i)) {
                *a = s;
                *c |= missed;
            }
            return;
        }
        let d = self.dur.get(i).copied().unwrap_or(0);
        let crews = self.crews;
        let back = |f: i64| crews.back(i, f).unwrap_or(f - d);
        let (mut start, mut why) = link_start(t, o, &self.index, &self.f.es, &self.f.ef, &back);
        if let Some((h, src)) = self.held_by(i, start) {
            start = h;
            why = src.map_or(Driver::ProjectStart, |u| Driver::ParentSummary(self.id(u)));
        }
        let late = self.alap.get(i).copied().flatten();
        let (held, soft_early, why, conflict) = constrain(self.o, t.constraint, start, why, &back, t.leveling_delay, late);
        // On its resources' calendars it may start later than it is held (one on leave).
        let (es, ef) = crews.fwd(i, held).unwrap_or((held, held + d));
        let f = &mut self.f;
        if let (Some(a), Some(b), Some(e), Some(c), Some(w)) =
            (f.es.get_mut(i), f.ef.get_mut(i), f.early.get_mut(i), f.conflict.get_mut(i), f.driver.get_mut(i))
        {
            *a = es;
            *b = ef;
            *e = soft_early.max(es);
            *c = conflict;
            *w = why;
        }
        if let Some(h) = f.held.get_mut(i) {
            *h = held;
        }
    }

    /// A summary's hold: its start-type links, at least its own summary's hold, then its
    /// finish-type links, then its constraint, per Microsoft's definitions. A finish-type link or
    /// constraint holds the subtasks just as much as lets the summary finish on (or by) its date.
    fn summary_hold(&mut self, s: usize, depth: u32) {
        let (p, o) = (self.p, self.o);
        let Some(t) = p.tasks.get(s).filter(|_| self.tree.summary(s).is_some()) else { return };
        // FS and SS: the earliest the subtasks may start. FF and SF: the earliest the summary may finish.
        let (mut start, mut why) = (0i64, Driver::ProjectStart);
        let mut finish: Option<(i64, Driver)> = None;
        for l in &t.preds {
            let Some(&j) = self.index.get(&l.pred) else { continue };
            let (pes, pef) = (self.f.es.get(j).copied().unwrap_or(0), self.f.ef.get(j).copied().unwrap_or(0));
            let lag = l.lag.clamp(-MAX_MINUTES, MAX_MINUTES);
            match l.kind {
                LinkKind::FS | LinkKind::SS => {
                    let x = if l.kind == LinkKind::FS { o.lags.after(pef, lag, true) } else { o.lags.after(pes, lag, false) };
                    if x > start || (x == start && why == Driver::ProjectStart) {
                        (start, why) = (x, Driver::Link(l.pred));
                    }
                }
                LinkKind::FF | LinkKind::SF => {
                    let x = if l.kind == LinkKind::FF { o.lags.after(pef, lag, true) } else { o.lags.after(pes, lag, false) };
                    if finish.is_none_or(|(f, _)| x > f) {
                        finish = Some((x, Driver::Link(l.pred)));
                    }
                }
            }
        }
        let mut src = Some(s);
        if let Some((h, up_src)) = self.held_by(s, start) {
            (start, src) = (h, up_src);
            why = up_src.map_or(Driver::ProjectStart, |u| Driver::ParentSummary(self.id(u)));
        }
        if let Some((target, w)) = finish {
            let h = self.earliest_hold(s, start, target, depth);
            if h > start {
                (start, why) = (h, w);
            }
        }
        // Where the links put it (and a No Earlier Than date); then what a hard constraint makes of it.
        let natural = match t.constraint {
            Constraint::StartNoEarlierThan(cd) => start.max(start_offset(o, cd)),
            Constraint::FinishNoEarlierThan(cd) => self.earliest_hold(s, start, finish_offset(o, cd), depth),
            _ => start,
        };
        let must = matches!(t.constraint, Constraint::MustStartOn(_) | Constraint::MustFinishOn(_));
        let held = match t.constraint {
            Constraint::StartNoLaterThan(cd) => natural.min(start_offset(o, cd)),
            // The latest hold that finishes by the date: one before the earliest that finishes after it.
            Constraint::FinishNoLaterThan(cd) => {
                natural.min(self.earliest_hold(s, 0, finish_offset(o, cd).saturating_add(1), depth).saturating_sub(1))
            }
            Constraint::MustStartOn(cd) => start_offset(o, cd),
            Constraint::MustFinishOn(cd) => self.earliest_hold(s, 0, finish_offset(o, cd), depth),
            _ => natural,
        }
        .max(0);
        let why = if natural > start || held != natural || must { Driver::Constraint } else { why };
        let conflict = start > held;
        if why == Driver::ProjectStart {
            src = None;
        } else if matches!(why, Driver::Link(_) | Driver::Constraint) {
            src = Some(s);
        }
        let f = &mut self.f;
        if let (Some(h), Some(sr), Some(w), Some(c)) = (self.hold.get_mut(s), self.source.get_mut(s), f.driver.get_mut(s), f.conflict.get_mut(s)) {
            *h = held;
            *sr = src;
            *w = why;
            *c = conflict;
        }
    }

    /// Where summary `s` finishes (its early finish offset) if its hold is `h`: the pass from its
    /// hold to its roll-up, run again. Every node there is worked out again by the pass itself
    /// before anything reads it, so nothing is left behind. None once the bounds are spent.
    fn finish_with_hold(&mut self, s: usize, h: i64, depth: u32) -> Option<i64> {
        let limit = if depth == 0 { HOLD_STEPS } else { HOLD_NESTED_STEPS };
        if depth >= HOLD_DEPTH || self.steps >= limit {
            return None;
        }
        let n = self.p.tasks.len();
        let (from, to) = (self.at.get(n + s)?.saturating_add(1), self.at.get(s)?.saturating_add(1));
        *self.hold.get_mut(s)? = h;
        self.run(from, to, depth + 1);
        self.f.ef.get(s).copied()
    }

    /// The earliest hold from `lo` on at which summary `s` finishes at `target` or later. The
    /// finish never moves earlier as the hold moves later, and at most a minute per minute, so
    /// `lo + (target − finish)` is never past the answer: jump there, then halve what is left.
    fn earliest_hold(&mut self, s: usize, mut lo: i64, target: i64, depth: u32) -> i64 {
        for _ in 0..HOLD_JUMPS {
            let Some(f) = self.finish_with_hold(s, lo, depth) else { return lo };
            if f >= target {
                return lo;
            }
            lo = lo.saturating_add(target.saturating_sub(f)).min(lo.max(target));
        }
        // From `target` on, any subtask that follows the hold finishes after it.
        let mut hi = lo.max(target);
        match self.finish_with_hold(s, hi, depth) {
            Some(f) if f >= target => {}
            _ => return hi,
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.finish_with_hold(s, mid, depth) {
                Some(f) if f >= target => hi = mid,
                Some(_) => lo = mid + 1,
                None => return hi,
            }
        }
        hi
    }
}

/// A point in working time: a working-minute offset, and whether it is the start of the working
/// minute there (`true`) or the end of the one before (`false`). Both are the same working time,
/// but across a break (lunch, a night, a weekend) the start of the next working time is later on
/// the clock, so it wins a tie in `max` and loses one in `min`. A milestone shows the moment its
/// point is.
type Point = (i64, bool);

/// Each row's start and finish as points, for the moments a milestone (and a summary over one)
/// shows; a task with duration starts at the start of a working minute and finishes at the end of
/// one. A link from a finish or a finish-type constraint puts a milestone at the end of working
/// time, a link from a start or a start-type constraint at the start of it, so a milestone after a
/// task shows the task's finish and one constrained to start on a date shows that date, as in
/// Microsoft Project. The offsets are the forward pass's: only the side is worked out here.
fn moments(p: &Project, o: &Days, tree: &Tree, order: &[usize], es: &[i64], ef: &[i64], d: &impl Fn(usize) -> i64) -> (Vec<Point>, Vec<Point>) {
    let n = p.tasks.len();
    let index: HashMap<TaskId, usize> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let mut start: Vec<Point> = es.iter().map(|&s| (s, true)).collect();
    let mut finish: Vec<Point> = ef.iter().map(|&f| (f, false)).collect();
    let mut hold: Vec<Point> = vec![(0, true); n];
    // The latest finish each row's finish-type links (and its summaries') ask for, as a point.
    let mut due: Vec<Point> = vec![(0, false); n];
    // A start worked back from a finish is the start of a day for a task with duration.
    let back = |o: i64, side: bool, dur: i64| (o, side || dur > 0);
    for &node in order {
        let (i, is_hold) = node.checked_sub(n).map_or((node, false), |s| (s, true));
        let Some(t) = p.tasks.get(i) else { continue };
        let kids = tree.summary(i);
        if is_hold == kids.is_some() {
            // A finish-to-finish link with no lag from a moment at the start of a day (a milestone
            // there, or a finish already held to one) asks for that moment, as does a
            // start-to-finish link with no lag from a milestone there; the end of the working
            // minute before is earlier on the clock. A summary's ask reaches its subtasks.
            let mut ask = tree.parent(i).and_then(|up| due.get(up).copied()).unwrap_or((0, false));
            for l in &t.preds {
                let Some(&j) = index.get(&l.pred) else { continue };
                let (Some(&ps), Some(&pf)) = (start.get(j), finish.get(j)) else { continue };
                let lag = l.lag.clamp(-MAX_MINUTES, MAX_MINUTES);
                // Only with no lag: a lag or lead is working time counted from the moment, so the
                // finish it gives is the end of a working minute, as a file from M1 schedules
                // (issue #60).
                ask = ask.max(match l.kind {
                    LinkKind::FF => (o.lags.after(pf.0, lag, !pf.1), pf.1 && lag == 0),
                    LinkKind::SF => (o.lags.after(ps.0, lag, !ps.1), ps.1 && d(j) == 0 && lag == 0),
                    LinkKind::FS | LinkKind::SS => continue,
                });
            }
            if let Some(x) = due.get_mut(i) {
                *x = ask;
            }
            // A task with duration that the forward pass finishes at that moment finishes there.
            let f = ef.get(i).copied().unwrap_or(0);
            if !is_hold
                && d(i) > 0
                && ask == (f, true)
                && let Some(x) = finish.get_mut(i)
            {
                *x = ask;
            }
        }
        if let (Some(k), false) = (kids, is_hold) {
            // Roll-up: the earliest start and the latest finish of the subtasks.
            let s = k.iter().filter_map(|&c| start.get(c).copied()).min();
            let f = k.iter().filter_map(|&c| finish.get(c).copied()).max();
            if let (Some(s), Some(a)) = (s.filter(|s| Some(&s.0) == es.get(i)), start.get_mut(i)) {
                *a = s;
            }
            if let (Some(f), Some(b)) = (f.filter(|f| Some(&f.0) == ef.get(i)), finish.get_mut(i)) {
                *b = f;
            }
            continue;
        }
        if is_hold && kids.is_none() || !is_hold && d(i) > 0 {
            continue;
        }
        let dur = d(i);
        let mut m: Point = (0, true);
        for l in &t.preds {
            let Some(&j) = index.get(&l.pred) else { continue };
            let (Some(&ps), Some(&pf)) = (start.get(j), finish.get(j)) else { continue };
            let lag = l.lag.clamp(-MAX_MINUTES, MAX_MINUTES);
            let (pf_lag, ps_lag) = (o.lags.after(pf.0, lag, !pf.1), o.lags.after(ps.0, lag, !ps.1));
            m = m.max(match l.kind {
                LinkKind::FS => (pf_lag, pf.1),
                LinkKind::SS => (ps_lag, ps.1),
                LinkKind::FF => back(pf_lag - dur, pf.1, dur),
                LinkKind::SF => back(ps_lag - dur, ps.1, dur),
            });
        }
        if let Some(&h) = tree.parent(i).and_then(|up| hold.get(up)) {
            m = m.max(h);
        }
        let on = |cd: Date| (start_offset(o, cd), true);
        let by = |cd: Date| back(finish_offset(o, cd) - dur, false, dur);
        m = match t.constraint {
            Constraint::StartNoEarlierThan(cd) => m.max(on(cd)),
            Constraint::FinishNoEarlierThan(cd) => m.max(by(cd)),
            Constraint::StartNoLaterThan(cd) => m.min(on(cd)),
            Constraint::FinishNoLaterThan(cd) => m.min(by(cd)),
            Constraint::MustStartOn(cd) => on(cd),
            Constraint::MustFinishOn(cd) => by(cd),
            _ => m,
        };
        if m.0 < 0 {
            m = (0, true);
        }
        if is_hold {
            if let Some(h) = hold.get_mut(i) {
                *h = m;
            }
            continue;
        }
        // A milestone: where the forward pass put it, on the side of the day worked out here.
        let at = es.get(i).copied().unwrap_or(0);
        let m = if m.0 == at { m } else { (at, false) };
        if let (Some(a), Some(b)) = (start.get_mut(i), finish.get_mut(i)) {
            (*a, *b) = (m, m);
        }
    }
    (start, finish)
}

/// The tasks worked on resource calendars: those with a work assignment whose resource has a
/// calendar of its own ([`crate::ResourceCalendar`]). Each assignment of such a task is worked
/// on its resource's calendar from the task's start, for its own duration; the task spans its
/// earliest assignment's start to its latest's finish, as Microsoft Project schedules tasks
/// without a task calendar (its Ignore Resource Calendar field is No by default:
/// <https://support.microsoft.com/en-us/project/ignore-resource-calendar-task-field>). A resource
/// may work outside the project calendar's working time, so the forward and backward passes count
/// offsets on the plan's working time ([`plan_time`]), which holds every minute any of these
/// calendars works, and see the span as the working time it covers there. Other tasks, those
/// without resources included, are worked on the project calendar: when that is the plan's
/// working time (no resource works outside it, as in most plans) as plain offsets, else walked on
/// it like an assignment, so a Saturday only a resource works never counts for them.
///
/// No calendar is copied: the project calendar is indexed once ([`Counted`]) and each resource
/// on such a task adds only its own days ([`ResView`]). A resource left with no working weekday
/// (a project-calendar edit refuses that, but a file may hold it) is worked on the project
/// calendar instead, so the plan keeps its dates.
struct Crews<'a> {
    /// The project start: counts of working minutes run from it.
    r: Date,
    /// The project calendar.
    base: &'a Counted<'a>,
    /// The plan's working time, which the offsets count: `base` unless a resource works outside it.
    line: &'a Counted<'a>,
    /// The resource calendars in use.
    views: Vec<ResView<'a>>,
    /// By row: each walk's calendar (an index into `views`, `None` for the project calendar), its
    /// duration and its resource (`None` for the task itself, on the project calendar); `None`
    /// for a task counted as plain offsets.
    rows: Vec<Option<Vec<Crew>>>,
    /// What `fwd` and `back` worked out, by row and offset: the finish-type hold searches ask
    /// the same again and again. Only looked up, never iterated, so the dates stay the same.
    fwd_memo: RefCell<HashMap<(usize, i64), Option<(i64, i64)>>>,
    back_memo: RefCell<HashMap<(usize, i64), Option<i64>>>,
    /// Each row's latest walk and the offset it started from: the final dates reuse it rather
    /// than walking the task again.
    last: RefCell<Vec<Option<(i64, Walk)>>>,
}

/// Most walks remembered, each way: a hostile plan's hold searches can't grow the memo without
/// bound. Past it walks are worked out again, to the same answer.
const MAX_MEMO: usize = 200_000;

/// A task worked on its resources' calendars: when it starts and finishes, and each assignment.
struct Walk {
    start: Moment,
    finish: Moment,
    each: Vec<(ResourceId, Moment, Moment)>,
}

/// One walk of a task on its resources' calendars: its calendar, its duration, its resource.
type Crew = (Option<usize>, i64, Option<ResourceId>);

/// The work resources with a calendar of their own that works some weekday, by Unique ID.
fn own_calendars(p: &Project) -> HashMap<ResourceId, &crate::ResourceCalendar> {
    p.resources
        .iter()
        .filter(|r| r.kind == crate::ResourceType::Work && !r.calendar.is_empty() && r.calendar.works_a_weekday(&p.calendar))
        .map(|r| (r.id, &r.calendar))
        .collect()
}

/// Whether an assignment is worked on its resource's calendar when it has one: it does work (one
/// at 0% holds nothing, as for the task's duration).
fn works(a: &crate::Assignment) -> bool {
    matches!(a.units, Units::Work(_)) && a.work > 0 && a.duration > 0
}

/// The calendars of their own that reach outside the project calendar's working time and that the
/// schedule walks assignments on: each resource's once, in Unique ID order. Most plans have none,
/// found without looking at the assignments.
fn reaching_outside<'p>(p: &'p Project, tree: &Tree) -> Vec<&'p crate::ResourceCalendar> {
    let mut own = own_calendars(p);
    own.retain(|_, c| !c.within(&p.calendar));
    if own.is_empty() {
        return Vec::new();
    }
    let index: HashMap<TaskId, usize> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let mut used: Vec<ResourceId> = p
        .assignments
        .iter()
        .filter(|a| works(a) && own.contains_key(&a.resource) && index.get(&a.task).is_some_and(|&i| tree.summary(i).is_none()))
        .map(|a| a.resource)
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    used.sort();
    used.iter().filter_map(|r| own.get(r).copied()).collect()
}

impl<'a> Crews<'a> {
    /// `line` is the plan's working time; when it isn't `base` (`walk_all`), every task with
    /// duration is walked.
    fn of(p: &'a Project, tree: &Tree, base: &'a Counted<'a>, line: &'a Counted<'a>, walk_all: bool) -> Crews<'a> {
        let n = p.tasks.len();
        let mut rows: Vec<Option<Vec<Crew>>> = vec![None; n];
        let mut views = Vec::new();
        let own = own_calendars(p);
        if !own.is_empty() {
            let index: HashMap<TaskId, usize> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
            // Each resource's view, made the first time one of its assignments needs it.
            let mut made: HashMap<ResourceId, Option<usize>> = HashMap::new();
            for a in p.assignments.iter().filter(|a| works(a)) {
                let Some(&i) = index.get(&a.task) else { continue };
                if tree.summary(i).is_some() {
                    continue;
                }
                let cal = *made.entry(a.resource).or_insert_with(|| {
                    views.push(ResView::new(base, own.get(&a.resource)?));
                    Some(views.len() - 1)
                });
                if let Some(row) = rows.get_mut(i) {
                    row.get_or_insert_with(Vec::new).push((cal, a.duration.clamp(0, MAX_MINUTES), Some(a.resource)));
                }
            }
            for row in &mut rows {
                if row.as_ref().is_some_and(|crew| crew.iter().all(|(c, _, _)| c.is_none())) {
                    *row = None;
                }
            }
        }
        if walk_all {
            for (i, t) in p.tasks.iter().enumerate() {
                if let Some(row) = rows.get_mut(i).filter(|r| r.is_none() && tree.summary(i).is_none() && t.duration > 0) {
                    *row = Some(vec![(None, t.duration.clamp(0, MAX_MINUTES), None)]);
                }
            }
        }
        let last = RefCell::new(rows.iter().map(|_| None).collect());
        Crews { r: p.start, base, line, views, rows, fwd_memo: RefCell::default(), back_memo: RefCell::default(), last }
    }

    fn has(&self, i: usize) -> bool {
        self.rows.get(i).is_some_and(Option::is_some)
    }

    fn crew(&self, i: usize) -> Option<&[Crew]> {
        self.rows.get(i)?.as_deref()
    }

    /// `f` on calendar `c`: a resource's view, or the project calendar.
    fn on<R>(&self, c: Option<usize>, f: impl FnOnce(&dyn Work) -> R) -> R {
        match c.and_then(|k| self.views.get(k)) {
            Some(view) => f(&OnProject { base: self.base, view }),
            None => f(self.base),
        }
    }

    /// Row `i` from offset `s` on its resources' calendars: `None` for a task counted as plain
    /// offsets; an error naming the resource whose calendar has no working time left (`None`:
    /// the project calendar's).
    fn walk(&self, i: usize, s: i64) -> Option<Result<Walk, Option<ResourceId>>> {
        let crew = self.crew(i)?;
        let Some(from) = moment_at(self.line, self.r, s, true) else { return Some(Err(None)) };
        let mut w = Walk { start: from, finish: from, each: Vec::with_capacity(crew.len()) };
        for (k, &(c, dur, r)) in crew.iter().enumerate() {
            let span = self.on(c, |cal| {
                // One count to the day it starts from; the rest is a few days' scan.
                let (day, at) = counts_to(cal, self.r, from);
                let a = moment_from(cal, self.r, from.date, day, at, true)?;
                Some((a, moment_from(cal, self.r, from.date, day, at.saturating_add(dur), false)?))
            });
            let Some((a, b)) = span else { return Some(Err(r)) };
            if k == 0 {
                (w.start, w.finish) = (a, b);
            }
            w.start = w.start.min(a);
            w.finish = w.finish.max(b);
            if let Some(r) = r {
                w.each.push((r, a, b));
            }
        }
        Some(Ok(w))
    }

    /// Row `i`'s early start and finish offsets from `s`, if it is on its resources' calendars.
    fn fwd(&self, i: usize, s: i64) -> Option<(i64, i64)> {
        self.crew(i)?;
        if let Some(known) = self.fwd_memo.borrow().get(&(i, s)) {
            return *known;
        }
        let worked = self.fwd_walk(i, s);
        let mut memo = self.fwd_memo.borrow_mut();
        if memo.len() < MAX_MEMO {
            memo.insert((i, s), worked);
        }
        worked
    }

    fn fwd_walk(&self, i: usize, s: i64) -> Option<(i64, i64)> {
        let w = self.walk(i, s)?.ok()?;
        let es = count_to(self.line, self.r, w.start).max(s);
        let ef = count_to(self.line, self.r, w.finish).max(es);
        if let Some(slot) = self.last.borrow_mut().get_mut(i) {
            *slot = Some((s, w));
        }
        Some((es, ef))
    }

    /// Row `i`'s walk from offset `s` for its final dates: the one the forward pass made from
    /// there, if it was the last it made, or a new one.
    fn final_walk(&self, i: usize, s: i64) -> Option<Result<Walk, Option<ResourceId>>> {
        self.crew(i)?;
        let kept = self.last.borrow_mut().get_mut(i).and_then(Option::take);
        match kept {
            Some((from, w)) if from == s => Some(Ok(w)),
            _ => self.walk(i, s),
        }
    }

    /// Where row `i` starts to finish at offset `f`, worked back on its resources' calendars:
    /// each assignment ends by then, and the earliest start is the task's.
    fn back(&self, i: usize, f: i64) -> Option<i64> {
        self.crew(i)?;
        if let Some(known) = self.back_memo.borrow().get(&(i, f)) {
            return *known;
        }
        let worked = self.back_walk(i, f);
        let mut memo = self.back_memo.borrow_mut();
        if memo.len() < MAX_MEMO {
            memo.insert((i, f), worked);
        }
        worked
    }

    /// Before the project start there is no calendar to walk: offsets there count plain working
    /// minutes, as for a task without resources (`lf - d`) and for lags. So an assignment whose
    /// walk back runs past offset 0 starts as many minutes before it as it has left to work, and
    /// a finish at or before offset 0 starts its whole duration before that: late dates, and so
    /// negative slack, that don't depend on whether a resource has a calendar of its own.
    fn back_walk(&self, i: usize, f: i64) -> Option<i64> {
        let crew = self.crew(i)?;
        let to = if f > 0 { Some(moment_at(self.line, self.r, f, false)?) } else { None };
        let mut start: Option<i64> = None;
        for &(c, dur, _) in crew {
            let a = match to {
                None => f.saturating_sub(dur),
                Some(to) => self.on(c, |cal| {
                    let (day, at) = counts_to(cal, self.r, to);
                    let k = at.saturating_sub(dur);
                    if k < 0 { Some(k) } else { moment_from(cal, self.r, to.date, day, k, true).map(|m| count_to(self.line, self.r, m)) }
                })?,
            };
            start = Some(start.map_or(a, |s| s.min(a)));
        }
        start
    }
}

/// The error for a schedule that runs off a resource's calendar.
fn off_calendar(p: &Project, r: ResourceId) -> ModelError {
    let name = p.resource(r).map_or_else(|_| r.to_string(), |r| r.name.clone());
    ModelError::Invalid(format!("{name}'s calendar has no working time left for its work (no working days, or past year 9999)"))
}

/// The first or last working day reached by rolling a non-working file date on the project
/// calendar.  Imported dates are only reported when the scheduler landed on exactly this day;
/// links, resources and other scheduling inputs therefore remain the source of every other date.
fn rolled_working_day(calendar: &crate::Calendar, date: Date, forward: bool) -> Option<Date> {
    let step = if forward { 1 } else { -1 };
    let mut day = date;
    for _ in 0..=crate::MAX_DAYS {
        if !calendar.times_on(day).is_empty() {
            return Some(day);
        }
        day = day.add_days(step)?;
    }
    None
}

/// Applies the imported file's non-working endpoints to the values presented to callers.  This
/// is deliberately after all scheduling passes: the project calendar, early/late offsets,
/// successors, slack and resource walks above never see an imported date as working time.
fn report_imported_dates(p: &Project, tree: &Tree, schedule: &mut Schedule) {
    let computed: Vec<Option<(Moment, Moment)>> =
        p.tasks.iter().map(|task| schedule.tasks.get(&task.id).map(|d| (d.start_at, d.finish_at))).collect();
    let mut reported: Vec<(Option<(Date, u16)>, Option<(Date, u16)>)> = vec![(None, None); p.tasks.len()];
    for (row, task) in p.tasks.iter().enumerate() {
        let Some(pin) = p.mspdi.schedule_pins.get(&task.id) else { continue };
        let Some(dates) = schedule.tasks.get(&task.id) else { continue };
        let start = pin.pin_start.then_some(pin.start).flatten().filter(|date| p.calendar.times_on(*date).is_empty()).and_then(|date| {
            rolled_working_day(&p.calendar, date, true).filter(|rolled| *rolled == dates.start).map(|_| (date, dates.start_at.minute))
        });
        let finish = pin.pin_finish.then_some(pin.finish).flatten().filter(|date| p.calendar.times_on(*date).is_empty()).and_then(|date| {
            let rolled_forward = rolled_working_day(&p.calendar, date, true);
            let rolled_backward = rolled_working_day(&p.calendar, date, false);
            (rolled_forward == Some(dates.finish) || rolled_backward == Some(dates.finish)).then_some((date, dates.finish_at.minute))
        });
        if let Some(slot) = reported.get_mut(row) {
            *slot = (start, finish);
        }
    }

    for (row, task) in p.tasks.iter().enumerate() {
        let Some((start, finish)) = reported.get(row).copied() else { continue };
        let Some(dates) = schedule.tasks.get_mut(&task.id) else { continue };
        if let Some((date, minute)) = start {
            dates.start = date;
            dates.start_at = Moment { date, minute };
        }
        if let Some((date, minute)) = finish {
            dates.finish = date;
            dates.finish_at = Moment { date, minute };
        }
    }
    // A summary spans its subtasks, so it follows the dates they report: a stage closed by a
    // milestone on a Saturday ends on that Saturday. Bottom up, so nested summaries carry it on.
    for (row, task) in p.tasks.iter().enumerate().rev() {
        let Some(kids) = tree.summary(row) else { continue };
        let at = |moment: Moment| (moment.date, moment.minute);
        let was = |kid: &usize| computed.get(*kid).copied().flatten();
        let now = |kid: &usize| p.tasks.get(*kid).and_then(|t| schedule.tasks.get(&t.id)).map(|d| (d.start_at, d.finish_at));
        if kids.iter().all(|kid| was(kid) == now(kid)) {
            continue;
        }
        let was_start = kids.iter().filter_map(was).map(|d| d.0).min_by_key(|m| at(*m)).map(at);
        let was_finish = kids.iter().filter_map(was).map(|d| d.1).max_by_key(|m| at(*m)).map(at);
        let start = kids.iter().filter_map(now).map(|d| d.0).min_by_key(|m| at(*m));
        let finish = kids.iter().filter_map(now).map(|d| d.1).max_by_key(|m| at(*m));
        let Some(dates) = schedule.tasks.get_mut(&task.id) else { continue };
        // Only a span that came from the subtasks: a summary with dates of its own keeps them.
        if let Some(start) = start.filter(|_| was_start.is_some_and(|w| w.0 == dates.start_at.date)) {
            dates.start = start.date;
            dates.start_at = start;
        }
        if let Some(finish) = finish.filter(|_| was_finish.is_some_and(|w| w.0 == dates.finish_at.date)) {
            dates.finish = finish.date;
            dates.finish_at = finish;
        }
    }
}

pub fn schedule(p: &Project) -> Result<Schedule, ModelError> {
    let tree = Tree::of(p);
    let order = order_with(p, &tree)?;
    let base = Counted::new(&p.calendar);
    // The plan's working time: the project calendar, unless a resource works outside it.
    let plan = plan_time(&p.calendar, &reaching_outside(p, &tree));
    let plan = plan.as_ref().map(Counted::new);
    let line = plan.as_ref().unwrap_or(&base);
    let lags = Lags { r: p.start, line, project: plan.as_ref().map(|_| &base) };
    let o = Days::of(p, lags);
    let o = &o;
    let n = p.tasks.len();
    let index: HashMap<TaskId, usize> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let summary = |i: usize| tree.summary(i);
    let dur: Vec<i64> = p.tasks.iter().map(|t| t.duration.clamp(0, MAX_MINUTES)).collect();
    let crews = Crews::of(p, &tree, &base, line, plan.is_some());

    // Forward and backward passes; again with each As Late As Possible task held at its late
    // start, if there are any (see the module notes).
    let mut fw = forward(p, o, &tree, &order, &dur, &crews, &[]);
    let mut end = fw.ef.iter().copied().max().unwrap_or(0);
    let mut late = backward(p, o, &tree, &order, &index, &crews, &dur, &fw, end, false);
    let any_alap = p.tasks.iter().enumerate().any(|(i, t)| t.constraint == Constraint::AsLateAsPossible && summary(i).is_none());
    // Where each As Late As Possible task is held: its late start, held by its summaries' start-type
    // successors too.
    let holds = |fw: &Forward, end: i64| -> Vec<Option<i64>> {
        let late = backward(p, o, &tree, &order, &index, &crews, &dur, fw, end, true);
        p.tasks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.constraint == Constraint::AsLateAsPossible && summary(i).is_none()).then(|| late.ls.get(i).copied().unwrap_or(0)))
            .collect()
    };
    if any_alap {
        let asap_end = end;
        let mut alap = holds(&fw, end);
        for _ in 0..ALAP_ROUNDS {
            fw = forward(p, o, &tree, &order, &dur, &crews, &alap);
            end = fw.ef.iter().copied().max().unwrap_or(0);
            let next = holds(&fw, end);
            if next == alap {
                break;
            }
            alap = next;
        }
        // Last resort: holds that would make the project finish later (a plan the rules above
        // don't settle) give way, and every task is scheduled as soon as possible.
        if end > asap_end {
            fw = forward(p, o, &tree, &order, &dur, &crews, &[]);
            end = asap_end;
        }
        late = backward(p, o, &tree, &order, &index, &crews, &dur, &fw, end, false);
    }
    let Forward { es, ef, early, conflict, driver, held } = fw;
    let Late { lf, ls, dur } = late;
    let d = |i: usize| dur.get(i).copied().unwrap_or(0);

    let bad = || ModelError::Invalid("the schedule runs off the calendar (no working days, or past year 9999)".into());
    // Every offset used is in 0..=end; one walk of the calendar serves them all.
    let clock = Clock { cal: line.cal, days: line.cal.working_days(p.start, end, MAX_CALENDAR_DAYS).ok_or_else(bad)? };
    let day = |off: i64| clock.date(off).ok_or_else(bad);
    // Slack and a summary's duration are working time on the project calendar: an offset on the
    // plan's working time as a count there (the same when they are one; before the start, as is).
    let on_project = |off: i64, start: bool| -> i64 {
        match lags.project {
            Some(pc) if off > 0 => clock.moment((off, start)).map_or(off, |m| count_to(pc, p.start, m)),
            _ => off,
        }
    };
    // A task occupying [s, f) working minutes ends in minute f-1. A milestone at offset s is the
    // end of minute s-1 (it sits on its predecessor's finish) or the start of minute s (a
    // start-type constraint's date), as in Microsoft Project: see `moments`.
    let last = |s: i64, f: i64| day(if f > s { f - 1 } else { s - 1 });
    let (start_m, finish_m) = moments(p, o, &tree, &order, &es, &ef, &d);
    let mut tasks = HashMap::with_capacity(n);
    let mut assignments = BTreeMap::new();
    let mut finish_all = last(0, end)?;
    for (i, t) in p.tasks.iter().enumerate() {
        let (s, f, lfi) = (es.get(i).copied().unwrap_or(0), ef.get(i).copied().unwrap_or(0), lf.get(i).copied().unwrap_or(end));
        let ls = ls.get(i).copied().unwrap_or(lfi - d(i));
        // Roll-up: a summary takes the tighter of its start and finish slack.
        let slack = if summary(i).is_some() {
            (on_project(ls, true) - on_project(s, true)).min(on_project(lfi, false) - on_project(f, false))
        } else {
            on_project(ls, true) - on_project(early.get(i).copied().unwrap_or(s), true)
        };
        let first = |o: i64| if d(i) == 0 { day(o - 1) } else { day(o) };
        let (sm, fm) = (start_m.get(i).copied().unwrap_or((s, d(i) > 0)), finish_m.get(i).copied().unwrap_or((f, false)));
        let (start_at, finish_at) = match crews.final_walk(i, held.get(i).copied().unwrap_or(s)) {
            // On its resources' calendars: its earliest assignment's start to its latest's finish.
            Some(Ok(w)) => {
                for (r, a, b) in w.each {
                    assignments.insert((t.id, r), (a, b));
                }
                // A finish a link holds to a moment at the start of a day is that moment, as for
                // a task on the project calendar (see `moments`): the same working minute, so the
                // same offset, on the side the link asks for.
                let finish = if fm.1 && fm.0 == f { clock.moment(fm).ok_or_else(bad)?.max(w.finish) } else { w.finish };
                (w.start, finish)
            }
            Some(Err(Some(r))) => return Err(off_calendar(p, r)),
            Some(Err(None)) => return Err(bad()),
            None => (clock.moment(sm).ok_or_else(bad)?, clock.moment(fm).ok_or_else(bad)?),
        };
        let finish = finish_at.date;
        finish_all = finish_all.max(finish);
        // A milestone at the start of its day has its late dates there too when they are its
        // early ones (no slack; a summary of such milestones too) or a start-type constraint's
        // date holds them.
        let late_on_day = d(i) == 0
            && ((lfi == s && sm.1)
                || (summary(i).is_none() && matches!(t.constraint, Constraint::StartNoLaterThan(cd) if lfi == start_offset(o, cd))));
        let (late_start, late_finish) = if late_on_day { (day(lfi)?, day(lfi)?) } else { (first(ls)?, last(ls, lfi)?) };
        // Slack counts on the project calendar, so a late start before the early one only by
        // time outside it (a Saturday morning a resource works) is no slack, not negative: the
        // late dates are then the early ones, never before them. Plans on the project calendar
        // alone never get here.
        let early_i = if summary(i).is_some() { s } else { early.get(i).copied().unwrap_or(s) };
        let (late_start, late_finish) = if slack >= 0 && ls < early_i { (start_at.date, late_finish.max(finish)) } else { (late_start, late_finish) };
        tasks.insert(
            t.id,
            TaskDates {
                start: start_at.date,
                finish,
                start_at,
                finish_at,
                late_start,
                late_finish,
                slack,
                critical: slack <= 0,
                constraint_conflict: conflict.get(i).copied().unwrap_or(false),
                deadline_missed: t.deadline.is_some_and(|dl| finish > dl),
                driver: driver.get(i).copied().unwrap_or(Driver::ProjectStart),
            },
        );
    }
    let rolled_up = (0..n)
        .filter(|&i| summary(i).is_some())
        .filter_map(|i| {
            let (s, f) = (es.get(i).copied().unwrap_or(0), ef.get(i).copied().unwrap_or(0));
            p.tasks.get(i).map(|t| (t.id, if lags.project.is_some() { on_project(f, false) - on_project(s, true) } else { d(i) }))
        })
        .collect();
    let mut schedule = Schedule { tasks, finish: finish_all, rolled_up, assignments };
    report_imported_dates(p, &tree, &mut schedule);
    Ok(schedule)
}

/// The late dates from one backward pass, by row (summaries rolled up), and each row's duration
/// from here on.
struct Late {
    lf: Vec<i64>,
    ls: Vec<i64>,
    dur: Vec<i64>,
}

/// One backward pass over the early dates `fw` with the project finishing at `end`.
///
/// With `caps`, the late dates As Late As Possible tasks are held at, not the ones shown: each
/// subtask may also start no later than a summary it sits in may start by that summary's
/// start-to-start and start-to-finish successors (its start cap), and its predecessors are bound
/// by that. A summary's start is its earliest subtask's, so the late finish less the span, which
/// the shown late dates take for a summary's late start, doesn't hold a subtask that moves.
#[allow(clippy::too_many_arguments)]
fn backward(
    p: &Project,
    o: &Days,
    tree: &Tree,
    order: &[usize],
    index: &HashMap<TaskId, usize>,
    crews: &Crews,
    dur: &[i64],
    fw: &Forward,
    end: i64,
    caps: bool,
) -> Late {
    let n = p.tasks.len();
    let (es, ef) = (&fw.es, &fw.ef);
    let summary = |i: usize| tree.summary(i);

    // Roll-up: from here on a summary's duration is its rolled-up one, and a task on its
    // resources' calendars spans the working time it takes there.
    let dur: Vec<i64> = (0..n)
        .map(|i| {
            if summary(i).is_some() || crews.has(i) {
                ef.get(i).copied().unwrap_or(0) - es.get(i).copied().unwrap_or(0)
            } else {
                dur.get(i).copied().unwrap_or(0)
            }
        })
        .collect();
    let d = |i: usize| dur.get(i).copied().unwrap_or(0);
    // Where a task starts to finish at `lf`: worked back on its resources' calendars, if it has any.
    // A task on its resources' calendars that must finish when it does starts when it does: no
    // walk back needed.
    let late_start = |i: usize, lf: i64| match (es.get(i), ef.get(i)) {
        (Some(&s), Some(&f)) if crews.has(i) && lf == f => s,
        _ => crews.back(i, lf).unwrap_or(lf - d(i)),
    };

    // Backward pass.
    let mut lf = vec![end; n];
    let mut start_cap = vec![i64::MAX; n];
    for &node in order.iter().rev() {
        if let Some(s) = node.checked_sub(n) {
            // A summary's hold: every subtask is final here, so the summary's late start and
            // finish (rolled up from them) bound its predecessors.
            let Some(t) = p.tasks.get(s) else { continue };
            if t.preds.is_empty() || summary(s).is_none() {
                continue;
            }
            let my_lf = tree.leaves(s).filter_map(|r| lf.get(r).copied()).max().unwrap_or(end);
            let my_ls = tree.leaves(s).filter_map(|r| lf.get(r).map(|x| late_start(r, *x))).min().unwrap_or(my_lf);
            bound_preds(t, o, index, &mut lf, my_ls, my_lf, &d);
            cap_summary_preds(t, o, index, tree, &mut start_cap, my_ls, my_lf);
            continue;
        }
        let i = node;
        let Some(t) = p.tasks.get(i) else { continue };
        let my_lf = lf.get(i).copied().unwrap_or(end);
        // A hard constraint caps the late finish: LS = CD (SNLT, MSO), LF = CD (FNLT, MFO).
        let cap = match t.constraint {
            Constraint::StartNoLaterThan(cd) => start_offset(o, cd) + d(i),
            Constraint::FinishNoLaterThan(cd) => finish_offset(o, cd),
            Constraint::MustStartOn(_) | Constraint::MustFinishOn(_) => ef.get(i).copied().unwrap_or(end),
            _ => end,
        };
        // A deadline caps the late finish too (LF = min(LF, deadline)) and never moves the task.
        let deadline = t.deadline.map_or(end, |dl| finish_offset(o, dl));
        let my_lf = my_lf.min(cap).min(deadline);
        // Roll-up: a summary's successors, constraint and deadline hold back each of its subtasks.
        if let Some(k) = summary(i) {
            let cap = start_cap.get(i).copied().unwrap_or(i64::MAX);
            for &c in k {
                if let Some(x) = lf.get_mut(c) {
                    *x = (*x).min(my_lf);
                }
                if let Some(x) = start_cap.get_mut(c) {
                    *x = (*x).min(cap);
                }
            }
            continue;
        }
        // Held to start by a summary's start-type successors (its start cap), and so to
        // finish its duration after: for As Late As Possible holds only.
        let cap = start_cap.get(i).copied().filter(|_| caps).unwrap_or(i64::MAX);
        let my_lf = if cap < late_start(i, my_lf) { my_lf.min(cap.saturating_add(d(i))) } else { my_lf };
        if let Some(x) = lf.get_mut(i) {
            *x = my_lf;
        }
        let my_ls = late_start(i, my_lf).min(cap);
        bound_preds(t, o, index, &mut lf, my_ls, my_lf, &d);
        cap_summary_preds(t, o, index, tree, &mut start_cap, my_ls, my_lf);
    }

    let mut ls: Vec<i64> = (0..n).map(|i| late_start(i, lf.get(i).copied().unwrap_or(end))).collect();
    // Roll-up of the late dates: inner summaries sit lower in the outline, so go bottom-up.
    for i in (0..n).rev() {
        if let Some(k) = summary(i) {
            roll_up(k, &mut ls, &mut lf, i);
        }
    }
    Late { lf, ls, dur }
}

/// The latest start each summary predecessor of a task may have by its start-to-start and
/// start-to-finish links, given the task's late start and finish: the start cap (see `backward`).
fn cap_summary_preds(t: &Task, o: &Days, index: &HashMap<TaskId, usize>, tree: &Tree, cap: &mut [i64], my_ls: i64, my_lf: i64) {
    for l in &t.preds {
        let Some(&j) = index.get(&l.pred) else { continue };
        if tree.summary(j).is_none() {
            continue;
        }
        let lag = l.lag.clamp(-MAX_MINUTES, MAX_MINUTES);
        let bound = match l.kind {
            LinkKind::SS => o.lags.before(my_ls, lag, false),
            LinkKind::SF => o.lags.before(my_lf, lag, true),
            LinkKind::FS | LinkKind::FF => continue,
        };
        if let Some(x) = cap.get_mut(j) {
            *x = (*x).min(bound);
        }
    }
}

/// Most rounds of holding As Late As Possible tasks at their late starts (see the module notes):
/// a later round is needed only when moving one changes a summary's span. Past it the last
/// round's dates stand, the same on every run.
const ALAP_ROUNDS: u32 = 4;

/// Most working days a schedule spans: past year 9999 from any start, so only a calendar of a
/// few working minutes a day can reach it. Bounds the calendar walk.
const MAX_CALENDAR_DAYS: usize = 4_000_000;

/// Working-minute offsets turned into dates and moments: the working days from the project start,
/// each with the working minutes before it.
struct Clock<'a> {
    /// The plan's working time, which the offsets count.
    cal: &'a crate::Calendar,
    days: Vec<(Date, i64)>,
}

impl Clock<'_> {
    /// The working day minute `off` falls in, and the minutes of that day's working time before it.
    /// An offset before the project start is its first working minute.
    fn find(&self, off: i64) -> Option<(Date, i64)> {
        let off = off.max(0);
        let k = self.days.partition_point(|&(_, before)| before <= off).checked_sub(1)?;
        self.days.get(k).map(|&(d, before)| (d, off - before))
    }

    fn date(&self, off: i64) -> Option<Date> {
        self.find(off).map(|(d, _)| d)
    }

    /// The moment a point is: the start of its working minute, or the end of the minute before.
    fn moment(&self, at: Point) -> Option<Moment> {
        let end = !at.1 && at.0 > 0;
        let (date, mut into) = self.find(if end { at.0 - 1 } else { at.0 })?;
        for t in self.cal.times_on(date) {
            let len = i64::from(t.minutes());
            if into < len {
                let minute = i64::from(t.from) + into + i64::from(end);
                return Some(Moment { date, minute: u16::try_from(minute).ok()? });
            }
            into -= len;
        }
        None
    }
}

/// The late finish each of a task's predecessors may have, given the task's late start and finish.
fn bound_preds(t: &Task, o: &Days, index: &HashMap<TaskId, usize>, lf: &mut [i64], my_ls: i64, my_lf: i64, d: &impl Fn(usize) -> i64) {
    for l in &t.preds {
        let Some(&j) = index.get(&l.pred) else { continue };
        let lag = l.lag.clamp(-MAX_MINUTES, MAX_MINUTES);
        let bound = match l.kind {
            LinkKind::FS => o.lags.before(my_ls, lag, false),
            LinkKind::SS => o.lags.before(my_ls, lag, false) + d(j),
            LinkKind::FF => o.lags.before(my_lf, lag, true),
            LinkKind::SF => o.lags.before(my_lf, lag, true) + d(j),
        };
        if let Some(x) = lf.get_mut(j) {
            *x = (*x).min(bound);
        }
    }
}

/// Roll-up: a summary's start is its subtasks' earliest, its finish their latest. `start` and
/// `finish` are early or late offsets.
fn roll_up(kids: &[usize], start: &mut [i64], finish: &mut [i64], summary: usize) {
    let s = kids.iter().filter_map(|&k| start.get(k).copied()).min().unwrap_or(0);
    let f = kids.iter().filter_map(|&k| finish.get(k).copied()).max().unwrap_or(s);
    if let (Some(a), Some(b)) = (start.get_mut(summary), finish.get_mut(summary)) {
        *a = s;
        *b = f.max(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_preds;

    /// A day of duration at the default 8 hours.
    const D: i64 = 480;

    fn date(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn critical_path_over_a_weekend() {
        // Monday 2026-01-05. A(3) -> B(2), A -> C(1), B,C -> D(0 milestone).
        let mut p = Project::new("t", date("2026-01-05"));
        let a = p.add_task("A", 3 * D).unwrap();
        let b = p.add_task("B", 2 * D).unwrap();
        let c = p.add_task("C", D).unwrap();
        let m = p.add_task("D", 0).unwrap();
        p.set_preds(b, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(c, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(m, parse_preds("2,3", &crate::Options::default()).unwrap()).unwrap();
        let s = schedule(&p).unwrap();
        let t = |id| s.tasks[&id];
        assert_eq!((t(a).start, t(a).finish), (date("2026-01-05"), date("2026-01-07")));
        // B: Thu, Fri.
        assert_eq!((t(b).start, t(b).finish), (date("2026-01-08"), date("2026-01-09")));
        assert!(t(a).critical && t(b).critical && t(m).critical);
        assert_eq!(t(c).slack, D);
        assert!(!t(c).critical);
        // The milestone sits on its predecessor's finish, Friday; one at the project start, on the start.
        assert_eq!((t(m).start, t(m).finish), (date("2026-01-09"), date("2026-01-09")));
        let first = p.add_task("Kick-off", 0).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&first].start, date("2026-01-05"));
        assert_eq!(s.finish, date("2026-01-09"));
    }

    #[test]
    fn link_kinds_and_lags() {
        let mut p = Project::new("t", date("2026-01-05"));
        let a = p.add_task("A", 4 * D).unwrap();
        let b = p.add_task("B", 2 * D).unwrap();
        p.set_preds(b, parse_preds("1SS+1", &crate::Options::default()).unwrap()).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&b].start, date("2026-01-06"));
        p.set_preds(b, parse_preds("1FF", &crate::Options::default()).unwrap()).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&b].finish, schedule(&p).unwrap().tasks[&a].finish);
        p.set_preds(b, parse_preds("1FS-2", &crate::Options::default()).unwrap()).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&b].start, date("2026-01-07"));
    }

    /// A summary over A (3d, Mon–Wed) and B (2d, after A, Thu–Fri), then C after the summary.
    fn phase() -> (Project, [TaskId; 4]) {
        let mut p = Project::new("t", date("2026-01-05"));
        let s = p.add_task("Phase", 99 * D).unwrap();
        let a = p.add_task("A", 3 * D).unwrap();
        let b = p.add_task("B", 2 * D).unwrap();
        let c = p.add_task("C", D).unwrap();
        p.indent(&[a, b]).unwrap();
        p.set_preds(b, parse_preds("2", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(c, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        (p, [s, a, b, c])
    }

    #[test]
    fn a_summary_rolls_up_its_subtasks_and_ignores_its_own_duration() {
        let (p, [s, a, b, c]) = phase();
        let sch = schedule(&p).unwrap();
        let t = |id| sch.tasks[&id];
        assert_eq!((t(s).start, t(s).finish), (date("2026-01-05"), date("2026-01-09")), "earliest start to latest finish");
        assert_eq!(sch.rolled_up.get(&s), Some(&(5 * D)), "working time between, not its own 99");
        assert_eq!(sch.rolled_up.len(), 1);
        // The summary as a predecessor: C follows the summary's finish, the following Monday.
        assert_eq!(t(c).start, date("2026-01-12"));
        assert!(t(s).critical && t(a).critical && t(b).critical && t(c).critical);
        assert_eq!(sch.finish, date("2026-01-12"));
    }

    #[test]
    fn summaries_nest_and_take_their_slack_from_their_subtasks() {
        // Phase { A(3); Sub { B(1); D(1) } }; E(5) alone sets the project finish.
        let mut p = Project::new("t", date("2026-01-05"));
        let phase = p.add_task("Phase", D).unwrap();
        let a = p.add_task("A", 3 * D).unwrap();
        let sub = p.add_task("Sub", D).unwrap();
        let b = p.add_task("B", D).unwrap();
        let dd = p.add_task("D", D).unwrap();
        let e = p.add_task("E", 5 * D).unwrap();
        p.indent(&[a, sub, b, dd]).unwrap();
        p.indent(&[b, dd]).unwrap();
        p.set_preds(dd, parse_preds("4", &crate::Options::default()).unwrap()).unwrap();
        let sch = schedule(&p).unwrap();
        let t = |id| sch.tasks[&id];
        assert_eq!((t(sub).start, t(sub).finish), (date("2026-01-05"), date("2026-01-06")));
        assert_eq!((t(phase).start, t(phase).finish), (date("2026-01-05"), date("2026-01-07")));
        assert_eq!((sch.rolled_up[&sub], sch.rolled_up[&phase]), (2 * D, 3 * D));
        assert!(t(e).critical);
        assert_eq!((t(a).slack, t(sub).slack, t(phase).slack), (2 * D, 3 * D, 2 * D));
        assert_eq!((t(phase).late_start, t(phase).late_finish), (date("2026-01-07"), date("2026-01-09")));
    }

    #[test]
    fn a_summary_of_milestones_has_no_duration() {
        let mut p = Project::new("t", date("2026-01-05"));
        let s = p.add_task("Gates", 4 * D).unwrap();
        let m = p.add_task("Gate", 0).unwrap();
        p.indent(&[m]).unwrap();
        let sch = schedule(&p).unwrap();
        assert_eq!(sch.rolled_up[&s], 0);
        assert_eq!(sch.tasks[&s].start, sch.tasks[&m].start);
    }

    fn at(d: &str, h: u16, m: u16) -> Moment {
        Moment { date: date(d), minute: h * 60 + m }
    }

    /// Starts and finishes are moments on the working times: a task starts at the start of its
    /// first working minute and finishes at the end of its last; a milestone after it sits at
    /// that end (17:00), one constrained to start on a date at the start of the day (8:00).
    #[test]
    fn starts_and_finishes_are_moments_on_the_working_times() {
        let mut p = Project::new("t", date("2026-01-05"));
        let a = p.add_task("A", 3 * D).unwrap();
        let m = p.add_task("M", 0).unwrap();
        let k = p.add_task("K", 0).unwrap();
        p.set_preds(m, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(k).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-01-12"));
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&a].start_at, s.tasks[&a].finish_at), (at("2026-01-05", 8, 0), at("2026-01-07", 17, 0)));
        assert_eq!((s.tasks[&m].start_at, s.tasks[&m].finish_at), (at("2026-01-07", 17, 0), at("2026-01-07", 17, 0)));
        assert_eq!((s.tasks[&k].start_at, s.tasks[&k].finish_at), (at("2026-01-12", 8, 0), at("2026-01-12", 8, 0)));
    }

    /// Part-day durations and lags count working minutes across the lunch break and the night.
    #[test]
    fn part_days_count_working_minutes() {
        let mut p = Project::new("t", date("2026-01-05"));
        let a = p.add_task("A", 240).unwrap();
        let b = p.add_task("B", D).unwrap();
        let c = p.add_task("C", 90).unwrap();
        p.set_preds(b, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(c, parse_preds("2FS+30m", &crate::Options::default()).unwrap()).unwrap();
        let s = schedule(&p).unwrap();
        // A Mon 8:00–12:00; B from 13:00, a working day, to Tue 12:00; C 30 minutes later, 13:30–15:00.
        assert_eq!(s.tasks[&a].finish_at, at("2026-01-05", 12, 0));
        assert_eq!((s.tasks[&b].start_at, s.tasks[&b].finish_at), (at("2026-01-05", 13, 0), at("2026-01-06", 12, 0)));
        assert_eq!((s.tasks[&c].start_at, s.tasks[&c].finish_at), (at("2026-01-06", 13, 30), at("2026-01-06", 15, 0)));
        assert_eq!(s.tasks[&a].slack, 0);
    }

    /// A short Friday (8:00–12:00) holds half a day of work: a 2-day task from Thursday works
    /// Thursday, Friday morning and Monday morning. Constraint dates on days off land on the
    /// working time either side: Finish No Later Than a Saturday is the end of Friday.
    #[test]
    fn working_times_set_how_much_a_day_holds() {
        let mut p = Project::new("t", date("2026-01-08"));
        p.calendar.set_weekday_times(4, vec![crate::parse_working_time("8:00-12:00").unwrap()]).unwrap();
        let a = p.add_task("A", 2 * D).unwrap();
        let b = p.add_task("B", D).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::FinishNoLaterThan(date("2026-01-10"));
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&a].start_at, s.tasks[&a].finish_at), (at("2026-01-08", 8, 0), at("2026-01-12", 12, 0)));
        assert_eq!(s.tasks[&b].late_finish, date("2026-01-09"));
        // B must finish by Friday 12:00, so it may start as late as Thursday 12:00: 4 hours of slack.
        assert_eq!(s.tasks[&b].slack, 240);
    }

    /// Issue #74: a milestone Start No Earlier Than a Saturday sits at Monday 8:00. A summary
    /// finish-to-finish after it, over one 1-day subtask, finishes at that moment too (Friday
    /// 8:00 – Monday 8:00, a day of working time), not at Friday 17:00 before it; so does a task
    /// finish-to-finish after the summary. Working time, and so slack, is the same either way.
    #[test]
    fn a_finish_to_finish_successor_never_finishes_before_a_milestone_at_the_start_of_a_day() {
        let mut p = Project::new("t", date("2026-01-05"));
        let m = p.add_task("M", 0).unwrap();
        let s = p.add_task("S", 0).unwrap();
        let a = p.add_task("A", D).unwrap();
        let b = p.add_task("B", D).unwrap();
        p.task_mut(a).unwrap().outline_level = 2;
        p.task_mut(m).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-01-10"));
        p.set_preds(s, parse_preds("1FF", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(b, parse_preds("2FF", &crate::Options::default()).unwrap()).unwrap();
        let sch = schedule(&p).unwrap();
        let t = |id| sch.tasks[&id];
        assert_eq!((t(m).start_at, t(m).finish_at), (at("2026-01-12", 8, 0), at("2026-01-12", 8, 0)));
        for id in [s, a, b] {
            assert_eq!((t(id).start_at, t(id).finish_at), (at("2026-01-09", 8, 0), at("2026-01-12", 8, 0)), "{id:?}");
        }
        assert_eq!(t(a).slack, 0);
        assert_eq!(sch.finish, date("2026-01-12"));
    }

    /// Issue #60: with a lag or lead, a finish-to-finish or start-to-finish successor of a
    /// milestone at the start of a day finishes at the end of working time, as files from M1 did:
    /// a day after Wednesday 8:00 is the end of Wednesday, not Thursday 8:00, and a day before it
    /// the end of Monday. With no lag it finishes at the milestone's moment (#74).
    #[test]
    fn a_lag_after_a_milestone_at_the_start_of_a_day_ends_at_the_end_of_working_time() {
        let mut p = Project::new("t", date("2026-01-05"));
        let m = p.add_task("M", 0).unwrap();
        p.task_mut(m).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-01-07"));
        let cases = [
            ("1FF+1d", "2026-01-07", 8, "2026-01-07", 17),
            ("1SF+1d", "2026-01-07", 8, "2026-01-07", 17),
            ("1FF-1d", "2026-01-05", 8, "2026-01-05", 17),
        ];
        let ids: Vec<TaskId> = cases
            .iter()
            .map(|(preds, ..)| {
                let id = p.add_task("T", D).unwrap();
                p.set_preds(id, parse_preds(preds, &crate::Options::default()).unwrap()).unwrap();
                id
            })
            .collect();
        let none = p.add_task("T", D).unwrap();
        p.set_preds(none, parse_preds("1FF", &crate::Options::default()).unwrap()).unwrap();
        let sch = schedule(&p).unwrap();
        assert_eq!(sch.tasks[&m].start_at, at("2026-01-07", 8, 0));
        for (id, (preds, sd, sh, fd, fh)) in ids.iter().zip(cases) {
            let t = sch.tasks[id];
            assert_eq!((t.start_at, t.finish_at), (at(sd, sh, 0), at(fd, fh, 0)), "{preds}");
            assert_eq!((t.start, t.finish), (date(sd), date(fd)), "{preds}: a one-day task on one day");
        }
        assert_eq!(sch.tasks[&none].finish_at, at("2026-01-07", 8, 0), "no lag: the milestone's moment");
    }

    #[test]
    fn a_summary_milestone_must_start_on_has_no_late_start_before_its_start() {
        let mut p = Project::new("t", date("2026-01-05"));
        let sum = p.add_task("T0", 0).unwrap();
        let sub = p.add_task("T1", 0).unwrap();
        p.task_mut(sub).unwrap().outline_level = 2;
        p.task_mut(sum).unwrap().constraint = Constraint::MustStartOn(date("2026-01-06"));
        for n in ["Ann", "Bob", "Cat"] {
            p.add_resource(Some(n), crate::ResourceType::Work, None).unwrap();
        }
        let sch = schedule(&p).unwrap();
        for id in [sum, sub] {
            let t = sch.tasks[&id];
            assert!(t.slack < 0 || t.late_start >= t.start, "{id:?}: {t:?}");
        }
    }

    #[test]
    fn a_calendar_with_no_working_days_is_an_error() {
        let mut p = Project::new("t", date("2026-01-05"));
        p.add_task("A", D).unwrap();
        p.calendar.working = [false; 7];
        assert!(schedule(&p).is_err());
    }

    proptest::proptest! {
        /// Any outline with any links and constraints (as a damaged file could hold them, loops and
        /// summary-to-own-subtask links included) schedules or reports an error, never panics, and
        /// gives the same dates twice.
        #[test]
        fn summaries_with_links_and_constraints_never_panic(
            levels in proptest::collection::vec(0u32..5, 1..10),
            links in proptest::collection::vec((0usize..10, 0u32..12, 0u8..4, -3i64..4), 0..12),
            constraints in proptest::collection::vec((0usize..10, 0u8..8, 0i64..30), 0..5),
        ) {
            let mut p = Project::new("t", date("2026-01-05"));
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), (i % 4) as i64 * D).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let Some(&id) = ids.get(succ) {
                    p.task_mut(id).unwrap().preds.push(crate::Link { pred: TaskId(pred), kind: kinds[usize::from(kind)], lag: lag * D, lag_unit: crate::DurationUnit::Days });
                }
            }
            for (row, ty, day) in constraints {
                let d = date("2026-01-01").add_days(day).unwrap();
                let c = [Constraint::Asap, Constraint::StartNoEarlierThan(d), Constraint::FinishNoEarlierThan(d), Constraint::StartNoLaterThan(d),
                    Constraint::FinishNoLaterThan(d), Constraint::MustStartOn(d), Constraint::MustFinishOn(d), Constraint::AsLateAsPossible][usize::from(ty)];
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = c;
                }
            }
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
        }
    }

    proptest::proptest! {
        /// Plans with links, constraints and summaries whose tasks have work resources on calendars
        /// of their own (leave, short and non-working weekdays, worked Saturdays): never a panic,
        /// the same dates twice, and every task spans its assignments, which each work as long as
        /// they should on their resource's calendar.
        #[test]
        fn resource_calendars_never_panic_and_tasks_span_their_assignments(
            levels in proptest::collection::vec(0u32..3, 1..10),
            durations in proptest::collection::vec(0i64..2000, 10),
            links in proptest::collection::vec((0usize..10, 0u32..12, 0u8..4, -2i64..3), 0..10),
            constraints in proptest::collection::vec((0usize..10, 0u8..8, 0i64..30), 0..4),
            leave in proptest::collection::vec((0usize..3, 0i64..40, 0u8..5), 0..12),
            weeks in proptest::collection::vec((0usize..3, 0usize..7, 0u8..5), 0..6),
            assigned in proptest::collection::vec((0usize..10, 0usize..3, 1u32..30_000), 0..14),
        ) {
            let mut p = Project::new("t", date("2026-01-05"));
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i]).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let Some(&id) = ids.get(succ) {
                    let _ = p.set_preds(id, vec![crate::Link { pred: TaskId(pred), kind: kinds[usize::from(kind)], lag: lag * D, lag_unit: crate::DurationUnit::Days }]);
                }
            }
            for (row, ty, day) in constraints {
                let d = date("2026-01-01").add_days(day).unwrap();
                let c = [Constraint::Asap, Constraint::StartNoEarlierThan(d), Constraint::FinishNoEarlierThan(d), Constraint::StartNoLaterThan(d),
                    Constraint::FinishNoLaterThan(d), Constraint::MustStartOn(d), Constraint::MustFinishOn(d), Constraint::AsLateAsPossible][usize::from(ty)];
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = c;
                }
            }
            let people: Vec<crate::ResourceId> =
                ["Ann", "Bob", "Cat"].iter().map(|n| p.add_resource(Some(n), crate::ResourceType::Work, None).unwrap()).collect();
            // Leave, short days, and time outside the project's: worked weekends and holidays,
            // early mornings and evenings.
            let t = |s: &str| crate::parse_working_time(s).unwrap();
            let morning = vec![t("8:00-12:00")];
            let long_day = vec![t("6:00-10:00"), t("14:00-20:00")];
            for (r, day, kind) in leave {
                let times = [vec![], morning.clone(), vec![t("9:00-13:00")], crate::DEFAULT_WORKING_TIMES.to_vec(), long_day.clone()][usize::from(kind)].clone();
                let _ = p.set_resource_exception(people[r], date("2026-01-05").add_days(day).unwrap(), times);
            }
            for (r, weekday, kind) in weeks {
                let times = [None, Some(vec![]), Some(morning.clone()), Some(crate::DEFAULT_WORKING_TIMES.to_vec()), Some(long_day.clone())][usize::from(kind)].clone();
                let _ = p.set_resource_weekday_times(people[r], weekday, times);
            }
            for (row, r, units) in assigned {
                if let Some(&id) = ids.get(row) {
                    let _ = p.assign(id, people[r], Some(crate::Units::Work(units)));
                }
            }
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
            let Ok(sch) = first else { return Ok(()) };
            // Every summary spans its subtasks; nothing with slack to spare starts late before it starts.
            let outline = Outline::of(&p);
            for (row, t) in p.tasks.iter().enumerate() {
                let me = sch.tasks[&t.id];
                if me.slack >= 0 {
                    proptest::prop_assert!(me.late_start >= me.start, "{} late start {:?} before start {:?}", t.name, me.late_start, me.start);
                }
                if outline.is_summary(row) {
                    for sub in p.tasks.get(row + 1..outline.subtree_end(row)).into_iter().flatten() {
                        let s = sch.tasks[&sub.id];
                        proptest::prop_assert!(me.start_at <= s.start_at && s.finish_at <= me.finish_at, "{} doesn't span {}", t.name, sub.name);
                    }
                } else if t.duration > 0 && !sch.assignments.keys().any(|(task, _)| *task == t.id) {
                    // On the project calendar, whatever the resources work: its duration there,
                    // from the start of a working minute of the project's.
                    let cal = &p.calendar;
                    proptest::prop_assert_eq!(cal.count_to(p.start, me.finish_at) - cal.count_to(p.start, me.start_at), t.duration, "{}", t.name);
                    proptest::prop_assert!(cal.times_on(me.start_at.date).iter().any(|w| w.from <= me.start_at.minute && me.start_at.minute < w.to), "{} starts outside the project's time", t.name);
                }
            }
            for ((task, r), (a, b)) in &sch.assignments {
                let t = sch.tasks[task];
                proptest::prop_assert!(t.start_at <= *a && *b <= t.finish_at, "{task:?} doesn't span {r:?}");
                let x = p.assignments_of(*task).find(|x| x.resource == *r).unwrap();
                let cal = p.resource_calendar(*r).unwrap();
                proptest::prop_assert_eq!(cal.count_to(p.start, *b) - cal.count_to(p.start, *a), x.duration, "{:?} on {:?}", r, task);
            }
        }
    }

    /// The last working day on or before `d`: where a finish-type date lands.
    fn workday_back(p: &Project, d: Date) -> Date {
        let mut d = d;
        for _ in 0..7 {
            if p.calendar.is_workday(d) {
                break;
            }
            d = d.add_days(-1).unwrap();
        }
        d
    }

    /// Nested summaries 40 deep, each Finish No Earlier Than a later date than the one inside it,
    /// over a subtask fixed by Must Start On and one linked after it: the searches stay within
    /// their bounds, the outermost lands on its date, and the dates come out the same twice.
    #[test]
    fn deeply_nested_finish_holds_are_bounded_and_land_on_their_dates() {
        let mut p = Project::new("t", date("2026-01-05"));
        let depth = 40u32;
        for l in 0..depth {
            let id = p.add_task(format!("S{l}"), D).unwrap();
            let t = p.task_mut(id).unwrap();
            t.outline_level = l + 1;
            t.constraint = Constraint::FinishNoEarlierThan(date("2026-03-02").add_days(i64::from(depth - l)).unwrap());
        }
        let a = p.add_task("A", 2 * D).unwrap();
        let b = p.add_task("B", 3 * D).unwrap();
        for id in [a, b] {
            p.task_mut(id).unwrap().outline_level = depth + 1;
        }
        p.task_mut(a).unwrap().constraint = Constraint::MustStartOn(date("2026-01-05"));
        p.set_preds(b, parse_preds(&a.0.to_string(), &crate::Options::default()).unwrap()).unwrap();
        let first = schedule(&p).unwrap();
        assert_eq!(first, schedule(&p).unwrap());
        let outer = p.tasks[0].id;
        let cd = date("2026-03-02").add_days(i64::from(depth)).unwrap();
        assert_eq!(p.tasks[0].constraint, Constraint::FinishNoEarlierThan(cd));
        assert_eq!(first.tasks[&outer].finish, workday_back(&p, cd));
    }

    proptest::proptest! {
        /// Finish-type holds on summaries (Finish No Earlier Than, finish-to-finish and
        /// start-to-finish links into them) over subtasks that are As Soon As Possible or Start No
        /// Earlier Than: every such summary finishes on or after its date, never panics, and gives
        /// the same dates twice.
        #[test]
        fn finish_holds_on_summaries_are_met_and_deterministic(
            levels in proptest::collection::vec(0u32..5, 1..12),
            links in proptest::collection::vec((0usize..12, 0u32..14, 0u8..4, -3i64..4), 0..14),
            constraints in proptest::collection::vec((0usize..12, 0u8..2, 0i64..40), 0..6),
            durations in proptest::collection::vec(0i64..6, 12),
        ) {
            let mut p = Project::new("t", date("2026-01-05"));
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i] * D).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let Some(&id) = ids.get(succ) {
                    p.task_mut(id).unwrap().preds.push(crate::Link { pred: TaskId(pred), kind: kinds[usize::from(kind)], lag: lag * D, lag_unit: crate::DurationUnit::Days });
                }
            }
            for (row, ty, day) in constraints {
                let d = date("2026-01-01").add_days(day).unwrap();
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint =
                        if ty == 0 { Constraint::StartNoEarlierThan(d) } else { Constraint::FinishNoEarlierThan(d) };
                }
            }
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
            let Ok(sch) = first else { return Ok(()) };
            for t in p.tasks.iter().filter(|t| p.is_summary(t.id)) {
                let finish = sch.tasks[&t.id].finish;
                if let Constraint::FinishNoEarlierThan(cd) = t.constraint
                    && cd >= p.start
                {
                    proptest::prop_assert!(finish >= workday_back(&p, cd), "{} finishes {finish:?} before {cd:?}", t.name);
                }
                for l in t.preds.iter().filter(|l| l.kind == LinkKind::FF && l.lag == 0) {
                    let Some(pd) = sch.tasks.get(&l.pred) else { continue };
                    proptest::prop_assert!(finish >= pd.finish, "{} finishes {finish:?} before its FF predecessor", t.name);
                }
            }
        }
    }

    /// The plan scheduled twice: as it is, and with Ann's own `weekday` set to exactly the
    /// project calendar's times for it, which changes nothing she works. Her tasks are then walked
    /// on her calendar rather than counted as plain offsets; the dates must not care.
    fn with_and_without_own_weekday(p: &Project, ann: crate::ResourceId, weekday: usize) -> (Schedule, Schedule) {
        let mut own = p.clone();
        own.set_resource_weekday_times(ann, weekday, Some(p.calendar.weekday_times(weekday).to_vec())).unwrap();
        (schedule(p).unwrap(), schedule(&own).unwrap())
    }

    fn tuesday() -> usize {
        usize::from(date("2026-03-03").weekday())
    }

    /// Monday 2026-03-02. P (1 day) → A (3 days, Ann), A Finish No Later Than Tuesday: A may start
    /// as late as a day before the project start, so it has −2 days of slack (LS −1 day, early
    /// start day 1), and P, which must finish by then, −2 days too. Walked back on Ann's calendar
    /// the late start used to stop at the project start (−1 day for A, 0 for P).
    #[test]
    fn a_late_start_before_the_project_start_gives_negative_slack_on_a_resource_calendar() {
        let mut p = Project::new("t", date("2026-03-02"));
        let pre = p.add_task("P", D).unwrap();
        let a = p.add_task("A", 3 * D).unwrap();
        p.set_preds(a, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(a).unwrap().constraint = Constraint::FinishNoLaterThan(date("2026-03-03"));
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.assign(a, ann, Some(crate::Units::Work(10_000))).unwrap();
        let (plain, own) = with_and_without_own_weekday(&p, ann, tuesday());
        assert_eq!((plain.tasks[&pre].slack, plain.tasks[&a].slack), (-2 * D, -2 * D));
        assert_eq!(own.tasks, plain.tasks);
    }

    /// B (3 days, Ann) finish-to-finish after A (1 day) would start two days before the project
    /// start, so the project start drives it, not the link, on Ann's calendar too (her walk back
    /// used to stop at the start, tie with it and name the link).
    #[test]
    fn a_link_that_reaches_before_the_project_start_does_not_drive_on_a_resource_calendar() {
        let mut p = Project::new("t", date("2026-03-02"));
        p.add_task("A", D).unwrap();
        let b = p.add_task("B", 3 * D).unwrap();
        p.set_preds(b, parse_preds("1FF", &crate::Options::default()).unwrap()).unwrap();
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.assign(b, ann, Some(crate::Units::Work(10_000))).unwrap();
        let (plain, own) = with_and_without_own_weekday(&p, ann, tuesday());
        assert_eq!(plain.tasks[&b].driver, Driver::ProjectStart);
        assert_eq!(own.tasks, plain.tasks);
    }

    /// B (1 day, Ann) start-to-finish after a milestone that must start on Wednesday (8:00)
    /// finishes at that moment, not at Tuesday 17:00 (the same working minute), on Ann's calendar
    /// too: the walk's finish used to keep the end of the day before.
    #[test]
    fn a_finish_held_to_the_start_of_a_day_is_that_moment_on_a_resource_calendar() {
        let mut p = Project::new("t", date("2026-03-02"));
        let m = p.add_task("M", 0).unwrap();
        p.task_mut(m).unwrap().constraint = Constraint::MustStartOn(date("2026-03-04"));
        let b = p.add_task("B", D).unwrap();
        p.set_preds(b, parse_preds("1SF", &crate::Options::default()).unwrap()).unwrap();
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.assign(b, ann, Some(crate::Units::Work(10_000))).unwrap();
        let (plain, own) = with_and_without_own_weekday(&p, ann, tuesday());
        assert_eq!((plain.tasks[&b].start_at, plain.tasks[&b].finish_at), (at("2026-03-03", 8, 0), at("2026-03-04", 8, 0)));
        assert_eq!(own.tasks, plain.tasks);
    }

    /// Monday 2026-03-02; Cat also works Saturday mornings (8:00-12:00). Summary S, Start No
    /// Earlier Than Monday 9th, over milestone M; B (2 hours, Cat) after S, Start No Later Than
    /// Saturday 7th, so it starts Saturday 8:00. S and M must finish by then: the end of Friday,
    /// the same working minute on the project calendar as Monday 8:00, where they are. No slack,
    /// and the late dates are Monday, not Friday (they used to be Friday: a late start before the
    /// start with no negative slack).
    #[test]
    fn a_milestone_with_no_slack_keeps_its_late_dates_on_its_day_beside_a_resource_saturday() {
        let mut p = Project::new("t", date("2026-03-02"));
        let s = p.add_task("S", 0).unwrap();
        p.task_mut(s).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-03-09"));
        let m = p.add_task("M", 0).unwrap();
        p.task_mut(m).unwrap().outline_level = 2;
        let b = p.add_task("B", 120).unwrap();
        p.set_preds(b, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::StartNoLaterThan(date("2026-03-07"));
        let cat = p.add_resource(Some("Cat"), crate::ResourceType::Work, None).unwrap();
        p.set_resource_weekday_times(cat, 5, Some(vec![crate::parse_working_time("8:00-12:00").unwrap()])).unwrap();
        p.assign(b, cat, Some(crate::Units::Work(10_000))).unwrap();
        let sch = schedule(&p).unwrap();
        assert_eq!(sch.tasks[&b].start_at, at("2026-03-07", 8, 0));
        for id in [s, m] {
            let t = sch.tasks[&id];
            assert_eq!((t.start, t.slack), (date("2026-03-09"), 0), "{id:?}");
            assert_eq!((t.late_start, t.late_finish), (date("2026-03-09"), date("2026-03-09")), "{id:?}");
        }
    }

    /// As above, but the summary holds A (1 hour, Cat), and milestone B is start-to-start after
    /// the summary, Start No Later Than Saturday 7th. Walked back on Cat's calendar A could start
    /// Saturday 8:00, four of her hours before Monday 8:00, but slack counts on the project
    /// calendar, where those are the same minute: no slack, and late dates on Monday, not
    /// Saturday.
    #[test]
    fn a_late_start_before_the_start_only_by_a_resources_own_time_is_no_slack() {
        let mut p = Project::new("t", date("2026-03-02"));
        let s = p.add_task("S", 0).unwrap();
        p.task_mut(s).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-03-09"));
        let a = p.add_task("A", 60).unwrap();
        p.task_mut(a).unwrap().outline_level = 2;
        let b = p.add_task("B", 0).unwrap();
        p.set_preds(b, parse_preds("1SS", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::StartNoLaterThan(date("2026-03-07"));
        let cat = p.add_resource(Some("Cat"), crate::ResourceType::Work, None).unwrap();
        p.set_resource_weekday_times(cat, 5, Some(vec![crate::parse_working_time("8:00-12:00").unwrap()])).unwrap();
        p.assign(a, cat, Some(crate::Units::Work(10_000))).unwrap();
        let sch = schedule(&p).unwrap();
        let t = sch.tasks[&a];
        assert_eq!((t.start, t.slack), (date("2026-03-09"), 0));
        assert_eq!((t.late_start, t.late_finish), (date("2026-03-09"), date("2026-03-09")));
    }

    proptest::proptest! {
        /// A resource whose own weekday is exactly the project calendar's times for it works just
        /// as one with no calendar of its own, so the plan schedules the same: every task's dates,
        /// late dates, slack and driver, the finish and the summaries' durations. Plans with
        /// summaries, links with lags and leads, every constraint type (dates before the start
        /// too, As Late As Possible), deadlines, a project holiday and the other resource's leave.
        #[test]
        fn a_resource_weekday_equal_to_the_projects_changes_no_dates(
            levels in proptest::collection::vec(0u32..3, 2..9),
            durations in proptest::collection::vec(0i64..9, 9),
            links in proptest::collection::vec((0usize..9, 0usize..9, 0u8..4, -2i64..3), 0..9),
            constraints in proptest::collection::vec((0usize..9, 0u8..8, -3i64..16), 0..4),
            deadlines in proptest::collection::vec((0usize..9, 0i64..14), 0..2),
            assigned in proptest::collection::vec((0usize..9, 0usize..2, 0usize..4), 0..10),
            holiday in proptest::option::of(0i64..10),
            leave in proptest::option::of(0i64..10),
            weekday in 0usize..7,
        ) {
            let start = date("2026-03-02");
            let mut p = Project::new("t", start);
            if let Some(day) = holiday {
                p.calendar.add_exception(start.add_days(day).unwrap(), false).unwrap();
            }
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i] * 240).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let (Some(&s), Some(&pr)) = (ids.get(succ), ids.get(pred)) {
                    let _ = p.set_preds(s, vec![crate::Link { pred: pr, kind: kinds[usize::from(kind)], lag: lag * 240, lag_unit: crate::DurationUnit::Hours }]);
                }
            }
            for (row, ty, day) in constraints {
                let d = start.add_days(day).unwrap();
                let c = [Constraint::Asap, Constraint::StartNoEarlierThan(d), Constraint::FinishNoEarlierThan(d), Constraint::StartNoLaterThan(d),
                    Constraint::FinishNoLaterThan(d), Constraint::MustStartOn(d), Constraint::MustFinishOn(d), Constraint::AsLateAsPossible][usize::from(ty)];
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = c;
                }
            }
            for (row, day) in deadlines {
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().deadline = Some(start.add_days(day).unwrap());
                }
            }
            let people: Vec<crate::ResourceId> =
                ["Ann", "Bob"].iter().map(|n| p.add_resource(Some(n), crate::ResourceType::Work, None).unwrap()).collect();
            for (row, r, units) in assigned {
                if let Some(&id) = ids.get(row) {
                    let _ = p.assign(id, people[r], Some(crate::Units::Work([2500, 5000, 10_000, 20_000][units])));
                }
            }
            if let Some(day) = leave {
                p.set_resource_exception(people[1], start.add_days(day).unwrap(), vec![]).unwrap();
            }
            let mut own = p.clone();
            own.set_resource_weekday_times(people[0], weekday, Some(p.calendar.weekday_times(weekday).to_vec())).unwrap();
            match (schedule(&p), schedule(&own)) {
                (Ok(a), Ok(b)) => {
                    for (id, x) in &a.tasks {
                        proptest::prop_assert_eq!(Some(x), b.tasks.get(id), "{:?}", id);
                    }
                    proptest::prop_assert_eq!(a.tasks.len(), b.tasks.len());
                    proptest::prop_assert_eq!((a.finish, a.rolled_up), (b.finish, b.rolled_up));
                }
                (a, b) => proptest::prop_assert_eq!(a.err(), b.err()),
            }
        }
    }

    /// The worked example in the module notes: B (1 day, As Late As Possible) → C (2 days), beside
    /// A (5 days). B is held at its late start, Wednesday; C follows, Thursday–Friday; neither
    /// has slack and the finish stays Friday.
    #[test]
    fn as_late_as_possible_takes_the_late_dates() {
        let mut p = Project::new("t", date("2026-01-05"));
        p.add_task("A", 5 * D).unwrap();
        let b = p.add_task("B", D).unwrap();
        let c = p.add_task("C", 2 * D).unwrap();
        p.set_preds(c, parse_preds("2", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::AsLateAsPossible;
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&b].start_at, s.tasks[&b].finish_at), (at("2026-01-07", 8, 0), at("2026-01-07", 17, 0)));
        assert_eq!((s.tasks[&c].start, s.tasks[&c].finish), (date("2026-01-08"), date("2026-01-09")));
        assert_eq!((s.tasks[&b].slack, s.tasks[&c].slack), (0, 0));
        assert_eq!(s.finish, date("2026-01-09"));
    }

    proptest::proptest! {
        /// Plans with summaries, links with lags and leads, Start No Earlier Than dates, deadlines
        /// and a resource on leave, some tasks As Late As Possible: the same dates twice, no
        /// later project finish than with every task As Soon As Possible, no task earlier than it
        /// would be then (unless a summary has a finish-type link), and each As Late As Possible task (not a summary) with no slack left
        /// unless its links hold it past its late start.
        #[test]
        fn as_late_as_possible_keeps_the_finish_and_moves_nothing_earlier(
            levels in proptest::collection::vec(0u32..3, 1..10),
            durations in proptest::collection::vec(0i64..9, 10),
            links in proptest::collection::vec((0usize..10, 0usize..10, 0u8..4, -2i64..3), 0..10),
            late in proptest::collection::vec(0usize..10, 1..5),
            snet in proptest::collection::vec((0usize..10, 0i64..12), 0..3),
            deadlines in proptest::collection::vec((0usize..10, 0i64..14), 0..2),
            assigned in proptest::collection::vec(0usize..10, 0..4),
            leave in proptest::option::of(0i64..10),
        ) {
            let start = date("2026-03-02");
            let mut p = Project::new("t", start);
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i] * 240).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let (Some(&s), Some(&pr)) = (ids.get(succ), ids.get(pred)) {
                    let _ = p.set_preds(s, vec![crate::Link { pred: pr, kind: kinds[usize::from(kind)], lag: lag * 240, lag_unit: crate::DurationUnit::Hours }]);
                }
            }
            for (row, day) in snet {
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = Constraint::StartNoEarlierThan(start.add_days(day).unwrap());
                }
            }
            for (row, day) in deadlines {
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().deadline = Some(start.add_days(day).unwrap());
                }
            }
            let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
            for row in assigned {
                if let Some(&id) = ids.get(row) {
                    let _ = p.assign(id, ann, Some(crate::Units::Work(10_000)));
                }
            }
            if let Some(day) = leave {
                p.set_resource_exception(ann, start.add_days(day).unwrap(), vec![]).unwrap();
            }
            for row in late {
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = Constraint::AsLateAsPossible;
                }
            }
            // The same plan with those tasks As Soon As Possible.
            let mut soon = p.clone();
            for t in soon.tasks.iter_mut().filter(|t| t.constraint == Constraint::AsLateAsPossible) {
                t.constraint = Constraint::Asap;
            }
            let asap = schedule(&soon);
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
            let (Ok(asap), Ok(alap)) = (asap, first) else { return Ok(()) };
            // The project doesn't finish later: every task finishes by the latest finish as soon as
            // possible, counted in working minutes (the end of a working day and the start of the
            // next are the same working minute, which a milestone can show either way: see
            // `moments`).
            let at = |m: Moment| p.calendar.count_to(p.start, m);
            let end = asap.tasks.values().map(|d| at(d.finish_at)).max().unwrap_or(0);
            for t in &p.tasks {
                proptest::prop_assert!(at(alap.tasks[&t.id].finish_at) <= end, "{} finishes after the project", t.name);
            }
            // A finish-type link into a summary holds its subtasks only as much as its finish
            // needs: an As Late As Possible subtask finishing late lets the others start earlier.
            let finish_holds = p.tasks.iter().any(|t| p.is_summary(t.id) && t.preds.iter().any(|l| matches!(l.kind, LinkKind::FF | LinkKind::SF)));
            // A start-to-start or start-to-finish link from a summary holds an As Late As Possible
            // subtask before its late start (its start cap: see `backward`), so it keeps some
            // slack; and a task walked on a resource calendar spans its leave once it moves, which
            // the late dates of its start-type successors count. Otherwise ES = LS exactly.
            let start_caps = !p.assignments.is_empty()
                || p.tasks.iter().any(|t| t.preds.iter().any(|l| matches!(l.kind, LinkKind::SS | LinkKind::SF) && p.is_summary(l.pred)));
            for t in &p.tasks {
                let (a, b) = (&asap.tasks[&t.id], &alap.tasks[&t.id]);
                if !finish_holds {
                    proptest::prop_assert!(b.start_at >= a.start_at, "{} moved earlier: {:?} before {:?}", t.name, b.start_at, a.start_at);
                }
                if t.constraint == Constraint::AsLateAsPossible && !p.is_summary(t.id) && b.driver == Driver::Constraint && !start_caps {
                    proptest::prop_assert_eq!(b.slack, 0, "{} keeps slack", t.name);
                }
            }
        }
    }
}
