//! Bounded MSPDI XML owned by the interchange layer but stored with a project.
//!
//! The model deliberately does not interpret these elements.  They are opaque, validated XML
//! fragments which let an MSPDI import/export round trip carry fields that ProjectCraft does not
//! display yet.  The interchange layer decides which fragments are still compatible with the
//! current schedule before writing them.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{BaselineTask, Date, DurationUnit, ResourceId, TaskId};

/// Maximum number of preserved XML elements in one project.
pub const MAX_PRESERVED_ELEMENTS: usize = 100_000;
/// Maximum UTF-8 bytes of preserved XML in one project file.
pub const MAX_PRESERVED_XML_BYTES: usize = 8 * 1024 * 1024;
/// Maximum bytes in one preserved XML element.
pub const MAX_PRESERVED_ELEMENT_BYTES: usize = 1024 * 1024;

/// One source XML child, in its source order within its owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreservedElement {
    pub name: String,
    /// Shared because undo snapshots clone the project while the imported XML is unchanged.
    pub xml: Arc<str>,
    pub order: u32,
}

/// Opaque XML children and the source values used to decide whether an edit invalidates them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PreservedObject {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<PreservedElement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guard: Vec<String>,
}

impl PreservedObject {
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty() && self.guard.is_empty()
    }
}

/// A task's preserved MSPDI children, including the source dates for manual and computed fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PreservedTask {
    #[serde(flatten)]
    pub object: PreservedObject,
    #[serde(default)]
    pub manual: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_start: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_finish: Option<Date>,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub duration_unit: DurationUnit,
    /// The original Baseline 0 element, when it was imported. Other baseline numbers stay in
    /// `object.elements`; this prevents a generated baseline from being written twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_zero: Option<Arc<str>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_zero_values: Option<BaselineTask>,
}

/// An imported task date which is still authoritative until the task is edited.
///
/// The scheduler treats these days as working only for the imported schedule.  Keeping this
/// separate from opaque XML means a task with no otherwise-preserved MSPDI children still keeps
/// the dates the file supplied, and the state survives a ProjectCraft save/reopen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedTaskDates {
    pub start: Option<Date>,
    pub finish: Option<Date>,
    #[serde(default)]
    pub pin_start: bool,
    #[serde(default)]
    pub pin_finish: bool,
}

impl ImportedTaskDates {
    pub fn is_empty(self) -> bool {
        (!self.pin_start || self.start.is_none()) && (!self.pin_finish || self.finish.is_none())
    }
}

impl PartialEq for PreservedTask {
    fn eq(&self, other: &Self) -> bool {
        // These dates are compatibility guards, not preserved output.  They may legitimately
        // change after a round trip when the exporter writes the current scheduled result.
        self.object == other.object
            && self.manual == other.manual
            && self.duration == other.duration
            && self.duration_unit == other.duration_unit
            && self.baseline_zero == other.baseline_zero
            && self.baseline_zero_values == other.baseline_zero_values
    }
}

impl Eq for PreservedTask {}

impl PreservedTask {
    pub fn is_empty(&self) -> bool {
        self.object.is_empty()
            && !self.manual
            && self.source_start.is_none()
            && self.source_finish.is_none()
            && self.baseline_zero.is_none()
            && self.baseline_zero_values.is_none()
    }
}

/// MSPDI elements not interpreted by ProjectCraft, indexed by source Unique ID.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MspdiPreserved {
    #[serde(default, skip_serializing_if = "PreservedObject::is_empty")]
    pub project: PreservedObject,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tasks: BTreeMap<TaskId, PreservedTask>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resources: BTreeMap<ResourceId, PreservedObject>,
    /// Assignments have no stable identity in the model; keys begin with `TaskUID/ResourceUID`
    /// and include a source occurrence when more than one assignment shares that pair.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assignments: BTreeMap<String, PreservedObject>,
    /// Calendars other than the project calendar are retained by their MSPDI UID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub calendars: BTreeMap<i64, PreservedObject>,
    /// The source calendar UID used by each resource, so opaque calendar children can follow the
    /// generated resource calendar on export.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resource_calendar_uids: BTreeMap<ResourceId, i64>,
    /// File dates that remain authoritative until a scheduling edit is made.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub schedule_pins: BTreeMap<TaskId, ImportedTaskDates>,
}

impl MspdiPreserved {
    pub fn is_empty(&self) -> bool {
        self.project.is_empty()
            && self.tasks.is_empty()
            && self.resources.is_empty()
            && self.assignments.is_empty()
            && self.calendars.is_empty()
            && self.resource_calendar_uids.is_empty()
            && self.schedule_pins.is_empty()
    }

    /// Checks the limits applied to imported opaque XML before a project is accepted from disk.
    pub fn check(&self) -> Result<(), String> {
        let mut count = 0usize;
        let mut bytes = 0usize;
        fn add(object: &PreservedObject, count: &mut usize, bytes: &mut usize) -> Result<(), String> {
            *count = count.saturating_add(object.elements.len());
            for element in &object.elements {
                if element.name.is_empty() || element.xml.len() > MAX_PRESERVED_ELEMENT_BYTES {
                    return Err("a preserved MSPDI element is too large or has no name".into());
                }
                *bytes = bytes.saturating_add(element.xml.len());
            }
            Ok(())
        }
        add(&self.project, &mut count, &mut bytes)?;
        for task in self.tasks.values() {
            add(&task.object, &mut count, &mut bytes)?;
            if let Some(xml) = &task.baseline_zero {
                count = count.saturating_add(1);
                if xml.len() > MAX_PRESERVED_ELEMENT_BYTES {
                    return Err("a preserved baseline element is too large".into());
                }
                bytes = bytes.saturating_add(xml.len());
            }
        }
        for resource in self.resources.values() {
            add(resource, &mut count, &mut bytes)?;
        }
        for assignment in self.assignments.values() {
            add(assignment, &mut count, &mut bytes)?;
        }
        for calendar in self.calendars.values() {
            add(calendar, &mut count, &mut bytes)?;
        }
        if count > MAX_PRESERVED_ELEMENTS {
            return Err(format!("more than {MAX_PRESERVED_ELEMENTS} preserved MSPDI elements"));
        }
        if bytes > MAX_PRESERVED_XML_BYTES {
            return Err(format!("more than {} MB of preserved MSPDI XML", MAX_PRESERVED_XML_BYTES / 1024 / 1024));
        }
        Ok(())
    }
}
