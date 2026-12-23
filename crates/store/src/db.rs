//! The database thread: one OS thread owns the connection and runs closures sent to it.

use crate::{Result, StoreError};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// Handle to the thread. Dropping it lets the queued work finish, checkpoints the
/// WAL, closes the connection and joins the thread.
pub(crate) struct Db {
    jobs: Option<Sender<Job>>,
    worker: Option<JoinHandle<()>>,
}

impl Db {
    pub fn spawn(conn: Connection) -> Result<Self> {
        let (jobs, queue) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("rustycrew-store".into())
            .spawn(move || serve(conn, queue))
            .map_err(|err| crate::open::io_error("cannot start the database thread", &err))?;
        Ok(Self {
            jobs: Some(jobs),
            worker: Some(worker),
        })
    }

    /// Runs `work` on the database thread and waits for its result. The work still
    /// runs if the caller stops waiting, so a cancelled call never leaves half a change.
    pub async fn run<T, F>(&self, work: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |conn| {
            // The caller may be gone; the work is done either way.
            let _ = reply.send(work(conn));
        });
        self.jobs
            .as_ref()
            .ok_or(StoreError::Closed)?
            .send(job)
            .map_err(|_| StoreError::Closed)?;
        answer.await.map_err(|_| StoreError::Closed)?
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        // Closing the channel ends the loop once the queue is empty.
        self.jobs = None;
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            tracing::error!("the database thread panicked");
        }
    }
}

/// Starts a write transaction. It takes the write lock at once, so the busy timeout
/// applies even when another process writes to the same file; a read transaction that
/// is upgraded later fails immediately instead if the file changed in between.
pub(crate) fn begin(conn: &mut Connection) -> Result<Transaction<'_>> {
    Ok(conn.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

fn serve(mut conn: Connection, queue: Receiver<Job>) {
    while let Ok(job) = queue.recv() {
        job(&mut conn);
    }
    close(conn);
}

fn close(conn: Connection) {
    if let Err(err) = conn.execute_batch("PRAGMA optimize") {
        tracing::warn!("PRAGMA optimize failed: {err}");
    }
    if let Err(err) = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())) {
        tracing::warn!("WAL checkpoint failed: {err}");
    }
    if let Err((_, err)) = conn.close() {
        tracing::warn!("closing the database failed: {err}");
    }
}
