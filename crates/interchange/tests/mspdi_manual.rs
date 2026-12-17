//! Invented MSPDI plans exercising manual-date conversion and known day-level parity limits.
use projectcraft_interchange::model::{self, Constraint, TaskId};
use projectcraft_interchange::{Format, Import, Outcome, import};

fn read(tasks: &str, extra: &str) -> Import {
    let xml = format!("<Project><StartDate>2026-03-02T08:00:00</StartDate>{extra}<Tasks>{tasks}</Tasks></Project>");
    import(Format::Mspdi, xml.as_bytes()).unwrap()
}

fn task(uid: u32, duration: &str, fields: &str) -> String {
    format!(
        "<Task><UID>{uid}</UID><ID>{uid}</ID><Name>Lantern {uid}</Name><OutlineLevel>1</OutlineLevel>\
         <Duration>{duration}</Duration><DurationFormat>7</DurationFormat>{fields}</Task>"
    )
}

fn manual(start: &str, finish: &str) -> String {
    format!("<Manual>1</Manual><Start>{start}</Start><Finish>{finish}</Finish>")
}

fn dates(i: &Import, uid: u32) -> (String, String) {
    let schedule = model::schedule(&i.project).unwrap();
    let t = &schedule.tasks[&TaskId(uid)];
    (t.start.to_string(), t.finish.to_string())
}

fn assert_dates(i: &Import, uid: u32, start: &str, finish: &str) {
    assert_eq!(dates(i, uid), (start.into(), finish.into()));
}

#[test]
fn manual_leaves_pin_start_and_lengthen_or_shorten_duration_to_finish() {
    let fields = manual("2026-03-06T08:00:00", "2026-03-10T17:00:00");
    let i = read(&(task(1, "PT8H", &fields) + &task(2, "PT80H", &fields)), "");
    for t in &i.project.tasks {
        assert_eq!(t.constraint, Constraint::MustStartOn("2026-03-06".parse().unwrap()));
        assert_eq!(t.duration, 24 * 60, "weekend is not working time");
        assert_dates(&i, t.id.0, "2026-03-06", "2026-03-10");
    }
    assert_eq!(i.report.lines.iter().filter(|l| l.feature == "Manually scheduled").count(), 1);
    assert!(!i.report.lines.iter().any(|l| l.outcome == Outcome::DatesDiffer));
}

#[test]
fn manual_start_overrides_a_conflicting_link_without_removing_it() {
    let predecessor = task(1, "PT80H", "");
    let fields = manual("2026-03-05", "2026-03-06") + "<PredecessorLink><PredecessorUID>1</PredecessorUID><Type>1</Type></PredecessorLink>";
    let i = read(&(predecessor + &task(2, "PT8H", &fields)), "");
    assert_dates(&i, 2, "2026-03-05", "2026-03-06");
    assert_eq!(i.project.task(TaskId(2)).unwrap().preds.len(), 1);
    assert!(model::schedule(&i.project).unwrap().tasks[&TaskId(2)].constraint_conflict);
}

#[test]
fn manual_duration_counts_calendar_exceptions() {
    let extra = "<CalendarUID>1</CalendarUID><Calendars><Calendar><UID>1</UID><IsBaseCalendar>1</IsBaseCalendar>\
        <Exceptions><Exception><Name>Lantern holiday</Name><TimePeriod><FromDate>2026-03-06T00:00:00</FromDate>\
        <ToDate>2026-03-06T00:00:00</ToDate></TimePeriod><DayWorking>0</DayWorking></Exception></Exceptions></Calendar></Calendars>";
    let i = read(&task(1, "PT8H", &manual("2026-03-05", "2026-03-09")), extra);
    assert_dates(&i, 1, "2026-03-05", "2026-03-09");
    assert_eq!(i.project.task(TaskId(1)).unwrap().duration, 960);
}

#[test]
fn manual_finish_times_keep_finish_to_start_successors_off_the_file_day() {
    let tasks = task(1, "PT4H", &manual("2026-03-02T13:00:00", "2026-03-02T17:00:00"))
        + &task(2, "PT8H", "<PredecessorLink><PredecessorUID>1</PredecessorUID><Type>1</Type></PredecessorLink>")
        + &task(3, "PT0H", &format!("{}<Milestone>1</Milestone>", manual("2026-03-02T17:00:00", "2026-03-02T17:00:00")))
        + &task(4, "PT8H", "<PredecessorLink><PredecessorUID>3</PredecessorUID><Type>1</Type></PredecessorLink>")
        + &task(5, "PT12H", &manual("2026-03-02T13:00:00", "2026-03-03T17:00:00"))
        + &task(6, "PT8H", "<PredecessorLink><PredecessorUID>5</PredecessorUID><Type>1</Type></PredecessorLink>");
    let i = read(&tasks, "");

    assert_eq!(i.project.task(TaskId(1)).unwrap().duration, 480);
    assert_eq!(i.project.task(TaskId(3)).unwrap().duration, 0);
    assert_eq!(i.project.task(TaskId(5)).unwrap().duration, 960);
    assert_dates(&i, 1, "2026-03-02", "2026-03-02");
    assert_dates(&i, 2, "2026-03-03", "2026-03-03");
    assert_dates(&i, 3, "2026-03-02", "2026-03-02");
    assert_dates(&i, 4, "2026-03-03", "2026-03-03");
    assert_dates(&i, 5, "2026-03-02", "2026-03-03");
    assert_dates(&i, 6, "2026-03-04", "2026-03-04");
}

#[test]
fn manual_milestones_and_subday_durations_are_not_expanded() {
    let fields = manual("2026-03-05T08:00:00", "2026-03-06T17:00:00");
    let i = read(
        &(task(1, "PT0H", &fields)
            + &task(2, "PT8H", &(fields + "<Milestone>1</Milestone>"))
            + &task(3, "PT1H", &manual("2026-03-05T08:00:00", "2026-03-05T09:00:00"))),
        "",
    );
    for uid in [1, 2] {
        assert_eq!(i.project.task(TaskId(uid)).unwrap().duration, 0);
        assert_dates(&i, uid, "2026-03-05", "2026-03-05");
    }
    assert_eq!(i.project.task(TaskId(3)).unwrap().duration, 60);
    assert_dates(&i, 3, "2026-03-05", "2026-03-05");
}

#[test]
fn assigned_manual_milestones_and_subday_tasks_stay_milestones_and_subday() {
    let tasks = task(1, "PT8H", &(manual("2026-03-05", "2026-03-05") + "<Milestone>1</Milestone>"))
        + &task(2, "PT1H", &manual("2026-03-05T08:00:00", "2026-03-05T09:00:00"));
    let extra = "<Resources><Resource><UID>1</UID><Name>Mira Vale</Name><Type>1</Type></Resource></Resources>\
        <Assignments><Assignment><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT8H</Work></Assignment>\
        <Assignment><TaskUID>2</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT8H</Work></Assignment></Assignments>";
    let i = read(&tasks, extra);
    assert_eq!(i.project.task(TaskId(1)).unwrap().duration, 0);
    assert_eq!(i.project.task(TaskId(2)).unwrap().duration, 60);
    assert_eq!(i.project.assignments[0].duration, 0);
    assert_eq!(i.project.assignments[1].duration, 60);
    assert_dates(&i, 1, "2026-03-05", "2026-03-05");
    assert_dates(&i, 2, "2026-03-05", "2026-03-05");
    i.project.check_assignments().unwrap();
}

#[test]
fn manual_dates_use_scheduler_rules_before_project_start_and_on_days_off() {
    // Dates before the project start still obey the project's start; imported dates on a weekend
    // after it remain the file's dates.
    let i = read(
        &(task(1, "PT8H", &manual("2026-02-27", "2026-03-03"))
            + &task(2, "PT8H", &manual("2026-03-07", "2026-03-10"))
            + &task(3, "PT8H", &manual("2026-03-07", "2026-03-08"))
            + &task(4, "PT8H", &manual("2026-02-26", "2026-02-27"))),
        "",
    );
    assert_dates(&i, 1, "2026-03-02", "2026-03-03");
    assert_dates(&i, 2, "2026-03-07", "2026-03-10");
    assert_dates(&i, 3, "2026-03-07", "2026-03-08");
    assert_dates(&i, 4, "2026-03-02", "2026-03-02");
    assert!(i.project.tasks.iter().all(|t| t.duration > 0));
    assert!(!i.report.lines.iter().any(|l| l.outcome == Outcome::DatesDiffer));
}

#[test]
fn imported_weekend_endpoints_are_exact_for_manual_and_auto_tasks() {
    let tasks = task(1, "PT8H", &manual("2026-05-09", "2026-05-11"))
        + &task(2, "PT8H", "<Manual>0</Manual><Start>2026-08-29</Start><Finish>2026-08-31</Finish>");
    let i = read(&tasks, "");
    assert_dates(&i, 1, "2026-05-09", "2026-05-11");
    assert_dates(&i, 2, "2026-08-29", "2026-08-31");
    let d = model::schedule(&i.project).unwrap().tasks[&TaskId(2)];
    assert_eq!((d.start_at.date, d.finish_at.date), ("2026-08-29".parse().unwrap(), "2026-08-31".parse().unwrap()));
    assert!(!i.report.lines.iter().any(|line| line.outcome == Outcome::DatesDiffer), "{}", i.report.text());

    let summary = read(
        &(task(3, "PT8H", &manual("2026-05-09", "2026-05-11"))
            + &task(4, "PT8H", "<OutlineLevel>2</OutlineLevel><Manual>0</Manual><Start>2026-05-09</Start><Finish>2026-05-11</Finish>")),
        "",
    );
    assert_dates(&summary, 3, "2026-05-09", "2026-05-11");
    assert!(!summary.report.lines.iter().any(|line| line.outcome == Outcome::DatesDiffer), "{}", summary.report.text());
}

#[test]
fn a_weekend_pin_does_not_change_any_other_task_s_schedule() {
    let extra = concat!(
        "<Resources><Resource><UID>1</UID><ID>1</ID><Name>Part time</Name><Type>1</Type><CalendarUID>2</CalendarUID></Resource></Resources>",
        "<Calendars><Calendar><UID>2</UID><Name>Part time</Name><IsBaseCalendar>0</IsBaseCalendar><BaseCalendarUID>1</BaseCalendarUID>",
        "<WeekDays><WeekDay><DayType>2</DayType><DayWorking>1</DayWorking><WorkingTimes><WorkingTime><FromTime>08:00:00</FromTime><ToTime>12:00:00</ToTime></WorkingTime></WorkingTimes></WeekDay>",
        "<WeekDay><DayType>3</DayType><DayWorking>1</DayWorking><WorkingTimes><WorkingTime><FromTime>08:00:00</FromTime><ToTime>12:00:00</ToTime></WorkingTime></WorkingTimes></WeekDay>",
        "<WeekDay><DayType>4</DayType><DayWorking>1</DayWorking><WorkingTimes><WorkingTime><FromTime>08:00:00</FromTime><ToTime>12:00:00</ToTime></WorkingTime></WorkingTimes></WeekDay>",
        "<WeekDay><DayType>5</DayType><DayWorking>1</DayWorking><WorkingTimes><WorkingTime><FromTime>08:00:00</FromTime><ToTime>12:00:00</ToTime></WorkingTime></WorkingTimes></WeekDay>",
        "<WeekDay><DayType>6</DayType><DayWorking>1</DayWorking><WorkingTimes><WorkingTime><FromTime>08:00:00</FromTime><ToTime>12:00:00</ToTime></WorkingTime></WorkingTimes></WeekDay>",
        "</WeekDays></Calendar></Calendars>",
        "<Assignments><Assignment><TaskUID>3</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT80H</Work></Assignment></Assignments>"
    );
    let weekend = concat!(
        "<Task><UID>1</UID><ID>1</ID><Name>Phase</Name><OutlineLevel>1</OutlineLevel><Duration>PT0H</Duration></Task>",
        "<Task><UID>2</UID><ID>2</ID><Name>Weekend task</Name><OutlineLevel>2</OutlineLevel><Duration>PT8H</Duration><DurationFormat>7</DurationFormat><Manual>0</Manual>",
        "<Start>2026-03-07T08:00:00</Start><Finish>2026-03-07T17:00:00</Finish></Task>",
        "<Task><UID>3</UID><ID>3</ID><Name>Long staffed task</Name><OutlineLevel>2</OutlineLevel><Duration>PT80H</Duration><DurationFormat>7</DurationFormat></Task>",
        "<Task><UID>4</UID><ID>4</ID><Name>FS successor</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration><DurationFormat>7</DurationFormat>",
        "<PredecessorLink><PredecessorUID>2</PredecessorUID><Type>1</Type></PredecessorLink></Task>",
        "<Task><UID>5</UID><ID>5</ID><Name>SS successor</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration><DurationFormat>7</DurationFormat>",
        "<PredecessorLink><PredecessorUID>2</PredecessorUID><Type>3</Type></PredecessorLink></Task>"
    );
    let imported = read(weekend, extra);
    let mut without_pin = imported.project.clone();
    without_pin.mspdi.schedule_pins.clear();
    let actual = model::schedule(&imported.project).unwrap();
    let ordinary = model::schedule(&without_pin).unwrap();
    for task in imported.project.tasks.iter().filter(|task| task.id != TaskId(2)) {
        let got = &actual.tasks[&task.id];
        let want = &ordinary.tasks[&task.id];
        assert_eq!(
            (got.start, got.finish, got.start_at, got.finish_at, got.slack),
            (want.start, want.finish, want.start_at, want.finish_at, want.slack),
            "{}",
            task.name
        );
    }
    assert_eq!(actual.tasks[&TaskId(2)].start, "2026-03-07".parse().unwrap());
    assert!(imported.project.resource(projectcraft_interchange::model::ResourceId(1)).unwrap().calendar.week.iter().any(|day| day.is_some()));
    assert!(!imported.report.lines.iter().any(|line| line.outcome == Outcome::DatesDiffer), "{}", imported.report.text());
}

#[test]
fn missing_garbage_reversed_and_extreme_dates_keep_a_safe_duration() {
    let i = read(
        &(task(1, "PT8H", "<Manual>1</Manual>")
            + &task(2, "PT8H", &manual("someday", "later"))
            + &task(3, "PT8H", &manual("2026-03-05", "garbage"))
            + &task(4, "PT8H", &manual("2026-03-05", "2026-03-04"))
            + &task(5, "PT8H", &manual("9999-12-31", "9999-12-31"))
            + &task(6, "PT8H", &manual("2026-03-05", "9999-12-31"))
            + &task(7, "PT8H", &manual("0001-01-01", "0001-01-02"))
            + &task(8, "PT8H", &manual("", "2026-03-10"))),
        "",
    );
    for uid in [1, 2, 5, 7, 8] {
        assert!(i.project.task(TaskId(uid)).unwrap().constraint.is_asap());
        assert_dates(&i, uid, "2026-03-02", "2026-03-02");
    }
    for uid in [3, 4, 6] {
        assert_dates(&i, uid, "2026-03-05", "2026-03-05");
    }
    assert!(i.project.tasks.iter().all(|t| t.duration == 480));
}

#[test]
fn manual_summaries_roll_up_and_auto_tasks_keep_later_file_starts() {
    let summary = task(1, "PT8H", &manual("2026-03-20", "2026-03-23"));
    let child = task(2, "PT8H", "<OutlineLevel>2</OutlineLevel>");
    let auto = task(3, "PT8H", "<Manual>0</Manual><Start>2026-03-20</Start><Finish>2026-03-23</Finish>");
    let i = read(&(summary + &child + &auto), "");
    assert!(i.project.task(TaskId(1)).unwrap().constraint.is_asap());
    assert_dates(&i, 1, "2026-03-02", "2026-03-02");
    assert_dates(&i, 2, "2026-03-02", "2026-03-02");
    assert_dates(&i, 3, "2026-03-20", "2026-03-23");
    assert!(i.report.lines.iter().any(|l| l.feature == "Constraint" && l.place.contains("ID 3")));
    assert!(!i.report.lines.iter().any(|l| l.outcome == Outcome::DatesDiffer));
}

#[test]
fn an_unlinked_auto_leaf_keeps_a_later_file_start_and_moves_its_successor() {
    let tasks = task(1, "PT8H", "<Manual>0</Manual><Start>2026-04-24T08:00:00</Start><Finish>2026-04-24T17:00:00</Finish>")
        + &task(2, "PT8H", "<PredecessorLink><PredecessorUID>1</PredecessorUID><Type>1</Type></PredecessorLink>");
    let i = read(&tasks, "");
    let start_constraint = i.project.task(TaskId(1)).unwrap().constraint;

    assert_eq!(start_constraint, Constraint::StartNoEarlierThan("2026-04-24".parse().unwrap()));
    assert_dates(&i, 1, "2026-04-24", "2026-04-24");
    assert_dates(&i, 2, "2026-04-27", "2026-04-27");
    let lines: Vec<_> = i.report.lines.iter().filter(|l| l.feature == "Constraint").collect();
    assert_eq!(lines.len(), 1, "{}", i.report.text());
    assert!(lines[0].place.contains("ID 1 Lantern 1"));
    assert!(lines[0].why.contains("later Start"));
}

#[test]
fn snet_snlt_and_fnet_codes_are_distinct_and_keep_auto_scheduling() {
    // MSPDI 4 = SNET, 5 = SNLT, 6 = FNET. An upper bound does not force a later start.
    let mut tasks = String::new();
    for (uid, code) in [(1, 4), (2, 5), (3, 6)] {
        tasks.push_str(&task(uid, "PT16H", &format!("<ConstraintType>{code}</ConstraintType><ConstraintDate>2026-03-05T08:00:00</ConstraintDate>")));
    }
    let i = read(&tasks, "");
    let date = "2026-03-05".parse().unwrap();
    assert_eq!(i.project.task(TaskId(1)).unwrap().constraint, Constraint::StartNoEarlierThan(date));
    assert_eq!(i.project.task(TaskId(2)).unwrap().constraint, Constraint::StartNoLaterThan(date));
    assert_eq!(i.project.task(TaskId(3)).unwrap().constraint, Constraint::FinishNoEarlierThan(date));
    assert_dates(&i, 1, "2026-03-05", "2026-03-06");
    assert_dates(&i, 2, "2026-03-02", "2026-03-03");
    // Finish constraints use the day's last working minute; intraday parity is unresolved.
    assert_dates(&i, 3, "2026-03-04", "2026-03-05");
    assert!(i.report.lines.iter().any(|l| l.feature == "Constraint time of day"));
}

#[test]
fn manual_duration_is_used_when_assignment_work_is_missing() {
    let extra = "<Resources><Resource><UID>1</UID><Name>Mira Vale</Name><Type>1</Type></Resource></Resources>\
        <Assignments><Assignment><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units></Assignment></Assignments>";
    let i = read(&task(1, "PT8H", &manual("2026-03-05", "2026-03-06")), extra);
    assert_dates(&i, 1, "2026-03-05", "2026-03-06");
    assert_eq!(i.project.assignments[0].work, 960);
    i.project.check_assignments().unwrap();
}

#[test]
fn explicit_assignment_work_and_delay_remain_a_documented_manual_parity_limit() {
    // Assignment Start/Finish and delay cannot be represented independently of task Start. Keep
    // explicit work (and its cost), while the assignment span follows the manual file dates.
    let extra = "<Resources><Resource><UID>1</UID><Name>Mira Vale</Name><Type>1</Type></Resource></Resources>\
        <Assignments><Assignment><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT8H</Work>\
        <Start>2026-03-06T08:00:00</Start><Finish>2026-03-06T17:00:00</Finish><Delay>4800</Delay></Assignment></Assignments>";
    let i = read(&task(1, "PT8H", &manual("2026-03-05", "2026-03-06")), extra);
    assert_dates(&i, 1, "2026-03-05", "2026-03-06");
    assert_eq!(i.project.assignments[0].work, 480);
    assert_eq!(i.project.assignments[0].duration, 960);
    assert!(i.report.lines.iter().any(|l| l.feature == "Assignment delay"));
    assert!(!i.report.lines.iter().any(|l| l.outcome == Outcome::DatesDiffer));
    i.project.check_assignments().unwrap();
}

#[test]
fn resource_calendar_still_controls_assignment_finish() {
    // The manual file span is converted to the resource's own working minutes, so a part-time
    // resource still lands on the file's Finish instead of stretching it.
    let mut weekdays = String::new();
    for day in 2..=6 {
        weekdays.push_str(&format!(
            "<WeekDay><DayType>{day}</DayType><DayWorking>1</DayWorking><WorkingTimes><WorkingTime>\
            <FromTime>08:00:00</FromTime><ToTime>12:00:00</ToTime></WorkingTime></WorkingTimes></WeekDay>"
        ));
    }
    let extra = format!(
        "<Calendars><Calendar><UID>2</UID><IsBaseCalendar>0</IsBaseCalendar><BaseCalendarUID>-1</BaseCalendarUID>\
        <WeekDays>{weekdays}</WeekDays></Calendar></Calendars>\
        <Resources><Resource><UID>1</UID><Name>Mira Vale</Name><Type>1</Type><CalendarUID>2</CalendarUID></Resource></Resources>\
        <Assignments><Assignment><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT16H</Work></Assignment></Assignments>"
    );
    let i = read(&task(1, "PT8H", &manual("2026-03-05", "2026-03-06")), &extra);
    assert_dates(&i, 1, "2026-03-05", "2026-03-06");
    assert_eq!(i.project.assignments[0].work, 960);
    assert_eq!(i.project.assignments[0].duration, 480);
    i.project.check_assignments().unwrap();
}

#[test]
fn an_unassigned_interrupted_task_keeps_the_file_finish_and_moves_its_successor() {
    let tasks = concat!(
        "<Task><UID>1</UID><ID>1</ID><Name>Before rain</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration>",
        "<Start>2026-03-02</Start><Finish>2026-03-02</Finish></Task>",
        "<Task><UID>2</UID><ID>2</ID><Name>Paint the gate</Name><OutlineLevel>1</OutlineLevel><Duration>PT16H</Duration>",
        "<Start>2026-03-03</Start><Finish>2026-03-12</Finish><ConstraintType>4</ConstraintType>",
        "<ConstraintDate>2026-03-03</ConstraintDate><PredecessorLink><PredecessorUID>1</PredecessorUID><Type>3</Type></PredecessorLink>",
        "<Assignments><Assignment><TaskUID>2</TaskUID><ResourceUID>-65535</ResourceUID><Work>PT16H</Work><WorkContour>8</WorkContour></Assignment></Assignments></Task>",
        "<Task><UID>3</UID><ID>3</ID><Name>Inspect the gate</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration>",
        "<Start>2026-03-13</Start><Finish>2026-03-13</Finish><PredecessorLink><PredecessorUID>2</PredecessorUID><Type>1</Type></PredecessorLink></Task>"
    );
    let i = read(tasks, "");
    assert_dates(&i, 2, "2026-03-03", "2026-03-12");
    assert_dates(&i, 3, "2026-03-13", "2026-03-13");
    assert_eq!(i.project.task(TaskId(2)).unwrap().duration, 8 * 480);
    let lines: Vec<_> = i.report.lines.iter().filter(|l| l.feature == "Interrupted tasks").collect();
    assert_eq!(lines.len(), 1, "{}", i.report.text());
    assert!(lines[0].place.contains("ID 2 Paint the gate"));
    assert!(lines[0].why.contains("interruption itself is not shown"));
    assert!(!i.report.lines.iter().any(|l| l.outcome == Outcome::DatesDiffer && l.place.contains("Paint the gate")));
}

#[test]
fn a_real_assignment_keeps_its_work_and_cost_when_the_task_is_extended() {
    let fields = "<Manual>0</Manual><Start>2026-03-03</Start><Finish>2026-03-12</Finish><ConstraintType>4</ConstraintType><ConstraintDate>2026-03-03</ConstraintDate>";
    let extra = "<Resources><Resource><UID>1</UID><Name>Mira Vale</Name><Type>1</Type><StandardRate>10</StandardRate></Resource></Resources>\
        <Assignments><Assignment><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT16H</Work></Assignment></Assignments>";
    let i = read(&task(1, "PT16H", &(fields.to_owned() + "<Start>2026-03-03</Start><Finish>2026-03-12</Finish>")), extra);
    let assignment = i.project.assignments.first().copied().unwrap();
    let before_cost = i.project.cost_by_task()[&TaskId(1)];
    assert_dates(&i, 1, "2026-03-03", "2026-03-12");
    assert_eq!(i.project.assignments[0].work, assignment.work);
    assert_eq!(i.project.cost_by_task()[&TaskId(1)], before_cost);
}

#[test]
fn an_interrupted_child_rolls_the_summary_to_the_file_finish() {
    let tasks = concat!(
        "<Task><UID>1</UID><ID>1</ID><Name>Garden phase</Name><OutlineLevel>1</OutlineLevel><Duration>PT16H</Duration>",
        "<Start>2026-03-03</Start><Finish>2026-03-12</Finish></Task>",
        "<Task><UID>2</UID><ID>2</ID><Name>Paint the gate</Name><OutlineLevel>2</OutlineLevel><Duration>PT16H</Duration>",
        "<Start>2026-03-03</Start><Finish>2026-03-12</Finish><ConstraintType>4</ConstraintType>",
        "<ConstraintDate>2026-03-03</ConstraintDate></Task>"
    );
    let i = read(tasks, "");
    assert_dates(&i, 1, "2026-03-03", "2026-03-12");
    assert_dates(&i, 2, "2026-03-03", "2026-03-12");
    assert!(i.report.lines.iter().any(|l| l.feature == "Interrupted tasks" && l.place.contains("ID 2 Paint the gate")));
}

#[test]
fn a_stage_closed_by_weekend_milestones_ends_on_their_dates() {
    let milestone = |uid: u32, at: &str| task(uid, "PT0H", &format!("<OutlineLevel>2</OutlineLevel><Milestone>1</Milestone>{}", manual(at, at)));
    let tasks = task(1, "PT80H", "<Summary>1</Summary><Manual>0</Manual><Start>2026-05-09T17:00:00</Start><Finish>2026-08-29T17:00:00</Finish>")
        + &milestone(2, "2026-05-09T17:00:00")
        + &milestone(3, "2026-08-29T17:00:00");
    let i = read(&tasks, "");
    assert_dates(&i, 1, "2026-05-09", "2026-08-29");
    assert!(!i.report.lines.iter().any(|line| line.outcome == Outcome::DatesDiffer), "{}", i.report.text());
}
