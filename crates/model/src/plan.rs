//! Plan visibility is independent of task sheet columns and export fields.

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{SeqAccess, Visitor},
};

use crate::{ModelError, Project};

/// Built-in Plan columns. Serialized values are their canonical headings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanColumn {
    #[serde(rename = "ID")]
    Id,
    Done,
    #[serde(rename = "Task Name")]
    TaskName,
    #[serde(rename = "% Complete")]
    PercentComplete,
    #[serde(rename = "Resource Names")]
    ResourceNames,
    Start,
    Finish,
    #[serde(rename = "Planned finish")]
    PlannedFinish,
    #[serde(rename = "Late, days")]
    LateDays,
    #[serde(rename = "Fixed Cost")]
    FixedCost,
    Accounting,
}

impl PlanColumn {
    /// All built-in columns in Plan order, including mandatory columns.
    pub const ALL: [Self; 11] = [
        Self::Id,
        Self::Done,
        Self::TaskName,
        Self::PercentComplete,
        Self::ResourceNames,
        Self::Start,
        Self::Finish,
        Self::PlannedFinish,
        Self::LateDays,
        Self::FixedCost,
        Self::Accounting,
    ];

    /// The Plan columns whose visibility can be changed by the owner.
    pub const OPTIONAL: [Self; 6] =
        [Self::PercentComplete, Self::ResourceNames, Self::PlannedFinish, Self::LateDays, Self::FixedCost, Self::Accounting];

    pub fn name(self) -> &'static str {
        match self {
            Self::Id => "ID",
            Self::Done => "Done",
            Self::TaskName => "Task Name",
            Self::PercentComplete => "% Complete",
            Self::ResourceNames => "Resource Names",
            Self::Start => "Start",
            Self::Finish => "Finish",
            Self::PlannedFinish => "Planned finish",
            Self::LateDays => "Late, days",
            Self::FixedCost => "Fixed Cost",
            Self::Accounting => "Accounting",
        }
    }

    /// Reads a heading, ignoring surrounding whitespace and ASCII case.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(name.trim()))
    }

    pub fn is_mandatory(self) -> bool {
        matches!(self, Self::Id | Self::Done | Self::TaskName | Self::Start | Self::Finish)
    }
}

/// Hidden optional Plan columns, unique and in Plan order. Empty means show all.
/// Construction and deserialization always discard mandatory columns. Files from
/// newer versions may contain unknown headings; those are silently ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct HiddenPlanColumns(Vec<PlanColumn>);

impl HiddenPlanColumns {
    pub fn new(columns: impl IntoIterator<Item = PlanColumn>) -> Self {
        let mut hidden = Vec::new();
        for column in columns {
            if !column.is_mandatory() && !hidden.contains(&column) {
                hidden.push(column);
            }
        }
        Self(PlanColumn::ALL.into_iter().filter(|c| hidden.contains(c)).collect())
    }

    /// Strict command/UI input: unknown headings are errors, mandatory ones ignored.
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Self, ModelError> {
        let mut hidden = Self::default();
        for name in names {
            let column = PlanColumn::from_name(name).ok_or_else(|| {
                let name: String = name.chars().take(30).collect();
                ModelError::Invalid(format!("`{name}` is not a Plan column"))
            })?;
            hidden = hidden.with(column, true);
        }
        Ok(hidden)
    }

    pub fn hidden(&self) -> &[PlanColumn] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, column: PlanColumn) -> bool {
        !column.is_mandatory() && self.0.contains(&column)
    }

    pub fn is_hidden(&self, column: PlanColumn) -> bool {
        self.contains(column)
    }

    /// Returns visibility with one column hidden or shown; mandatory columns stay shown.
    pub fn with(&self, column: PlanColumn, hidden: bool) -> Self {
        Self::new(self.0.iter().copied().filter(|c| *c != column).chain(hidden.then_some(column)))
    }
}

impl<'de> Deserialize<'de> for HiddenPlanColumns {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HiddenVisitor;
        impl<'de> Visitor<'de> for HiddenVisitor {
            type Value = HiddenPlanColumns;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a list of hidden Plan column headings")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                #[derive(Deserialize)]
                #[serde(untagged)]
                enum Item {
                    Name(String),
                    Other(serde::de::IgnoredAny),
                }
                let mut hidden = HiddenPlanColumns::default();
                while let Some(item) = seq.next_element::<Item>()? {
                    if let Item::Name(name) = item
                        && let Some(column) = PlanColumn::from_name(&name)
                    {
                        hidden = hidden.with(column, true);
                    }
                }
                Ok(hidden)
            }
        }
        deserializer.deserialize_seq(HiddenVisitor)
    }
}

impl Project {
    /// Whether a Plan column is hidden. Mandatory columns always return false.
    pub fn plan_column_hidden(&self, column: PlanColumn) -> bool {
        self.hidden_plan_columns.is_hidden(column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_and_visibility_are_normalized() {
        for c in PlanColumn::ALL {
            assert_eq!(PlanColumn::from_name(&format!(" {} ", c.name().to_uppercase())), Some(c));
        }
        let hidden = HiddenPlanColumns::new(PlanColumn::ALL);
        assert_eq!(hidden.hidden().len(), 6);
        for c in PlanColumn::ALL {
            assert_eq!(hidden.is_hidden(c), !c.is_mandatory());
            assert!(!hidden.with(c, false).is_hidden(c));
            assert_eq!(HiddenPlanColumns::default().with(c, true).is_hidden(c), !c.is_mandatory());
        }
        assert!(HiddenPlanColumns::from_names(["Fixed Cost", "unknown"]).is_err());
        assert_eq!(HiddenPlanColumns::from_names([" accounting ", "ID", "Accounting"]).unwrap().hidden(), &[PlanColumn::Accounting]);
    }

    #[test]
    fn old_files_default_to_shown_and_unknown_columns_are_ignored() {
        let fields = [("name", "Plan"), ("start", "2026-01-05")];
        let d = serde::de::value::MapDeserializer::<_, serde::de::value::Error>::new(fields.into_iter());
        let project = Project::deserialize(d).unwrap();
        assert!(project.hidden_plan_columns.is_empty());

        let names = ["ID", "Done", "Task Name", "Start", "Finish", "Future column", "Accounting", "Accounting"];
        let d = serde::de::value::SeqDeserializer::<_, serde::de::value::Error>::new(names.into_iter());
        let hidden = HiddenPlanColumns::deserialize(d).unwrap();
        assert_eq!(hidden.hidden(), &[PlanColumn::Accounting]);
    }
}
