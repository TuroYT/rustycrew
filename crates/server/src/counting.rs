//! Counts, in the background, what the agents used in every conversation they keep on this
//! machine, started here or not. One file at a time, resting as long as it worked, and on
//! again from where each file was left.

use crate::{Shared, util::now};
use rustycrew_agents::history::{Cursor, Source, UsageFile};
use rustycrew_proto::{AgentId, HistoryProgress, Millis, Settings};
use rustycrew_store::{CountedFile, CountedRequest};
use std::{
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{sync::Notify, task::spawn_blocking, time::sleep};

/// Requests saved at once.
const BATCH: usize = 500;
/// Between two looks at the files when nobody asks.
const EVERY: Duration = Duration::from_secs(10 * 60);
/// A look that somebody asks for is not made sooner than this after the last one.
const AT_LEAST: Millis = 30_000;
const DAY: Millis = 24 * 60 * 60 * 1000;
/// Stands for the size of a file that is not read to its end.
const UNFINISHED: i64 = -1;

#[derive(Default)]
pub struct Counting {
    progress: Mutex<Option<HistoryProgress>>,
    asked: Notify,
    looked_at: AtomicI64,
}

impl Counting {
    /// How far the count is. `None` when nothing is being read.
    pub fn progress(&self) -> Option<HistoryProgress> {
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, progress: Option<HistoryProgress>) {
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner) = progress;
    }

    /// Somebody looks at the figures: what was said since the last look is wanted.
    pub fn ask(&self) {
        if now() - self.looked_at.load(Ordering::Relaxed) >= AT_LEAST {
            self.asked.notify_one();
        }
    }
}

pub(crate) fn start(app: &Shared) {
    let app = app.clone();
    tokio::spawn(async move {
        loop {
            if let Err(error) = pass(&app).await {
                tracing::warn!("could not count the usage of past conversations: {error}");
            }
            app.counting.set(None);
            app.counting.looked_at.store(now(), Ordering::Relaxed);
            tokio::select! {
                () = sleep(EVERY) => {}
                () = app.counting.asked.notified() => {}
            }
        }
    });
}

/// The folders with conversations, each with the agent its usage is shown under. Those of the
/// built-in agents count also when the person moved or turned off the agent.
fn sources(app: &Shared, settings: &Settings) -> Vec<(AgentId, Source)> {
    let mut sources: Vec<(AgentId, Source)> = Vec::new();
    let mut agents = app.catalog.startable(settings);
    agents.sort_by_key(|(id, ..)| *id != settings.default_config.agent);
    agents.extend(app.catalog.startable(&Settings::default()));
    for (id, launch, _) in agents {
        if let Some(source) = Source::of(&launch)
            && !sources.iter().any(|(_, known)| *known == source)
        {
            sources.push((id, source));
        }
    }
    sources
}

struct Work {
    agent: AgentId,
    source: Source,
    file: UsageFile,
    path: String,
    cursor: Cursor,
}

async fn pass(app: &Shared) -> anyhow::Result<()> {
    let settings = app.store.settings().await?;
    read(app, sources(app, &settings)).await
}

/// Reads what was added to the files of these folders since the last time.
async fn read(app: &Shared, sources: Vec<(AgentId, Source)>) -> anyhow::Result<()> {
    let known = app.store.counted_files().await?;
    let work = spawn_blocking(move || {
        let mut work = Vec::new();
        for (agent, source) in sources {
            for file in source.usage_files() {
                let Some(path) = file.path.to_str().map(str::to_owned) else {
                    continue;
                };
                let kept = known.get(&path);
                let size = i64::try_from(file.size).unwrap_or(i64::MAX);
                if kept.is_some_and(|kept| kept.size == size && kept.modified == file.modified) {
                    continue;
                }
                let mut cursor: Cursor = kept
                    .and_then(|kept| serde_json::from_str(&kept.cursor).ok())
                    .unwrap_or_default();
                // Rewritten: read again, which counts nothing twice.
                if cursor.offset > file.size {
                    cursor = Cursor::default();
                }
                work.push(Work {
                    agent: agent.clone(),
                    source: source.clone(),
                    file,
                    path,
                    cursor,
                });
            }
        }
        work
    })
    .await?;
    let mut progress = HistoryProgress {
        done_bytes: 0,
        total_bytes: work.iter().map(|w| w.file.size - w.cursor.offset).sum(),
    };
    if progress.total_bytes == 0 {
        return Ok(());
    }
    app.counting.set(Some(progress));
    for work in work {
        let before = progress.done_bytes;
        let rest = work.file.size - work.cursor.offset;
        if let Err(error) = count(app, work, &mut progress).await {
            tracing::warn!("{error}");
        }
        progress.done_bytes = before + rest;
        app.counting.set(Some(progress));
    }
    Ok(())
}

async fn count(app: &Shared, work: Work, progress: &mut HistoryProgress) -> anyhow::Result<()> {
    let Work {
        agent,
        source,
        file,
        path,
        mut cursor,
    } = work;
    loop {
        let started = Instant::now();
        let from = cursor.offset;
        let (read_from, file_path) = (source.clone(), file.path.clone());
        let (result, reached) = spawn_blocking(move || {
            let result = read_from.usage(&file_path, &mut cursor, BATCH);
            (result, cursor)
        })
        .await?;
        cursor = reached;
        let (spent, more) =
            result.map_err(|error| anyhow::anyhow!("cannot count {path}: {error}"))?;
        let worked = started.elapsed();
        let latest = now() + DAY;
        let requests = spent
            .into_iter()
            .filter(|spent| spent.at <= latest)
            .map(|spent| CountedRequest {
                key: spent.key,
                at: spent.at,
                model: spent.model,
                session: spent.session,
                usage: spent.usage,
                turn: spent.turn,
            })
            .collect();
        let kept = CountedFile {
            path: path.clone(),
            size: if more {
                UNFINISHED
            } else {
                i64::try_from(file.size).unwrap_or(i64::MAX)
            },
            modified: file.modified,
            cursor: serde_json::to_string(&cursor)?,
        };
        app.store.counted_save(&agent, requests, kept).await?;
        progress.done_bytes += cursor.offset.saturating_sub(from);
        progress.done_bytes = progress.done_bytes.min(progress.total_bytes);
        app.counting.set(Some(*progress));
        sleep(worked).await;
        if !more {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests;
