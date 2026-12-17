use projectcraft_engine::{
    Session,
    interchange::{self, ExportOmission, Format},
    model::{self, CustomColumnId, Date, Project, TaskId},
};
use serde_json::{Value, json};

fn session() -> Session {
    let mut p = Project::new("Columns and progress", Date::from_ymd(2026, 1, 5).unwrap());
    p.add_task("Summary", 0).unwrap();
    p.add_task("A", 480).unwrap();
    p.add_task("B", 1440).unwrap();
    p.indent(&[TaskId(2), TaskId(3)]).unwrap();
    Session::new(p)
}

#[test]
fn commands_round_trip_undo_redo_and_preserve_dates_and_costs() {
    let mut s = session();
    let before = s.project.clone();
    let dates = s.schedule.clone().unwrap();
    let costs = s.project.cost_by_task();
    for (command, params) in [
        ("column.add", json!({"name": "Owner"})),
        ("column.rename", json!({"column": 1, "name": "Reviewer"})),
        ("task.setCustomValue", json!({"id": 2, "column": 1, "value": "Sam & Priya\n"})),
        ("task.setPercentComplete", json!({"id": 2, "percent": 100})),
        ("task.setPercentComplete", json!({"id": 3, "percent": 50})),
    ] {
        s.run(command, &params).unwrap();
    }
    assert_eq!(s.project.percent_complete(TaskId(1)).unwrap(), 63);
    assert!(s.project.task(TaskId(2)).unwrap().done);
    assert_eq!(s.schedule.as_ref().unwrap(), &dates);
    assert_eq!(s.project.cost_by_task(), costs);
    let saved = s.save_json().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&saved).unwrap()["format_version"], projectcraft_engine::FORMAT_VERSION);
    assert_eq!(Session::load_json(&saved).unwrap().project, s.project);
    // Exercise the real atomic save/open path too.
    let path = std::env::temp_dir().join(format!("projectcraft-custom-progress-{}.projectcraft", std::process::id()));
    s.save_copy_to(&path).unwrap();
    assert_eq!(Session::open(&path).unwrap().project, s.project);
    std::fs::remove_file(path).unwrap();
    let after = s.project.clone();
    for _ in 0..5 {
        s.run("edit.undo", &json!({})).unwrap();
    }
    assert_eq!(s.project, before);
    for _ in 0..5 {
        s.run("edit.redo", &json!({})).unwrap();
    }
    assert_eq!(s.project, after);
    s.run("column.delete", &json!({"column": 1})).unwrap();
    assert!(s.project.tasks.iter().all(|t| t.custom_values.is_empty()));
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.project, after);
    s.run("task.setDone", &json!({"id": 3, "done": true})).unwrap();
    assert_eq!(s.project.task(TaskId(3)).unwrap().percent_complete, 100);
    s.run("task.setDone", &json!({"id": 3, "done": false})).unwrap();
    assert_eq!(s.project.task(TaskId(3)).unwrap().percent_complete, 0);
}

#[test]
fn old_done_files_and_explicit_progress_load_consistently() {
    let saved = session().save_json().unwrap();
    let mut value: Value = serde_json::from_str(&saved).unwrap();
    value["tasks"][1]["done"] = json!(true);
    let legacy = Session::load_json(&value.to_string()).unwrap();
    assert_eq!(legacy.project.tasks[1].percent_complete, 100);
    assert!(legacy.project.tasks[1].done);
    value["tasks"][1]["percent_complete"] = json!(25);
    let explicit = Session::load_json(&value.to_string()).unwrap();
    assert_eq!(explicit.project.tasks[1].percent_complete, 25);
    assert!(!explicit.project.tasks[1].done);
    value["tasks"][1]["percent_complete"] = json!(0);
    assert!(!Session::load_json(&value.to_string()).unwrap().project.tasks[1].done);
}

#[test]
fn hostile_commands_and_files_are_rejected_without_mutation() {
    let mut s = session();
    s.run("column.add", &json!({"name": "Owner"})).unwrap();
    let before = s.project.clone();
    for (command, params) in [
        ("column.add", json!({"name": "owner"})),
        ("column.add", json!({"name": "x".repeat(model::MAX_CUSTOM_COLUMN_NAME + 1)})),
        ("column.rename", json!({"column": 1, "name": "\n"})),
        ("column.delete", json!({"column": u64::MAX})),
        ("task.setCustomValue", json!({"id": 2, "column": 2, "value": "x"})),
        ("task.setCustomValue", json!({"id": 99, "column": 1, "value": "x"})),
        ("task.setCustomValue", json!({"id": 2, "column": 1, "value": "x".repeat(model::MAX_CUSTOM_VALUE + 1)})),
        ("task.setPercentComplete", json!({"id": 1, "percent": 50})),
        ("task.setPercentComplete", json!({"id": 2, "percent": 101})),
        ("task.setPercentComplete", json!({"id": 2, "percent": -1})),
        ("task.setPercentComplete", json!({"id": 2, "percent": 0.5})),
    ] {
        assert!(s.run(command, &params).is_err(), "{command}: {params}");
        assert_eq!(s.project, before);
    }
    let saved: Value = serde_json::from_str(&s.save_json().unwrap()).unwrap();
    for bad in [json!(-1), json!(101), json!(256), json!(u64::MAX), json!(1.5), json!("50"), Value::Null] {
        let mut v = saved.clone();
        v["tasks"][1]["percent_complete"] = bad;
        assert!(Session::load_json(&v.to_string()).is_err());
    }
    for bad in [
        json!([{"id": 0, "name": "A"}]),
        json!([{"id": 1, "name": "A"}, {"id": 1, "name": "B"}]),
        json!([{"id": 1, "name": "A"}, {"id": 2, "name": "a"}]),
        json!([{"id": 1, "name": "x".repeat(model::MAX_CUSTOM_COLUMN_NAME + 1)}]),
        json!((0..=model::MAX_CUSTOM_COLUMNS).map(|i| json!({"id": i + 1, "name": format!("C{i}")})).collect::<Vec<_>>()),
    ] {
        let mut v = saved.clone();
        v["custom_columns"] = bad;
        assert!(Session::load_json(&v.to_string()).is_err());
    }
    for bad in [json!({"99": "unknown"}), json!({"1": "x".repeat(model::MAX_CUSTOM_VALUE + 1)}), json!({"-1": "x"})] {
        let mut v = saved.clone();
        v["tasks"][1]["custom_values"] = bad;
        assert!(Session::load_json(&v.to_string()).is_err());
    }
}

#[test]
fn export_omissions_are_explicit_and_xml_keeps_progress() {
    let mut s = session();
    s.run("column.add", &json!({"name": "Owner"})).unwrap();
    s.run("task.setCustomValue", &json!({"id": 2, "column": 1, "value": "Sam"})).unwrap();
    s.run("task.setPercentComplete", &json!({"id": 2, "percent": 75})).unwrap();
    assert!(interchange::export_omissions(Format::Mspdi, &s.project).is_empty());
    assert_eq!(interchange::export_omissions(Format::Csv, &s.project), [ExportOmission::PercentComplete]);
    let xml = s.export(Format::Mspdi).unwrap();
    let imported = Session::import(Format::Mspdi, xml.as_bytes()).unwrap();
    assert_eq!(imported.project.task(TaskId(2)).unwrap().percent_complete, 75);
    assert_eq!(imported.project.task(TaskId(1)).unwrap().percent_complete, 0, "MSPDI summary progress is not retained");
    assert_eq!(imported.project.custom_columns[0].name, "Owner");
    assert_eq!(imported.project.task(TaskId(2)).unwrap().custom_values.values().next().map(String::as_str), Some("Sam"));
    assert!(s.export(Format::Csv).unwrap().contains("Owner"));
    assert!(s.export(Format::Csv).unwrap().contains("Sam"));
    s.run("column.delete", &json!({"column": 1})).unwrap();
    s = Session::load_json(&s.save_json().unwrap()).unwrap();
    s.run("column.add", &json!({"name": "Risk"})).unwrap();
    assert_eq!(s.project.custom_columns[0].id, CustomColumnId(2));
}
