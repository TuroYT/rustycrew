//! Files marked as viewed, remembered by this browser. A mark holds until the file's
//! changes are different.

use crate::prefs::storage;
use rustycrew_proto::ThreadId;
use std::collections::BTreeMap;

const KEY: &str = "rustycrew.viewed";
/// Threads whose marks are kept.
const MAX_THREADS: usize = 30;

/// Path to [`super::model::FileModel::print`].
pub type Marks = BTreeMap<String, u64>;
/// Most recent first.
type Threads = Vec<(ThreadId, Marks)>;

fn replace(threads: &mut Threads, id: &ThreadId, marks: &Marks) {
    threads.retain(|(known, _)| known != id);
    if !marks.is_empty() {
        threads.insert(0, (id.clone(), marks.clone()));
    }
    threads.truncate(MAX_THREADS);
}

pub fn load(id: &ThreadId) -> Marks {
    let threads: Threads = storage::get_json(KEY).unwrap_or_default();
    let known = threads.into_iter().find(|(known, _)| known == id);
    known.map(|(_, marks)| marks).unwrap_or_default()
}

pub fn save(id: &ThreadId, marks: &Marks) {
    let mut threads: Threads = storage::get_json(KEY).unwrap_or_default();
    replace(&mut threads, id, marks);
    storage::set(KEY, &threads);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_threads_are_kept() {
        let marks = Marks::from([("a".to_owned(), u64::MAX)]);
        let mut threads = Threads::new();
        for n in 0..=MAX_THREADS {
            replace(&mut threads, &ThreadId::new(n.to_string()), &marks);
        }
        assert_eq!(threads.len(), MAX_THREADS);
        assert_eq!(threads[0].0.as_str(), "30");
        assert!(!threads.iter().any(|(id, _)| id.as_str() == "0"));
        replace(&mut threads, &"30".into(), &Marks::new());
        assert_eq!(threads.len(), MAX_THREADS - 1);
        let json = serde_json::to_string(&threads).unwrap();
        assert_eq!(serde_json::from_str::<Threads>(&json).unwrap(), threads);
    }
}
