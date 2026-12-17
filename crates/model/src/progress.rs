//! Progress is independent of schedule dates, resource work and costs.
use std::collections::BTreeMap;

use crate::{ModelError, Outline, Project, TaskId};

pub fn check_percent_complete(value: i64) -> Result<u8, ModelError> {
    u8::try_from(value).ok().filter(|n| *n <= 100).ok_or_else(|| ModelError::Invalid("percent complete must be between 0 and 100".into()))
}

impl Project {
    /// A summary's displayed progress is computed and cannot be typed.
    pub fn set_percent_complete(&mut self, id: TaskId, value: i64) -> Result<(), ModelError> {
        let percent = check_percent_complete(value)?;
        self.task(id)?;
        if self.is_summary(id) {
            return Err(ModelError::Invalid("summary percent complete is computed from its subtasks".into()));
        }
        let task = self.task_mut(id)?;
        task.percent_complete = percent;
        task.done = percent == 100;
        Ok(())
    }

    /// All displayed percentages in one linear outline pass. Summaries use leaf durations,
    /// rounded to the nearest whole percent (halves up), without counting nested summaries
    /// twice. Zero-duration leaves have no weight alongside ordinary tasks; a subtree made
    /// entirely of milestones uses their arithmetic mean. No date or cost is changed.
    pub fn percent_complete_rollup(&self) -> BTreeMap<TaskId, u8> {
        let children = Outline::of(self).children();
        // weighted progress, duration, sum of leaf percentages, leaf count
        let mut totals = vec![(0u128, 0u128, 0u128, 0u128); self.tasks.len()];
        let mut result = BTreeMap::new();
        for (row, task) in self.tasks.iter().enumerate().rev() {
            let kids = children.get(row).map(Vec::as_slice).unwrap_or_default();
            let total = if kids.is_empty() {
                let weight = u128::try_from(task.duration).unwrap_or(0);
                let percent = u128::from(task.percent_complete.min(100));
                (weight.saturating_mul(percent), weight, percent, 1)
            } else {
                kids.iter().filter_map(|r| totals.get(*r)).fold((0u128, 0u128, 0u128, 0u128), |a, b| {
                    (a.0.saturating_add(b.0), a.1.saturating_add(b.1), a.2.saturating_add(b.2), a.3.saturating_add(b.3))
                })
            };
            let (numerator, denominator) = if total.1 > 0 { (total.0, total.1) } else { (total.2, total.3.max(1)) };
            let percent = numerator.saturating_add(denominator / 2) / denominator;
            result.insert(task.id, u8::try_from(percent).unwrap_or(100).min(100));
            if let Some(slot) = totals.get_mut(row) {
                *slot = total;
            }
        }
        result
    }

    pub fn percent_complete(&self, id: TaskId) -> Result<u8, ModelError> {
        self.task(id)?;
        Ok(self.percent_complete_rollup().get(&id).copied().unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, MAX_MINUTES};

    #[test]
    fn nested_summaries_weight_leaf_durations_without_double_counting() {
        let mut p = Project::new("Progress", Date::from_ymd(2026, 1, 5).unwrap());
        let root = p.add_task("Root", 9999).unwrap();
        let inner = p.add_task("Inner", 9999).unwrap();
        let a = p.add_task("A", 480).unwrap();
        let b = p.add_task("B", 1440).unwrap();
        let milestone = p.add_task("Milestone", 0).unwrap();
        for (t, level) in p.tasks.iter_mut().zip([1, 2, 3, 2, 2]) {
            t.outline_level = level;
        }
        p.set_percent_complete(a, 100).unwrap();
        p.set_percent_complete(b, 0).unwrap();
        p.set_percent_complete(milestone, 100).unwrap();
        let before = p.clone();
        assert_eq!(p.percent_complete(inner).unwrap(), 100);
        assert_eq!(p.percent_complete(root).unwrap(), 25);
        assert!(p.set_percent_complete(root, 30).is_err());
        for bad in [-1, 101, i64::MAX, i64::MIN] {
            assert!(p.set_percent_complete(a, bad).is_err());
        }
        assert_eq!(p, before);
        p.task_mut(a).unwrap().duration = MAX_MINUTES;
        p.task_mut(b).unwrap().duration = MAX_MINUTES;
        assert_eq!(p.percent_complete(root).unwrap(), 50);
    }

    #[test]
    fn milestone_only_summary_has_a_defined_rollup_and_done_tracks_progress() {
        let mut p = Project::new("Milestones", Date::from_ymd(2026, 1, 5).unwrap());
        let root = p.add_task("Root", 0).unwrap();
        let a = p.add_task("A", 0).unwrap();
        let b = p.add_task("B", 0).unwrap();
        p.indent(&[a, b]).unwrap();
        p.set_percent_complete(a, 100).unwrap();
        assert!(p.task(a).unwrap().done);
        assert_eq!(p.percent_complete(root).unwrap(), 50);
        p.set_percent_complete(b, 100).unwrap();
        assert_eq!(p.percent_complete(root).unwrap(), 100);
        p.set_percent_complete(a, 99).unwrap();
        assert!(!p.task(a).unwrap().done);
    }
}
