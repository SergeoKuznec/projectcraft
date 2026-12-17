//! Synthetic MSPDI preservation tests: opaque source fields survive unchanged imports and are
//! removed only when an edit makes computed data stale.

use projectcraft_interchange::model::{self, TaskId};
use projectcraft_interchange::{Format, Outcome, export, import};

const SOURCE: &str = r#"
<Project xmlns="http://schemas.microsoft.com/project">
  <Title>Opaque round trip</Title><StartDate>2026-03-02T08:00:00</StartDate><CalendarUID>1</CalendarUID>
  <OutlineCodes><OutlineCode><FieldID>188744096</FieldID><Name>Zone</Name></OutlineCode></OutlineCodes>
  <Calendars>
    <Calendar><UID>1</UID><Name>Standard</Name><IsBaseCalendar>1</IsBaseCalendar><WeekDays/></Calendar>
    <Calendar><UID>9</UID><Name>Night base</Name><IsBaseCalendar>1</IsBaseCalendar><WorkWeeks><WorkWeek><Name>Winter</Name></WorkWeek></WorkWeeks></Calendar>
  </Calendars>
  <Tasks><Task>
    <UID>1</UID><ID>1</ID><Name>Manual task</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H0M0S</Duration><DurationFormat>7</DurationFormat>
    <Manual>1</Manual><Start>2026-03-02T08:00:00</Start><Finish>2026-03-02T17:00:00</Finish>
    <Stop>2026-03-02T12:00:00</Stop><Resume>2026-03-03T08:00:00</Resume><Estimated>1</Estimated>
    <Notes>Sender's note</Notes><Baseline><Number>0</Number><Start>2026-03-02T08:00:00</Start></Baseline>
    <OutlineCode><FieldID>188744096</FieldID><ValueID>7</ValueID></OutlineCode>
    <TimephasedData><Type>1</Type><Value>PT8H0M0S</Value></TimephasedData>
  </Task></Tasks>
  <Resources><Resource><UID>1</UID><ID>1</ID><Name>Ann</Name><Type>1</Type><MaxUnits>1</MaxUnits>
    <Rates><Rate><RateTable>1</RateTable><StandardRate>99</StandardRate></Rate></Rates>
    <AvailabilityPeriods><AvailabilityPeriod><AvailableFrom>2026-03-02T00:00:00</AvailableFrom></AvailabilityPeriod></AvailabilityPeriods>
  </Resource></Resources>
  <Assignments><Assignment><UID>9</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT8H0M0S</Work>
    <WorkContour>2</WorkContour><TimephasedData><Type>7</Type><Value>PT8H0M0S</Value></TimephasedData>
  </Assignment></Assignments>
</Project>
"#;

fn imported() -> projectcraft_interchange::Import {
    import(Format::Mspdi, SOURCE.as_bytes()).expect("synthetic MSPDI imports")
}

fn exported(project: &model::Project) -> String {
    let schedule = model::schedule(project).ok();
    export(Format::Mspdi, project, schedule.as_ref()).expect("synthetic MSPDI exports")
}

fn before(text: &str, a: &str, b: &str) {
    let Some(a_pos) = text.find(a) else { panic!("missing {a}\n{text}") };
    let Some(b_pos) = text.find(b) else { panic!("missing {b}\n{text}") };
    assert!(a_pos < b_pos, "{a} must precede {b}\n{text}");
}

fn first_task(xml: &str) -> &str {
    let Some(task) = xml.split_once("<Task>").map(|(_, rest)| rest) else { panic!("missing task") };
    let Some((task, _)) = task.split_once("</Task>") else { panic!("unterminated task") };
    task
}

#[test]
fn unchanged_round_trip_keeps_opaque_fields_and_schema_order() {
    let i = imported();
    assert!(i.report.lines.iter().any(|line| line.outcome == Outcome::KeptForExport && line.feature == "Notes"));
    let xml = exported(&i.project);
    for field in [
        "<Manual>1</Manual>",
        "<Stop>2026-03-02T12:00:00</Stop>",
        "<Resume>2026-03-03T08:00:00</Resume>",
        "<Estimated>1</Estimated>",
        "<Notes>Sender's note</Notes>",
        "<Baseline>",
        "<OutlineCode>",
        "<TimephasedData>",
        "<WorkContour>2</WorkContour>",
        "<WorkWeeks>",
        "<Rates>",
        "<AvailabilityPeriods>",
        "<OutlineCodes>",
    ] {
        assert!(xml.contains(field), "missing {field}\n{xml}");
    }
    let task = first_task(&xml);
    before(task, "<Duration>PT8H0M0S</Duration>", "<Stop>2026-03-02T12:00:00</Stop>");
    before(task, "<Stop>2026-03-02T12:00:00</Stop>", "<Resume>2026-03-03T08:00:00</Resume>");
    before(task, "<Baseline>", "<OutlineCode>");
    before(task, "<OutlineCode>", "<TimephasedData>");
}

#[test]
fn editing_duration_drops_only_contradicted_task_data() {
    let mut i = imported();
    i.project.task_mut(TaskId(1)).expect("task").duration = 2 * i.project.minutes_per_day();
    let xml = exported(&i.project);
    assert!(!xml.contains("<Stop>"));
    assert!(!xml.contains("<Resume>"));
    assert!(!xml.contains("<TimephasedData>"));
    assert!(xml.contains("<Estimated>1</Estimated>"));
    assert!(xml.contains("<Notes>Sender's note</Notes>"));
    assert!(xml.contains("<Baseline>"));
    assert_eq!(xml.matches("<Baseline>").count(), 1, "baseline 0 must not be written twice");
    assert!(xml.contains("<OutlineCode>"));
}

#[test]
fn replacing_an_imported_baseline_writes_one_new_baseline_and_keeps_other_numbers() {
    let source = SOURCE.replace(
        "<Baseline><Number>0</Number><Start>2026-03-02T08:00:00</Start></Baseline>",
        "<Baseline><Number>0</Number><Start>2026-03-02T08:00:00</Start><Finish>2026-03-02T17:00:00</Finish><Cost>10.00</Cost></Baseline><Baseline><Number>1</Number><Start>2026-03-01T08:00:00</Start></Baseline>",
    );
    let mut imported = import(Format::Mspdi, source.as_bytes()).expect("baseline MSPDI imports");
    assert!(imported.project.baseline.is_some());
    let id = TaskId(1);
    if let Some(value) = imported.project.baseline.as_mut().and_then(|baseline| baseline.tasks.get_mut(&id)) {
        value.cost = 12_00;
    }
    let xml = exported(&imported.project);
    assert_eq!(xml.matches("<Baseline>").count(), 2);
    assert!(xml.contains("<Number>1</Number>"));
    assert!(xml.contains("<Cost>12.00</Cost>"));
}

#[test]
fn manual_dates_are_kept_until_the_task_is_edited() {
    let i = imported();
    let xml = exported(&i.project);
    assert!(xml.contains("<Manual>1</Manual>"));
    assert!(xml.contains("<Start>2026-03-02T08:00:00</Start>"));
    assert!(xml.contains("<Finish>2026-03-02T17:00:00</Finish>"));
    let mut edited = i.project;
    edited.task_mut(TaskId(1)).expect("task").name = "Edited".into();
    let xml = exported(&edited);
    assert!(!xml.contains("<Manual>1</Manual>"));
    assert!(xml.contains("<Name>Edited</Name>"));
}

#[test]
fn oversized_opaque_elements_are_bounded_without_failing_import() {
    let huge = "x".repeat(model::MAX_PRESERVED_ELEMENT_BYTES + 1);
    let source = format!(
        "<Project xmlns=\"http://schemas.microsoft.com/project\"><StartDate>2026-03-02T08:00:00</StartDate><Tasks><Task><UID>1</UID><ID>1</ID><Name>Large</Name><Duration>PT8H0M0S</Duration><Notes>{huge}</Notes></Task></Tasks></Project>"
    );
    let imported = import(Format::Mspdi, source.as_bytes()).expect("large hostile XML imports");
    assert!(imported.project.mspdi.check().is_ok());
    assert!(!exported(&imported.project).contains("<Notes>"));
}

#[test]
fn computed_preservation_is_dropped_when_a_predecessor_moves_the_successor() {
    let source = r#"
    <Project xmlns="http://schemas.microsoft.com/project">
      <Title>Computed</Title><StartDate>2026-03-02T08:00:00</StartDate>
      <Tasks>
        <Task><UID>1</UID><ID>1</ID><Name>A</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration><DurationFormat>5</DurationFormat></Task>
        <Task><UID>2</UID><ID>2</ID><Name>B</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration><DurationFormat>5</DurationFormat>
          <Start>2026-03-03T08:00:00</Start><Finish>2026-03-03T17:00:00</Finish>
          <TimephasedData><Type>77</Type><Value>PT8H</Value></TimephasedData>
          <PredecessorLink><PredecessorUID>1</PredecessorUID><Type>1</Type><LinkLag>0</LinkLag><LagFormat>7</LagFormat></PredecessorLink>
        </Task>
      </Tasks>
    </Project>
    "#;
    let imported = import(Format::Mspdi, source.as_bytes()).expect("computed MSPDI imports");
    let unchanged = exported(&imported.project);
    assert!(unchanged.contains("<Type>77</Type>"));
    let mut edited = imported.project;
    edited.task_mut(TaskId(1)).expect("predecessor").duration = 2 * edited.minutes_per_day();
    let changed = exported(&edited);
    assert!(!changed.contains("<Type>77</Type>"), "stale successor timephased data was preserved");
}

#[test]
fn preserved_assignment_uids_are_unique_and_kept() {
    let source = r#"
    <Project xmlns="http://schemas.microsoft.com/project">
      <Title>Assignments</Title><StartDate>2026-03-02T08:00:00</StartDate>
      <Tasks><Task><UID>1</UID><ID>1</ID><Name>A</Name><Duration>PT8H</Duration><DurationFormat>5</DurationFormat></Task>
              <Task><UID>2</UID><ID>2</ID><Name>B</Name><Duration>PT8H</Duration><DurationFormat>5</DurationFormat></Task></Tasks>
      <Resources><Resource><UID>1</UID><ID>1</ID><Name>Ann</Name><Type>1</Type><MaxUnits>1</MaxUnits></Resource></Resources>
      <Assignments>
        <Assignment><UID>91</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT8H</Work><Delay>PT1H</Delay></Assignment>
        <Assignment><UID>92</UID><TaskUID>2</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT8H</Work><Delay>PT2H</Delay></Assignment>
      </Assignments>
    </Project>
    "#;
    let imported = import(Format::Mspdi, source.as_bytes()).expect("assignment MSPDI imports");
    let xml = exported(&imported.project);
    let uids: Vec<_> = xml
        .split("<Assignment>")
        .skip(1)
        .filter_map(|assignment| assignment.split_once("<UID>")?.1.split_once("</UID>").map(|(uid, _)| uid.to_owned()))
        .collect();
    assert_eq!(uids, ["91", "92"]);
    assert_eq!(uids.len(), 2);
}
