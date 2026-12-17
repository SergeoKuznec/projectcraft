//! Project-defined text columns. Cells move with their task, never with a sheet row.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{ModelError, Project, TaskId};

pub const MAX_CUSTOM_COLUMNS: usize = 32;
pub const MAX_CUSTOM_LOOKUP_VALUES: usize = 1024;
/// UTF-8 bytes, not characters.
pub const MAX_CUSTOM_COLUMN_NAME: usize = 128;
pub const MAX_CUSTOM_VALUE: usize = 4096;

/// The types Microsoft Project uses for local custom task fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CustomFieldType {
    Cost,
    Date,
    Duration,
    Finish,
    Flag,
    Number,
    Start,
    Text,
    OutlineCode,
}

impl CustomFieldType {
    pub fn from_cf_type(value: i64) -> Option<Self> {
        Some(match value {
            0 => Self::Cost,
            1 => Self::Date,
            2 => Self::Duration,
            3 => Self::Finish,
            4 => Self::Flag,
            5 => Self::Number,
            6 => Self::Start,
            7 => Self::Text,
            _ => return None,
        })
    }

    pub fn is_text(self) -> bool {
        matches!(self, Self::Text | Self::OutlineCode)
    }
}

/// One MSPDI lookup entry. `ID` and `Value` are distinct in the schema; keeping both avoids
/// changing lookup semantics when a project is exported again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomLookupValue {
    pub id: String,
    pub value: String,
    pub description: String,
}

/// The part of an MSPDI custom-field definition needed to write it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomColumnSource {
    pub field_id: String,
    pub field_type: CustomFieldType,
    /// The standard name, such as `Text1`, retained even when the alias is shown.
    pub field_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Lookup values, retaining both the ID and the raw value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lookup_values: Vec<CustomLookupValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_format: Option<i64>,
}

/// Raw task-level MSPDI value. The text in `value` is the original Value element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomRawValue {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_format: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CustomColumnId(pub u32);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomColumn {
    pub id: CustomColumnId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<CustomColumnSource>,
}

fn name(text: &str) -> Result<String, ModelError> {
    if text.len() > MAX_CUSTOM_COLUMN_NAME || text.trim().is_empty() || text.chars().any(char::is_control) {
        return Err(ModelError::Invalid(format!(
            "a custom column name must be nonempty text of at most {MAX_CUSTOM_COLUMN_NAME} bytes without control characters"
        )));
    }
    Ok(text.trim().to_owned())
}

impl Project {
    pub fn custom_column(&self, id: CustomColumnId) -> Result<&CustomColumn, ModelError> {
        self.custom_columns.iter().find(|c| c.id == id).ok_or_else(|| ModelError::Invalid("unknown custom column".into()))
    }

    fn custom_name(&self, text: &str, except: Option<CustomColumnId>) -> Result<String, ModelError> {
        let name = name(text)?;
        if self.custom_columns.iter().any(|c| Some(c.id) != except && c.name.eq_ignore_ascii_case(&name)) {
            return Err(ModelError::Invalid("a custom column with that name already exists".into()));
        }
        Ok(name)
    }

    pub fn add_custom_column(&mut self, text: &str) -> Result<CustomColumnId, ModelError> {
        if self.custom_columns.len() >= MAX_CUSTOM_COLUMNS {
            return Err(ModelError::Invalid(format!("at most {MAX_CUSTOM_COLUMNS} custom columns are allowed")));
        }
        let name = self.custom_name(text, None)?;
        let max = self.custom_columns.iter().map(|c| c.id.0).max().unwrap_or(0);
        let id = self.next_custom_column_id.max(1).max(max.saturating_add(1));
        let next = id.checked_add(1).ok_or_else(|| ModelError::Invalid("out of custom column IDs".into()))?;
        self.custom_columns.push(CustomColumn { id: CustomColumnId(id), name, source: None });
        self.next_custom_column_id = next;
        Ok(CustomColumnId(id))
    }

    pub fn rename_custom_column(&mut self, id: CustomColumnId, text: &str) -> Result<(), ModelError> {
        self.custom_column(id)?;
        let name = self.custom_name(text, Some(id))?;
        if let Some(column) = self.custom_columns.iter_mut().find(|c| c.id == id) {
            column.name = name;
            if let Some(source) = column.source.as_mut() {
                source.alias = Some(column.name.clone());
            }
        }
        Ok(())
    }

    pub fn delete_custom_column(&mut self, id: CustomColumnId) -> Result<(), ModelError> {
        self.custom_column(id)?;
        self.custom_columns.retain(|c| c.id != id);
        for task in &mut self.tasks {
            task.custom_values.remove(&id);
            task.custom_raw_values.remove(&id);
        }
        Ok(())
    }

    pub fn set_custom_value(&mut self, task: TaskId, column: CustomColumnId, value: &str) -> Result<(), ModelError> {
        self.custom_column(column)?;
        if value.len() > MAX_CUSTOM_VALUE {
            return Err(ModelError::Invalid(format!("a custom value holds at most {MAX_CUSTOM_VALUE} bytes")));
        }
        let task = self.task_mut(task)?;
        if value.is_empty() {
            task.custom_values.remove(&column);
            task.custom_raw_values.remove(&column);
        } else {
            task.custom_values.insert(column, value.to_owned());
        }
        Ok(())
    }

    /// Validates loaded definitions and cells; repairs the monotonic counter.
    pub fn check_custom_columns(&mut self) -> Result<(), ModelError> {
        if self.custom_columns.len() > MAX_CUSTOM_COLUMNS {
            return Err(ModelError::Invalid("too many custom columns".into()));
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut field_ids = BTreeSet::new();
        for column in &self.custom_columns {
            let text = name(&column.name)?;
            if column.id.0 == 0 || !ids.insert(column.id) || !names.insert(text.to_ascii_lowercase()) {
                return Err(ModelError::Invalid("duplicate custom column name or invalid ID".into()));
            }
            if let Some(source) = &column.source
                && (!field_ids.insert(source.field_id.clone())
                    || source.field_id.len() > MAX_CUSTOM_VALUE
                    || source.field_name.len() > MAX_CUSTOM_COLUMN_NAME
                    || source.alias.as_ref().is_some_and(|text| text.len() > MAX_CUSTOM_COLUMN_NAME)
                    || source.lookup_values.len() > MAX_CUSTOM_LOOKUP_VALUES
                    || source.lookup_values.iter().any(|value| {
                        value.id.len() > MAX_CUSTOM_VALUE || value.value.len() > MAX_CUSTOM_VALUE || value.description.len() > MAX_CUSTOM_VALUE
                    }))
            {
                return Err(ModelError::Invalid("invalid custom field definition".into()));
            }
        }
        for task in &self.tasks {
            if task.custom_values.len() > MAX_CUSTOM_COLUMNS
                || task.custom_raw_values.len() > MAX_CUSTOM_COLUMNS
                || task.custom_values.iter().any(|(id, value)| !ids.contains(id) || value.len() > MAX_CUSTOM_VALUE)
                || task.custom_raw_values.iter().any(|(id, value)| {
                    !ids.contains(id)
                        || value.value.len() > MAX_CUSTOM_VALUE
                        || value.value_id.as_ref().is_some_and(|text| text.len() > MAX_CUSTOM_VALUE)
                        || value.value_guid.as_ref().is_some_and(|text| text.len() > MAX_CUSTOM_VALUE)
                })
            {
                return Err(ModelError::Invalid("invalid custom column value or reference".into()));
            }
        }
        let max = ids.last().map_or(0, |id| id.0);
        self.next_custom_column_id = self.next_custom_column_id.max(max.saturating_add(1)).max(1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Date;

    #[test]
    fn limits_and_column_ids_are_bounded_and_atomic() {
        let mut p = Project::new("Columns", Date::from_ymd(2026, 1, 5).unwrap());
        let task = p.add_task("A", 480).unwrap();
        let first = p.add_custom_column(" Owner ").unwrap();
        assert_eq!(p.custom_column(first).unwrap().name, "Owner");
        assert!(p.add_custom_column("owner").is_err());
        assert!(p.add_custom_column("\n").is_err());
        assert!(p.add_custom_column(&"x".repeat(MAX_CUSTOM_COLUMN_NAME + 1)).is_err());
        p.set_custom_value(task, first, &"x".repeat(MAX_CUSTOM_VALUE)).unwrap();
        let before = p.clone();
        assert!(p.set_custom_value(task, first, &"x".repeat(MAX_CUSTOM_VALUE + 1)).is_err());
        assert!(p.rename_custom_column(CustomColumnId(99), "Risk").is_err());
        assert_eq!(p, before);
        p.delete_custom_column(first).unwrap();
        assert!(p.task(task).unwrap().custom_values.is_empty());
        for i in 0..MAX_CUSTOM_COLUMNS {
            assert!(p.add_custom_column(&format!("C{i}")).unwrap().0 > first.0);
        }
        let before = p.clone();
        assert!(p.add_custom_column("Overflow").is_err());
        assert_eq!(p, before);
        p.next_custom_column_id = u32::MAX;
        p.delete_custom_column(p.custom_columns[0].id).unwrap();
        let before = p.clone();
        assert!(p.add_custom_column("Overflow ID").is_err());
        assert_eq!(p, before);
    }

    #[test]
    fn cells_follow_tasks_through_outline_and_row_edits() {
        let mut p = Project::new("Rows", Date::from_ymd(2026, 1, 5).unwrap());
        let a = p.add_task("A", 480).unwrap();
        let b = p.add_task("B", 480).unwrap();
        let c = p.add_task("C", 480).unwrap();
        let column = p.add_custom_column("Owner").unwrap();
        p.set_custom_value(b, column, "Sam").unwrap();
        p.indent(&[b]).unwrap();
        p.outdent(&[b]).unwrap();
        p.move_tasks(&[b], Some(a)).unwrap();
        assert_eq!(p.task(b).unwrap().custom_values.get(&column).map(String::as_str), Some("Sam"));
        p.delete_tasks(&[c]).unwrap();
        assert_eq!(p.task(b).unwrap().custom_values.len(), 1);
        p.set_custom_value(b, column, "").unwrap();
        assert!(p.task(b).unwrap().custom_values.is_empty());
        p.set_custom_value(b, column, "Sam").unwrap();
        p.delete_tasks(&[b]).unwrap();
        assert!(p.tasks.iter().all(|t| t.custom_values.is_empty()));
    }
}
