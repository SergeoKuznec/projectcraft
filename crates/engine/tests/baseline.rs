use projectcraft_engine::{
    Session,
    model::{MAX_MONEY, TaskId},
};
use serde_json::json;

#[test]
fn remembering_replacing_forgetting_and_undoing_the_original_plan_are_commands() {
    let mut session = projectcraft_engine::sample();
    session.run("baseline.remember", &json!({})).unwrap();
    let first = session.project.baseline.clone().unwrap();
    assert_eq!(first.tasks.len(), session.project.tasks.len());
    let task = first.tasks.get(&TaskId(1)).unwrap();
    assert_eq!(task.start, session.schedule.as_ref().unwrap().tasks[&TaskId(1)].start);
    let round_trip = Session::load_json(&session.save_json().unwrap()).unwrap();
    assert_eq!(round_trip.project, session.project);

    let before_refusal = session.project.clone();
    assert!(session.run("baseline.remember", &json!({})).is_err());
    assert_eq!(session.project, before_refusal);

    session.run("task.setFixedCost", &json!({"id": 1, "amount": 123})).unwrap();
    session.run("baseline.remember", &json!({"replace": true})).unwrap();
    assert_ne!(session.project.baseline, Some(first.clone()));
    session.run("edit.undo", &json!({})).unwrap();
    assert_eq!(session.project.baseline, Some(first));

    session.run("baseline.clear", &json!({})).unwrap();
    assert!(session.project.baseline.is_none());
    session.run("edit.undo", &json!({})).unwrap();
    assert!(session.project.baseline.is_some());
}

#[test]
fn deleting_tasks_removes_their_baseline_and_undo_restores_it() {
    let mut session = projectcraft_engine::sample();
    session.run("baseline.remember", &json!({})).unwrap();
    let before = session.project.baseline.clone();
    session.run("task.delete", &json!({"ids": [1]})).unwrap();
    assert!(session.project.baseline.as_ref().is_some_and(|baseline| !baseline.tasks.contains_key(&TaskId(1))));
    session.run("edit.undo", &json!({})).unwrap();
    assert_eq!(session.project.baseline, before);
}

#[test]
fn loading_a_dangling_baseline_drops_only_the_dangling_entry() {
    let mut session = projectcraft_engine::sample();
    session.run("baseline.remember", &json!({})).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&session.save_json().unwrap()).unwrap();
    value["baseline"]["tasks"]["999999"] = value["baseline"]["tasks"]["1"].clone();
    value["baseline"]["tasks"]["999999"]["cost"] = (MAX_MONEY + 1).into();
    let loaded = Session::load_json(&value.to_string()).unwrap();
    let baseline = loaded.project.baseline.expect("valid baseline remains");
    assert!(!baseline.tasks.contains_key(&TaskId(999_999)));
    assert!(baseline.tasks.contains_key(&TaskId(1)));
}
