use projectcraft_interchange::{Format, export, import};

const CUSTOM: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Project xmlns="http://schemas.microsoft.com/project">
  <Title>Custom fields</Title>
  <StartDate>2026-01-05T08:00:00</StartDate>
  <ExtendedAttributes>
    <ExtendedAttribute><FieldID>188743731</FieldID><FieldName>Text1</FieldName><Alias>Owner</Alias><CFType>7</CFType></ExtendedAttribute>
    <ExtendedAttribute><FieldID>188743767</FieldID><FieldName>Number1</FieldName><CFType>5</CFType></ExtendedAttribute>
    <ExtendedAttribute><FieldID>188743945</FieldID><FieldName>Date1</FieldName><CFType>1</CFType></ExtendedAttribute>
    <ExtendedAttribute><FieldID>188743752</FieldID><FieldName>Flag1</FieldName><CFType>4</CFType></ExtendedAttribute>
    <ExtendedAttribute><FieldID>188743783</FieldID><FieldName>Duration1</FieldName><CFType>2</CFType><DurationFormat>5</DurationFormat></ExtendedAttribute>
    <ExtendedAttribute><FieldID>188743734</FieldID><FieldName>Text2</FieldName><Alias>Risk</Alias><CFType>7</CFType>
      <ValueList><Value><ID>1</ID><Value>1</Value><Description>Low</Description></Value><Value><ID>2</ID><Value>2</Value><Description>High</Description></Value></ValueList>
    </ExtendedAttribute>
    <ExtendedAttribute><FieldID>188743737</FieldID><FieldName>Text3</FieldName><Alias>Unused</Alias><CFType>7</CFType></ExtendedAttribute>
  </ExtendedAttributes>
  <Tasks>
    <Task><UID>1</UID><ID>1</ID><Name>Prepare</Name><Duration>PT8H</Duration><DurationFormat>5</DurationFormat>
      <ExtendedAttribute><FieldID>188743731</FieldID><Value>Alice</Value></ExtendedAttribute>
      <ExtendedAttribute><FieldID>188743767</FieldID><Value>42.50</Value></ExtendedAttribute>
      <ExtendedAttribute><FieldID>188743945</FieldID><Value>2026-02-03T00:00:00</Value></ExtendedAttribute>
      <ExtendedAttribute><FieldID>188743752</FieldID><Value>1</Value></ExtendedAttribute>
      <ExtendedAttribute><FieldID>188743783</FieldID><Value>PT4H</Value><DurationFormat>5</DurationFormat></ExtendedAttribute>
      <ExtendedAttribute><FieldID>188743734</FieldID><ValueID>2</ValueID></ExtendedAttribute>
    </Task>
    <Task><UID>2</UID><ID>2</ID><Name>Build</Name><Duration>PT8H</Duration><DurationFormat>5</DurationFormat>
      <ExtendedAttribute><FieldID>188743731</FieldID><Value>Bob</Value></ExtendedAttribute>
      <ExtendedAttribute><FieldID>188743945</FieldID><Value>2026-02-04T00:00:00</Value></ExtendedAttribute>
      <ExtendedAttribute><FieldID>188743734</FieldID><Value>1</Value></ExtendedAttribute>
    </Task>
  </Tasks>
</Project>"#;

#[test]
fn custom_fields_are_people_facing_and_round_trip_with_raw_sources() {
    let first = import(Format::Mspdi, CUSTOM.as_bytes()).expect("synthetic MSPDI");
    assert_eq!(first.project.custom_columns.len(), 6, "the empty definition is skipped");
    let names: Vec<_> = first.project.custom_columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(names, ["Owner", "Number1", "Date1", "Flag1", "Duration1", "Risk"]);
    let task = &first.project.tasks[0];
    let values: Vec<_> =
        first.project.custom_columns.iter().map(|column| task.custom_values.get(&column.id).map(String::as_str).unwrap_or_default()).collect();
    assert_eq!(values, ["Alice", "42.50", "03.02.2026", "Yes", "4h", "High"]);
    assert!(first.report.lines.iter().all(|line| !line.why.contains("doesn't hold custom fields")));

    let xml = export(Format::Mspdi, &first.project, None).expect("MSPDI export");
    assert!(xml.contains("<Alias>Owner</Alias>") && xml.contains("<ValueID>2</ValueID>"));
    let second = import(Format::Mspdi, xml.as_bytes()).expect("round trip MSPDI");
    assert_eq!(second.project.custom_columns, first.project.custom_columns);
    assert_eq!(second.project.tasks[0].custom_values, first.project.tasks[0].custom_values);
    assert_eq!(second.project.tasks[0].custom_raw_values, first.project.tasks[0].custom_raw_values);
}

#[test]
fn edited_custom_values_are_converted_and_invalid_values_keep_the_raw_source() {
    let mut imported = import(Format::Mspdi, CUSTOM.as_bytes()).expect("synthetic MSPDI");
    let task = imported.project.tasks[0].id;
    let date = imported.project.custom_columns.iter().find(|column| column.name == "Date1").expect("date column").id;
    let number = imported.project.custom_columns.iter().find(|column| column.name == "Number1").expect("number column").id;
    imported.project.set_custom_value(task, date, "04.02.2026").expect("valid date");
    imported.project.set_custom_value(task, number, "not a number").expect("editable text");
    let xml = export(Format::Mspdi, &imported.project, None).expect("MSPDI export");
    assert!(xml.contains("<Value>2026-02-04T00:00:00</Value>"));
    assert!(xml.contains("<Value>42.50</Value>"), "invalid number keeps raw value");
}

#[test]
fn renaming_an_imported_column_updates_its_source_alias() {
    let mut imported = import(Format::Mspdi, CUSTOM.as_bytes()).expect("synthetic MSPDI");
    let column = imported.project.custom_columns[0].id;
    imported.project.rename_custom_column(column, "Responsible").expect("rename");
    let xml = export(Format::Mspdi, &imported.project, None).expect("MSPDI export");
    assert!(xml.contains("<Alias>Responsible</Alias>"));
    assert!(!xml.contains("<Alias>Owner</Alias>"));
}

#[test]
fn custom_field_slots_consider_numeric_field_ids_and_lookup_pairs() {
    let source = CUSTOM
        .replace("<FieldName>Text1</FieldName>", "<FieldName>Imported alias</FieldName>")
        .replace("<ID>2</ID><Value>2</Value>", "<ID>id-2</ID><Value>raw-2</Value>")
        .replace("<ValueID>2</ValueID>", "<ValueID>id-2</ValueID>");
    let mut imported = import(Format::Mspdi, source.as_bytes()).expect("synthetic MSPDI");
    imported.project.add_custom_column("New column").expect("free slot");
    let xml = export(Format::Mspdi, &imported.project, None).expect("MSPDI export");
    let definitions = xml.split("<ExtendedAttributes>").nth(1).and_then(|part| part.split("</ExtendedAttributes>").next()).unwrap_or_default();
    assert_eq!(definitions.matches("<FieldID>188743731</FieldID>").count(), 1, "Text1 FieldID was duplicated");
    assert!(xml.contains("<ID>id-2</ID>"));
    assert!(xml.contains("<Value>raw-2</Value>"));
}
