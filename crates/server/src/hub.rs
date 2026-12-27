//! Fan-out of changes to connected clients.
//!
//! Consistency rule: whoever changes a thread holds its [`Gate`] while it saves and
//! publishes, and whoever takes a snapshot holds the same gate while it reads and
//! registers. A subscriber therefore sees a snapshot at `seq` N, then N+1, N+2, …
//!
//! A thread costs memory only while someone holds its gate, watches it, or has live
//! text in it. Its next stream then starts above every number used before, so a frame
//! left over from the old stream can never look new.

use rustycrew_proto::*;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, mpsc};

/// Frames waiting for one slow client before it is told it lagged.
pub const CLIENT_BUFFER: usize = 1024;

/// One connected WebSocket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClientId(pub u64);

#[derive(Clone, Default)]
pub struct Hub {
    state: Arc<Mutex<State>>,
    /// Git operations that run now. Kept here because they are reported to every client.
    pub operations: crate::api::operations::Operations,
}

#[derive(Default)]
struct State {
    last_client: u64,
    clients: HashMap<ClientId, Client>,
    /// Clients whose browser runs on the server's own machine.
    local: HashSet<ClientId>,
    threads: HashMap<ThreadId, Slot>,
    /// Highest sequence number used by any thread whose stream was released.
    seq_floor: u64,
}

struct Client {
    frames: mpsc::Sender<ServerFrame>,
    /// `Lagged` is in the buffer and was not read yet.
    lagged: bool,
    /// Terminal output waits behind the hub, where [`Hub::waiting`] does not count it.
    congested: bool,
    /// A message is on its way into the connection, which may take long when it is slow.
    writing: bool,
    threads: HashSet<ThreadId>,
}

struct Slot {
    /// Cloned only while the hub's state is locked, so a count of one means nobody
    /// holds the gate or waits for it.
    stream: Arc<AsyncMutex<Stream>>,
    subscribers: HashSet<ClientId>,
}

struct Stream {
    seq: u64,
    /// In timeline order.
    live: Vec<Item>,
}

/// Exclusive access to one thread's change stream.
pub struct Gate {
    // Declared first: the stream must be let go before `lease` checks whether it is idle.
    stream: OwnedMutexGuard<Stream>,
    lease: Lease,
}

/// Releases an idle thread when dropped, also when waiting for the gate is cancelled.
struct Lease {
    hub: Hub,
    thread: ThreadId,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Nothing panics halfway through an update, so the state is sound even if poisoned.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers a client. When its buffer is full, frames are dropped and it receives one `Lagged`.
    pub fn connect(&self) -> (ClientId, mpsc::Receiver<ServerFrame>) {
        // One slot more than advertised, kept for `Lagged`.
        let (frames, receiver) = mpsc::channel(CLIENT_BUFFER + 1);
        let mut state = self.state();
        state.last_client += 1;
        let id = ClientId(state.last_client);
        state.clients.insert(
            id,
            Client {
                frames,
                lagged: false,
                congested: false,
                writing: false,
                threads: HashSet::new(),
            },
        );
        (id, receiver)
    }

    /// Its receiver ends once the frames already waiting are read.
    pub fn disconnect(&self, client: ClientId) {
        self.state().disconnect(client);
    }

    pub fn disconnect_all_of(&self, clients: &[ClientId]) {
        let mut state = self.state();
        for client in clients {
            state.disconnect(*client);
        }
    }

    /// Frames this client has not read yet. `None` once disconnected.
    pub fn waiting(&self, client: ClientId) -> Option<usize> {
        let state = self.state();
        let frames = &state.clients.get(&client)?.frames;
        Some(frames.max_capacity() - frames.capacity())
    }

    /// Tells that this client has much terminal output on its way, or no longer.
    pub fn set_congested(&self, client: ClientId, congested: bool) {
        if let Some(client) = self.state().clients.get_mut(&client) {
            client.congested = congested;
        }
    }

    /// See [`Self::set_congested`]. `None` once disconnected.
    pub fn is_congested(&self, client: ClientId) -> Option<bool> {
        Some(self.state().clients.get(&client)?.congested)
    }

    pub fn set_writing(&self, client: ClientId, writing: bool) {
        if let Some(client) = self.state().clients.get_mut(&client) {
            client.writing = writing;
        }
    }

    /// Whether what is sent now leaves at once: nothing is being written, and at most this
    /// much waits before it.
    pub fn is_ready(&self, client: ClientId, most: usize) -> bool {
        let state = self.state();
        state.clients.get(&client).is_some_and(|client| {
            let waiting = client.frames.max_capacity() - client.frames.capacity();
            !client.congested && !client.writing && waiting <= most
        })
    }

    /// The client's browser runs on the machine of the server.
    pub fn mark_local(&self, client: ClientId) {
        let mut state = self.state();
        if state.clients.contains_key(&client) {
            state.local.insert(client);
        }
    }

    pub fn is_local(&self, client: ClientId) -> bool {
        self.state().local.contains(&client)
    }

    /// Any frame, to every client.
    pub fn broadcast(&self, frame: ServerFrame) {
        for client in self.state().clients.values_mut() {
            client.push(frame.clone());
        }
    }

    /// To every client.
    pub fn shell(&self, change: ShellChange) {
        for client in self.state().clients.values_mut() {
            client.push(ServerFrame::Shell {
                change: change.clone(),
            });
        }
    }

    /// Waits for the thread's gate.
    pub async fn gate(&self, thread: &ThreadId) -> Gate {
        let lease = Lease {
            hub: self.clone(),
            thread: thread.clone(),
        };
        let stream = self.state().stream(thread);
        let stream = stream.lock_owned().await;
        Gate { stream, lease }
    }

    pub fn unsubscribe(&self, client: ClientId, thread: &ThreadId) {
        let mut state = self.state();
        if let Some(client) = state.clients.get_mut(&client) {
            client.threads.remove(thread);
        }
        state.drop_subscriber(client, thread);
    }

    /// Sends one frame to one client.
    pub fn send(&self, client: ClientId, frame: ServerFrame) {
        if let Some(client) = self.state().clients.get_mut(&client) {
            client.push(frame);
        }
    }
}

impl Client {
    fn push(&mut self, frame: ServerFrame) {
        let free = self.frames.capacity();
        // The buffer only drains while lagging, so an empty one means `Lagged` was read.
        // Resuming any earlier could drop frames the client would never hear about.
        if self.lagged && free == self.frames.max_capacity() {
            self.lagged = false;
        }
        if self.lagged {
            return;
        }
        let frame = if free > 1 {
            frame
        } else {
            self.lagged = true;
            ServerFrame::Lagged
        };
        // Fails only when the receiver is gone; its owner then calls `disconnect`.
        let _ = self.frames.try_send(frame);
    }
}

impl State {
    fn stream(&mut self, thread: &ThreadId) -> Arc<AsyncMutex<Stream>> {
        let seq = self.seq_floor;
        let slot = self.threads.entry(thread.clone()).or_insert_with(|| Slot {
            stream: Arc::new(AsyncMutex::new(Stream {
                seq,
                live: Vec::new(),
            })),
            subscribers: HashSet::new(),
        });
        slot.stream.clone()
    }

    fn disconnect(&mut self, client: ClientId) {
        self.local.remove(&client);
        let Some(gone) = self.clients.remove(&client) else {
            return;
        };
        for thread in &gone.threads {
            self.drop_subscriber(client, thread);
        }
    }

    fn drop_subscriber(&mut self, client: ClientId, thread: &ThreadId) {
        if let Some(slot) = self.threads.get_mut(thread) {
            slot.subscribers.remove(&client);
            self.release_if_idle(thread);
        }
    }

    fn release_if_idle(&mut self, thread: &ThreadId) {
        let Some(slot) = self.threads.get(thread) else {
            return;
        };
        if !slot.subscribers.is_empty() || Arc::strong_count(&slot.stream) > 1 {
            return;
        }
        let Ok(stream) = slot.stream.try_lock() else {
            return;
        };
        if !stream.live.is_empty() {
            return;
        }
        self.seq_floor = self.seq_floor.max(stream.seq);
        drop(stream);
        self.threads.remove(thread);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.hub.state().release_if_idle(&self.thread);
    }
}

impl Gate {
    /// Sequence number of the last published change.
    pub fn seq(&self) -> u64 {
        self.stream.seq
    }

    /// Does nothing for a client that disconnected meanwhile.
    pub fn subscribe(&mut self, client: ClientId) {
        let thread = &self.lease.thread;
        let mut state = self.lease.hub.state();
        let State {
            clients, threads, ..
        } = &mut *state;
        if let (Some(entry), Some(slot)) = (clients.get_mut(&client), threads.get_mut(thread)) {
            entry.threads.insert(thread.clone());
            slot.subscribers.insert(client);
        }
    }

    /// Numbers the change and sends it to every subscriber. Save it to the store first,
    /// except for `Append`, whose text must be in the live overlay.
    pub fn publish(&mut self, change: ThreadChange) {
        self.stream.seq += 1;
        let thread = &self.lease.thread;
        let mut state = self.lease.hub.state();
        let State {
            clients, threads, ..
        } = &mut *state;
        let Some(slot) = threads.get(thread) else {
            return;
        };
        for client in &slot.subscribers {
            if let Some(client) = clients.get_mut(client) {
                client.push(ServerFrame::Thread {
                    thread_id: thread.clone(),
                    seq: self.stream.seq,
                    change: change.clone(),
                });
            }
        }
    }

    /// Items whose newest text is not in the store yet. Snapshots prefer these over stored rows.
    pub fn live(&self) -> Vec<Item> {
        self.stream.live.clone()
    }

    pub fn live_set(&mut self, item: Item) {
        let live = &mut self.stream.live;
        live.retain(|other| other.id != item.id);
        let at = live.partition_point(|other| other.ordinal <= item.ordinal);
        live.insert(at, item);
    }

    /// Does nothing when the item is not live or its body has no text to grow.
    pub fn live_append(&mut self, id: &ItemId, text: &str) {
        let item = self.stream.live.iter_mut().find(|item| item.id == *id);
        if let Some(shown) = item.and_then(|item| item.body.text_mut()) {
            shown.push_str(text);
        }
    }

    pub fn live_clear(&mut self, id: &ItemId) {
        self.stream.live.retain(|item| item.id != *id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn text(id: &str, ordinal: i64, text: &str) -> Item {
        Item {
            id: id.into(),
            turn_id: None,
            parent_id: None,
            ordinal,
            created_at: 0,
            ended_at: None,
            body: ItemBody::Assistant {
                text: text.into(),
                streaming: true,
            },
        }
    }

    fn append(text: &str) -> ThreadChange {
        ThreadChange::Append {
            item_id: "i".into(),
            text: text.into(),
        }
    }

    fn removed(id: usize) -> ShellChange {
        ShellChange::ThreadRemoved {
            id: ThreadId::new(id.to_string()),
        }
    }

    fn drain(frames: &mut mpsc::Receiver<ServerFrame>) -> Vec<ServerFrame> {
        std::iter::from_fn(|| frames.try_recv().ok()).collect()
    }

    fn seqs(frames: &[ServerFrame]) -> Vec<u64> {
        frames
            .iter()
            .filter_map(|frame| match frame {
                ServerFrame::Thread { seq, .. } => Some(*seq),
                _ => None,
            })
            .collect()
    }

    fn streams(hub: &Hub) -> usize {
        hub.state().threads.len()
    }

    #[tokio::test]
    async fn only_subscribers_get_thread_changes_in_order() {
        let hub = Hub::new();
        let (watching, mut seen) = hub.connect();
        let (_other, mut unseen) = hub.connect();
        let thread = "t".into();
        let mut gate = hub.gate(&thread).await;
        gate.publish(append("before"));
        gate.subscribe(watching);
        let at = gate.seq();
        for _ in 0..3 {
            gate.publish(append("x"));
        }
        drop(gate);
        assert_eq!(seqs(&drain(&mut seen)), [at + 1, at + 2, at + 3]);
        assert!(drain(&mut unseen).is_empty());

        hub.unsubscribe(watching, &thread);
        hub.gate(&thread).await.publish(append("after"));
        assert!(drain(&mut seen).is_empty());
    }

    #[tokio::test]
    async fn subscribing_twice_delivers_once() {
        let hub = Hub::new();
        let (client, mut frames) = hub.connect();
        let mut gate = hub.gate(&"t".into()).await;
        gate.subscribe(client);
        gate.subscribe(client);
        gate.publish(append("x"));
        assert_eq!(drain(&mut frames).len(), 1);
    }

    #[test]
    fn a_full_buffer_is_not_a_lag_but_one_more_frame_is() {
        let hub = Hub::new();
        let (_client, mut frames) = hub.connect();
        for n in 0..CLIENT_BUFFER {
            hub.shell(removed(n));
        }
        let received = drain(&mut frames);
        assert_eq!(received.len(), CLIENT_BUFFER);
        assert!(!received.contains(&ServerFrame::Lagged));

        for n in 0..CLIENT_BUFFER + 50 {
            hub.shell(removed(n));
        }
        let received = drain(&mut frames);
        assert_eq!(received.len(), CLIENT_BUFFER + 1);
        assert_eq!(received.last(), Some(&ServerFrame::Lagged));
        let lags = received.iter().filter(|f| **f == ServerFrame::Lagged);
        assert_eq!(lags.count(), 1);

        hub.shell(removed(7));
        assert_eq!(
            drain(&mut frames),
            [ServerFrame::Shell { change: removed(7) }]
        );
    }

    #[test]
    fn nothing_is_delivered_between_a_lag_and_reading_it() {
        let hub = Hub::new();
        let (_client, mut frames) = hub.connect();
        for n in 0..=CLIENT_BUFFER {
            hub.shell(removed(n));
        }
        // Everything but `Lagged` is read: the client does not know yet, so frames still drop.
        for _ in 0..CLIENT_BUFFER {
            frames.try_recv().unwrap();
        }
        hub.shell(removed(1));
        assert_eq!(drain(&mut frames), [ServerFrame::Lagged]);
        hub.shell(removed(2));
        assert_eq!(
            drain(&mut frames),
            [ServerFrame::Shell { change: removed(2) }]
        );
    }

    #[test]
    fn a_slow_client_does_not_hold_back_the_others() {
        let hub = Hub::new();
        let (_slow, _unread) = hub.connect();
        let (_fast, mut frames) = hub.connect();
        for n in 0..CLIENT_BUFFER * 3 {
            hub.shell(removed(n));
            assert_eq!(
                frames.try_recv(),
                Ok(ServerFrame::Shell { change: removed(n) })
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn snapshots_match_the_stream_under_concurrent_publishes() {
        const WRITERS: usize = 4;
        const CHANGES: usize = 200;
        let hub = Hub::new();
        let thread: ThreadId = "t".into();
        hub.gate(&thread).await.live_set(text("i", 1, ""));

        let writers: Vec<_> = (0..WRITERS)
            .map(|_| {
                let (hub, thread) = (hub.clone(), thread.clone());
                tokio::spawn(async move {
                    for _ in 0..CHANGES {
                        let mut gate = hub.gate(&thread).await;
                        gate.live_append(&"i".into(), "é");
                        gate.publish(append("é"));
                        drop(gate);
                        tokio::task::yield_now().await;
                    }
                })
            })
            .collect();
        let readers: Vec<_> = (0..8)
            .map(|n| {
                let (hub, thread) = (hub.clone(), thread.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_micros(n * 150)).await;
                    let (client, mut frames) = hub.connect();
                    let mut gate = hub.gate(&thread).await;
                    gate.subscribe(client);
                    let (mut seq, ItemBody::Assistant { mut text, .. }) =
                        (gate.seq(), gate.live().remove(0).body)
                    else {
                        panic!("not a text item")
                    };
                    drop(gate);
                    while seq < (WRITERS * CHANGES) as u64 {
                        match frames.recv().await {
                            Some(ServerFrame::Thread {
                                seq: next,
                                change: ThreadChange::Append { text: more, .. },
                                ..
                            }) => {
                                assert_eq!(next, seq + 1);
                                seq = next;
                                text.push_str(&more);
                            }
                            other => panic!("unexpected {other:?}"),
                        }
                    }
                    text
                })
            })
            .collect();
        for writer in writers {
            writer.await.unwrap();
        }
        for reader in readers {
            assert_eq!(reader.await.unwrap(), "é".repeat(WRITERS * CHANGES));
        }
    }

    #[tokio::test]
    async fn idle_threads_are_forgotten_and_numbers_never_go_back() {
        let hub = Hub::new();
        let (client, _frames) = hub.connect();
        let thread: ThreadId = "t".into();
        let mut gate = hub.gate(&thread).await;
        gate.publish(append("x"));
        gate.publish(append("x"));
        let used = gate.seq();
        drop(gate);
        assert_eq!(streams(&hub), 0);
        assert!(hub.gate(&thread).await.seq() >= used);

        hub.gate(&thread).await.subscribe(client);
        assert_eq!(streams(&hub), 1);
        hub.disconnect(client);
        assert_eq!(streams(&hub), 0);

        hub.gate(&thread).await.live_set(text("i", 1, "a"));
        assert_eq!(streams(&hub), 1);
        hub.gate(&thread).await.live_clear(&"i".into());
        assert_eq!(streams(&hub), 0);
    }

    #[tokio::test]
    async fn giving_up_on_a_gate_releases_the_thread() {
        let hub = Hub::new();
        let thread: ThreadId = "t".into();
        let held = hub.gate(&thread).await;
        let mut waiting = Box::pin(hub.gate(&thread));
        assert!(
            tokio::time::timeout(Duration::from_millis(10), &mut waiting)
                .await
                .is_err()
        );
        drop(held);
        assert_eq!(streams(&hub), 1);
        drop(waiting);
        assert_eq!(streams(&hub), 0);
    }

    #[tokio::test]
    async fn gates_of_different_threads_do_not_wait() {
        let hub = Hub::new();
        let _held = hub.gate(&"a".into()).await;
        tokio::time::timeout(Duration::from_secs(1), hub.gate(&"b".into()))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_disconnected_client_cannot_subscribe_and_its_receiver_ends() {
        let hub = Hub::new();
        let (client, mut frames) = hub.connect();
        assert_eq!(hub.waiting(client), Some(0));
        hub.shell(removed(1));
        assert_eq!(hub.waiting(client), Some(1));
        hub.disconnect_all_of(&[client, ClientId(999)]);
        assert_eq!(hub.waiting(client), None);
        hub.gate(&"t".into()).await.subscribe(client);
        assert_eq!(streams(&hub), 0);
        hub.send(client, ServerFrame::Lagged);
        assert!(frames.recv().await.is_some());
        assert!(frames.recv().await.is_none());
    }

    #[tokio::test]
    async fn live_items_stay_in_order_and_grow() {
        let hub = Hub::new();
        let mut gate = hub.gate(&"t".into()).await;
        gate.live_set(text("b", 2, "b"));
        gate.live_set(text("a", 1, "a"));
        gate.live_append(&"a".into(), "à");
        gate.live_append(&"unknown".into(), "x");
        gate.live_set(text("b", 2, "B"));
        assert_eq!(gate.live(), [text("a", 1, "aà"), text("b", 2, "B")]);
        gate.live_clear(&"a".into());
        gate.live_clear(&"b".into());
        assert!(gate.live().is_empty());
    }
}
