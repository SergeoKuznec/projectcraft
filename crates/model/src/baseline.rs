//! The original-plan snapshot shown by the Plan view.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Date, ModelError, Project, Schedule, TaskId};

/// One task's saved original-plan values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineTask {
    pub start: Date,
    pub finish: Date,
    pub cost: i64,
}

/// Baseline 0: a value for each task that existed when the plan was remembered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    pub tasks: BTreeMap<TaskId, BaselineTask>,
}

impl Baseline {
    /// Captures the scheduled dates and current task costs in stable-ID order.
    pub fn capture(project: &Project, schedule: &Schedule) -> Result<Self, ModelError> {
        let costs = project.cost_by_task();
        let mut tasks = BTreeMap::new();
        for task in &project.tasks {
            let dates = schedule.tasks.get(&task.id).ok_or(ModelError::NoTask(task.id))?;
            tasks.insert(task.id, BaselineTask { start: dates.start, finish: dates.finish, cost: costs.get(&task.id).copied().unwrap_or(0) });
        }
        Ok(Self { tasks })
    }

    /// The project total represented by the baseline. Summary rows are rollups, so their child
    /// totals are removed before the summary's own cost is included.
    pub fn total_cost(&self, project: &Project) -> i64 {
        let outline = crate::Outline::of(project);
        let mut own = Vec::with_capacity(project.tasks.len());
        for task in &project.tasks {
            own.push(self.tasks.get(&task.id).map_or(0, |value| value.cost));
        }
        for (row, children) in outline.children().iter().enumerate().rev() {
            let child_total = children.iter().fold(0i64, |sum, child| sum.saturating_add(own.get(*child).copied().unwrap_or(0)));
            if let Some(value) = own.get_mut(row)
                && outline.is_summary(row)
            {
                *value = value.saturating_sub(child_total);
            }
        }
        own.into_iter().fold(0i64, i64::saturating_add)
    }
}
