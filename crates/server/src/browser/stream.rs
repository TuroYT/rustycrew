//! The picture of a page, on its way to the clients that watch.
//!
//! A client gets one frame and says when it is on its screen; only then comes the next. The
//! browser is told to go on when the first of them is ready, so a slow client neither piles
//! up frames nor slows down the others. Frames in between are dropped: what counts is the
//! last one.

use super::{Browser, tab::Tab};
use crate::{
    Shared,
    hub::{ClientId, Hub},
};
use rustycrew_browser::{
    Page,
    page::{Cast, Metrics},
};
use rustycrew_proto::*;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

/// Thirty pictures each second are enough to read by.
const PACE: Duration = Duration::from_millis(33);
/// A page that has not changed for this long gets one sharp picture.
const SETTLED: Duration = Duration::from_millis(250);
/// A client that lost a frame never says that it saw it.
const LOST: Duration = Duration::from_secs(8);
/// Each loss doubles how long the next frame is waited for, up to this many times.
const MOST_LOSSES: u32 = 3;
/// A client that has more than this to read gets no frame on top.
const MAX_WAITING: usize = 8;
/// Far below what a connection carries in one message.
const MAX_FRAME: usize = 4 * 1024 * 1024;
const STILL_QUALITY: u8 = 85;
/// Without anybody, a page is drawn no longer than this.
const UNWATCHED: Duration = Duration::from_secs(10);
/// A person who took control and left gives it back.
pub(super) const LEFT: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(100);
const REST: Duration = Duration::from_secs(2);

const WIDTH: std::ops::RangeInclusive<u32> = 160..=3840;
const HEIGHT: std::ops::RangeInclusive<u32> = 120..=2160;

/// How much a slow connection takes away from the picture while the page moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    #[default]
    Full,
    Less,
    Least,
}

impl Level {
    fn quality(self) -> u8 {
        match self {
            Self::Full => 75,
            Self::Less => 55,
            Self::Least => 35,
        }
    }

    fn size(self) -> f64 {
        match self {
            Self::Full => 1.0,
            Self::Less => 0.75,
            Self::Least => 0.5,
        }
    }

    fn lower(self) -> Self {
        match self {
            Self::Full => Self::Less,
            Self::Less | Self::Least => Self::Least,
        }
    }

    /// The level for a connection on which a frame takes `trip` to be seen.
    fn after(self, trip: Duration) -> Self {
        const SLOW: Duration = Duration::from_millis(250);
        const FAST: Duration = Duration::from_millis(80);
        match self {
            Self::Full if trip > SLOW => Self::Less,
            Self::Less if trip > SLOW => Self::Least,
            Self::Least if trip < FAST => Self::Less,
            Self::Less if trip < FAST => Self::Full,
            level => level,
        }
    }
}

pub struct Viewer {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    on_its_way: Option<Sent>,
    /// Frames in a row that were taken for lost.
    losses: u32,
    seen: u64,
    /// How long frames take, smoothed.
    trip: Duration,
}

/// The frames that a client has not said to have seen. More than one when the first was taken
/// for lost.
#[derive(Clone, Copy, Debug)]
struct Sent {
    first: u64,
    last: u64,
    /// When the first and the last were sent.
    since: Instant,
    again: Instant,
}

impl Viewer {
    pub fn new(width: u32, height: u32, scale: f64) -> Self {
        let scale = if scale.is_finite() { scale } else { 1.0 };
        Self {
            width: width.clamp(*WIDTH.start(), *WIDTH.end()),
            height: height.clamp(*HEIGHT.start(), *HEIGHT.end()),
            scale: scale.clamp(1.0, 2.0),
            on_its_way: None,
            losses: 0,
            seen: 0,
            trip: Duration::ZERO,
        }
    }

    pub fn forget(&mut self) {
        self.on_its_way = None;
        self.seen = 0;
    }

    fn is_free(&self, now: Instant) -> bool {
        let patience = LOST * 2u32.pow(self.losses);
        self.on_its_way
            .is_none_or(|sent| now - sent.again > patience)
    }

    fn sends(&mut self, number: u64, now: Instant) {
        self.on_its_way = Some(match self.on_its_way {
            Some(sent) => {
                self.losses = (self.losses + 1).min(MOST_LOSSES);
                Sent {
                    last: number,
                    again: now,
                    ..sent
                }
            }
            None => Sent {
                first: number,
                last: number,
                since: now,
                again: now,
            },
        });
    }

    /// The client saw a frame. False when it was not on its way.
    fn sees(&mut self, number: u64, now: Instant) -> bool {
        let Some(sent) = self.on_its_way else {
            return false;
        };
        if !(sent.first..=sent.last).contains(&number) {
            return false;
        }
        self.seen = number;
        self.trip = (self.trip * 3 + (now - sent.since)) / 4;
        // One that was late, and not lost: the next is still to come.
        self.on_its_way = (number < sent.last).then_some(Sent {
            first: number + 1,
            since: sent.again,
            ..sent
        });
        if self.on_its_way.is_none() {
            self.losses = 0;
        }
        true
    }
}

/// When to ask for one more frame. The browser has two on their way, so the last answer may
/// still be waiting for its time.
fn next_answer(last: Option<Instant>, now: Instant) -> Instant {
    last.map_or(now, |last| now.max(last + PACE))
}

/// The frames of one page.
#[derive(Default)]
pub struct Stream {
    cast: Option<Cast>,
    pub level: Level,
    level_since: Option<Instant>,
    /// The best level at which pictures of this page are small enough to be sent.
    best: Level,
    last: Option<Frame>,
    /// The last frame of the browser, which may have been replaced by a sharp picture.
    drawn: Option<Arc<str>>,
    count: u64,
    /// The number of a frame that the browser waits to hear about.
    owed: Option<i64>,
    answered: Option<Instant>,
    moved: Option<Instant>,
    /// The page moved since the last sharp picture.
    needs_still: bool,
}

struct Frame {
    number: u64,
    data: Arc<str>,
    /// In pixels of the page, to find a place in it.
    width: f64,
    height: f64,
}

/// The size of a page that is drawn as large as it is laid out.
fn size_of(metrics: Metrics) -> (f64, f64) {
    (metrics.width.into(), metrics.height.into())
}

impl Stream {
    /// Makes the browser send what is wanted now.
    pub fn cast(&mut self, page: &Page, metrics: Metrics, watched: bool) {
        let wanted = watched.then(|| {
            let scale = metrics.scale * self.level.size();
            let pixels = |size: u32| (f64::from(size) * scale).ceil() as u32;
            Cast {
                quality: self.level.quality(),
                max_width: pixels(metrics.width),
                max_height: pixels(metrics.height),
            }
        });
        if self.cast == wanted {
            return;
        }
        self.cast = wanted;
        self.owed = None;
        match wanted {
            Some(cast) => {
                page.start_cast(cast);
                // A page at rest sends nothing by itself.
                self.needs_still = true;
                self.moved = None;
            }
            None => page.stop_cast(),
        }
    }

    /// Takes in a frame of the browser. It also sends one after each sharp picture: that one
    /// shows nothing new either.
    fn draw(&mut self, data: &str, size: (f64, f64)) -> bool {
        let has_size = |last: &Frame| (last.width, last.height) == size;
        if self.drawn.as_deref() == Some(data) && self.last.as_ref().is_some_and(has_size) {
            return false;
        }
        let is_new = self.take(data, size);
        if is_new {
            self.drawn = self.last.as_ref().map(|last| last.data.clone());
        }
        is_new
    }

    /// Takes a picture in. False for one that shows nothing new.
    fn take(&mut self, data: &str, (width, height): (f64, f64)) -> bool {
        let is_same = self.last.as_ref().is_some_and(|last| {
            (last.width, last.height) == (width, height) && &*last.data == data
        });
        if is_same || data.len() > MAX_FRAME {
            return false;
        }
        self.count += 1;
        self.last = Some(Frame {
            number: self.count,
            data: data.into(),
            width,
            height,
        });
        true
    }

    /// The page, or its size, is another one.
    pub fn forget_best(&mut self) {
        self.best = Level::Full;
    }

    fn still_quality(&self) -> u8 {
        match self.best {
            Level::Full => STILL_QUALITY,
            level => level.quality(),
        }
    }

    /// Takes in the picture of a page at rest. One that is too large is asked for again,
    /// coarser: nothing else would come.
    fn sharpen(&mut self, data: &str, size: (f64, f64)) -> bool {
        let lower = self.best.lower();
        if data.len() > MAX_FRAME && lower != self.best {
            self.best = lower;
            self.needs_still = true;
            return false;
        }
        self.take(data, size)
    }

    fn answer(&mut self, page: &Page) {
        let Some(number) = self.owed.take() else {
            return;
        };
        let now = Instant::now();
        let at = next_answer(self.answered, now);
        self.answered = Some(at);
        let wait = at - now;
        if wait.is_zero() {
            return page.took_frame(number);
        }
        let page = page.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            page.took_frame(number);
        });
    }
}

impl Tab {
    pub fn unwatch(&mut self, client: ClientId) {
        if self.viewers.remove(&client).is_none() {
            return;
        }
        self.used = Instant::now();
        if self.lead == Some(client) {
            self.lead = None;
        }
        if !self.is_watched() {
            self.left = Some(Instant::now());
        }
        self.show();
        // The others need not wait for the one who left.
        if let Some(live) = &mut self.live {
            live.stream.answer(&live.page);
        }
    }

    /// Sends the last frame to every client that is ready for it.
    fn deliver(&mut self, hub: &Hub) {
        let Some(last) = self
            .live
            .as_ref()
            .and_then(|live| live.stream.last.as_ref())
        else {
            return;
        };
        send(hub, &self.info.id, last, &mut self.viewers);
    }

    /// Pictures of this page are too large: the next ones are coarser.
    pub fn coarser(&mut self) {
        let Some(live) = &mut self.live else {
            return;
        };
        live.stream.best = live.stream.level.lower();
        live.stream.level = live.stream.best;
        live.stream.level_since = Some(Instant::now());
        // Starts them anew, which also answers the last one.
        live.stream.cast = None;
        self.show();
    }

    /// A frame came from the browser. `view` is what is visible, in pixels of the page.
    pub fn framed(&mut self, hub: &Hub, number: i64, data: &str, view: Option<(f64, f64)>) {
        let size = view.unwrap_or_else(|| size_of(self.metrics()));
        let Some(live) = &mut self.live else {
            return;
        };
        if data.len() > MAX_FRAME && live.stream.level != Level::Least {
            return self.coarser();
        }
        live.stream.owed = Some(number);
        if !live.stream.draw(data, size) {
            return live.stream.answer(&live.page);
        }
        live.stream.moved = Some(Instant::now());
        live.stream.needs_still = true;
        self.deliver(hub);
    }

    fn sharpened(&mut self, hub: &Hub, data: &str, view: Option<(f64, f64)>) {
        let size = view.unwrap_or_else(|| size_of(self.metrics()));
        let Some(live) = &mut self.live else {
            return;
        };
        if live.stream.sharpen(data, size) {
            self.deliver(hub);
        }
    }

    pub fn seen(&mut self, hub: &Hub, client: ClientId, number: u64) {
        let Some(viewer) = self.viewers.get_mut(&client) else {
            return;
        };
        if !viewer.sees(number, Instant::now()) {
            return;
        }
        self.adapt();
        if let Some(live) = &mut self.live {
            live.stream.answer(&live.page);
        }
        self.deliver(hub);
    }

    /// Follows the fastest of the connections: the others get fewer frames.
    fn adapt(&mut self) {
        const SETTLES_IN: Duration = Duration::from_secs(3);
        let Some(trip) = self.viewers.values().map(|viewer| viewer.trip).min() else {
            return;
        };
        let Some(live) = &mut self.live else {
            return;
        };
        let stream = &mut live.stream;
        let since = *stream.level_since.get_or_insert_with(Instant::now);
        let level = stream.level.after(trip).max(stream.best);
        if level != stream.level && since.elapsed() > SETTLES_IN {
            stream.level = level;
            stream.level_since = Some(Instant::now());
            self.show();
        }
    }

    /// Whether the page came to rest and deserves a sharp picture.
    fn wants_still(&mut self) -> Option<Still> {
        let is_watched = self.is_watched();
        let is_mobile = self.metrics().is_mobile;
        // It cannot be drawn while it waits for an answer.
        let is_blocked = self.info.dialog.is_some();
        let live = self.live.as_mut()?;
        let stream = &mut live.stream;
        let rests = stream.moved.is_none_or(|at| at.elapsed() > SETTLED);
        if !is_watched || is_blocked || !rests || !stream.needs_still {
            return None;
        }
        stream.needs_still = false;
        Some(Still {
            page: live.page.clone(),
            quality: stream.still_quality(),
            is_mobile,
        })
    }

    #[cfg(test)]
    pub fn picture_now(&self) -> Option<(u64, (f64, f64))> {
        let last = self.live.as_ref()?.stream.last.as_ref()?;
        Some((last.number, (last.width, last.height)))
    }

    /// Gives control back when the person who has it went away. That an agent looks at the page
    /// does not bring them back.
    pub fn release_if_left(&mut self) {
        let has_left = self.left.is_some_and(|left| left.elapsed() > LEFT);
        if has_left && !self.is_watched() {
            self.info.held = false;
        }
    }

    /// What time brings: marks that end, and pages nobody looks at.
    fn age(&mut self) {
        if self.acts_until.is_some_and(|until| until < Instant::now()) {
            self.end_act();
        }
        let is_watched = self.is_watched();
        if is_watched {
            self.used = Instant::now();
        }
        self.release_if_left();
        let unused = self.used.elapsed();
        if let Some(live) = &mut self.live
            && live.is_painted
            && unused > UNWATCHED
            && !self.info.agent_acts
        {
            live.is_painted = false;
            live.page.paint(false);
        }
    }
}

/// What to take a sharp picture of.
struct Still {
    page: Page,
    quality: u8,
    is_mobile: bool,
}

impl Still {
    async fn take(self) -> Option<(String, Option<(f64, f64)>)> {
        // One that is busy will move again.
        let picture = self.page.picture(Some(self.quality), None).await.ok()?;
        // Only a page as on a phone is drawn smaller than it is. Asked for afterwards: before,
        // it may not be laid out yet.
        let view = match self.is_mobile {
            true => self.page.view().await.ok(),
            false => None,
        };
        Some((picture, view))
    }
}

fn send(hub: &Hub, tab: &BrowserTabId, frame: &Frame, viewers: &mut HashMap<ClientId, Viewer>) {
    let now = Instant::now();
    for (client, viewer) in viewers {
        if viewer.seen >= frame.number
            || !viewer.is_free(now)
            || !hub.is_ready(*client, MAX_WAITING)
        {
            continue;
        }
        viewer.sends(frame.number, now);
        hub.send(
            *client,
            ServerFrame::Browser {
                tab_id: tab.clone(),
                frame: BrowserFrame {
                    number: frame.number,
                    data: frame.data.as_ref().to_owned(),
                    width: frame.width,
                    height: frame.height,
                },
            },
        );
    }
}

impl Browser {
    /// Starts to send pictures to a client, or takes the new size of its panel.
    pub async fn watch(
        &self,
        app: &Shared,
        client: ClientId,
        id: &BrowserTabId,
        viewer: Viewer,
    ) -> Result<(), RpcError> {
        let has_crashed = {
            let mut state = self.state();
            let tab = state.tabs.get_mut(id).ok_or_else(super::tab_not_found)?;
            // Checked under the lock `detach_all` takes, so no viewer outlives its client.
            if app.hub.waiting(client).is_none() {
                return Err(super::conflict("The connection was closed."));
            }
            match tab.viewers.get_mut(&client) {
                Some(known) => {
                    (known.width, known.height) = (viewer.width, viewer.height);
                    known.scale = viewer.scale;
                }
                None => {
                    tab.viewers.insert(client, viewer);
                }
            }
            tab.lead = Some(client);
            tab.left = None;
            tab.show();
            tab.info.state == BrowserState::Crashed
        };
        // It would crash again, and again. The person decides.
        if !has_crashed {
            self.page(app, id).await?;
            self.change(app, id, Tab::show);
        }
        Ok(())
    }

    pub fn unwatch(&self, client: ClientId, id: &BrowserTabId) {
        if let Some(tab) = self.state().tabs.get_mut(id) {
            tab.unwatch(client);
        }
    }

    pub fn seen(&self, app: &Shared, client: ClientId, id: &BrowserTabId, number: u64) {
        if let Some(tab) = self.state().tabs.get_mut(id) {
            tab.seen(&app.hub, client, number);
        }
    }

    /// How long to wait before the next look at the tabs.
    pub(super) fn pace(&self) -> Duration {
        let state = self.state();
        let is_busy = |tab: &Tab| tab.is_watched() || tab.info.agent_acts;
        match state.tabs.values().any(is_busy) {
            true => TICK,
            false => REST.min(self.idle),
        }
    }

    /// Does what is due. True when nobody has used the browser for long enough.
    pub(super) fn tick(&self, app: &Shared) -> bool {
        let mut state = self.state();
        for (id, tab) in &mut state.tabs {
            tab.age();
            tab.deliver(&app.hub);
            if let Some(still) = tab.wants_still() {
                let (app, id) = (app.clone(), id.clone());
                tokio::spawn(async move {
                    if let Some((data, view)) = still.take().await
                        && let Some(tab) = app.browser.state().tabs.get_mut(&id)
                    {
                        tab.sharpened(&app.hub, &data, view);
                    }
                });
            }
            tab.publish(&app.hub);
        }
        let is_watched = state.tabs.values().any(Tab::is_watched);
        if is_watched {
            state.used = Some(Instant::now());
        }
        state.engine.is_some() && state.is_idle(self.idle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_connection_loses_quality_step_by_step_and_gets_it_back() {
        let (slow, fair, fast) = (
            Duration::from_millis(251),
            Duration::from_millis(150),
            Duration::from_millis(79),
        );
        assert_eq!(Level::Full.after(slow), Level::Less);
        assert_eq!(Level::Less.after(slow), Level::Least);
        assert_eq!(Level::Least.after(slow), Level::Least);
        assert_eq!(Level::Least.after(fast), Level::Less);
        assert_eq!(Level::Full.after(fast), Level::Full);
        for level in [Level::Full, Level::Less, Level::Least] {
            assert_eq!(level.after(fair), level);
        }
    }

    #[test]
    fn a_sharp_picture_that_is_too_large_is_asked_for_again_coarser() {
        let size = (800.0, 600.0);
        let mut stream = Stream::default();
        let too_large = "x".repeat(MAX_FRAME + 1);
        let mut asked = vec![stream.still_quality()];
        for _ in 0..2 {
            assert!(!stream.sharpen(&too_large, size));
            assert!(std::mem::take(&mut stream.needs_still));
            asked.push(stream.still_quality());
        }
        assert_eq!(asked, [85, 55, 35]);
        assert!(!stream.sharpen(&too_large, size));
        assert!(!stream.needs_still, "it does not ask for ever");
        assert!(stream.sharpen(&too_large[1..], size));
        assert!(!stream.sharpen(&too_large[1..], size), "nothing new");
    }

    #[test]
    fn a_picture_of_another_size_is_another_picture() {
        let mut stream = Stream::default();
        assert!(stream.take("x", (980.0, 2121.0)));
        assert!(!stream.take("x", (980.0, 2121.0)));
        assert!(stream.take("x", (390.0, 844.0)));
    }

    #[test]
    fn a_frame_from_before_the_sharp_picture_is_nothing_new() {
        let mut stream = Stream::default();
        let size = (800.0, 600.0);
        assert!(stream.draw("rough", size));
        assert!(stream.sharpen("sharp", size));
        assert!(!stream.draw("rough", size));
        assert!(stream.draw("rough", (400.0, 600.0)));
        assert!(stream.draw("other", size));
        assert!(stream.draw("rough", size));
    }

    #[test]
    fn a_frame_that_is_late_is_not_sent_again_and_again() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut viewer = Viewer::new(800, 600, 1.0);
        assert!(viewer.is_free(start));
        viewer.sends(1, start);
        assert!(!viewer.is_free(at(8)));
        assert!(viewer.is_free(at(9)));
        viewer.sends(1, at(9));
        assert!(!viewer.is_free(at(9 + 16)), "it waits longer than before");
        assert!(viewer.is_free(at(9 + 17)));
        viewer.sends(3, at(26));
        assert!(!viewer.sees(4, at(27)), "never sent");
        assert!(viewer.sees(1, at(28)));
        assert_eq!(viewer.trip, Duration::from_secs(7), "since the first time");
        assert!(!viewer.is_free(at(29)), "the last is still on its way");
        assert!(viewer.sees(3, at(30)));
        assert_eq!((viewer.seen, viewer.losses), (3, 0));
        assert!(viewer.is_free(at(30)));
        assert!(!viewer.sees(3, at(31)));
    }

    #[test]
    fn answers_keep_their_distance() {
        let now = Instant::now();
        assert_eq!(next_answer(None, now), now);
        let second = next_answer(Some(now), now);
        assert_eq!(second, now + PACE);
        assert_eq!(next_answer(Some(second), now), now + PACE * 2);
        assert_eq!(next_answer(Some(now), now + PACE * 3), now + PACE * 3);
    }

    #[test]
    fn sizes_from_a_client_are_kept_in_bounds() {
        let viewer = Viewer::new(0, 1_000_000, f64::NAN);
        assert_eq!(
            (viewer.width, viewer.height, viewer.scale),
            (160, 2160, 1.0)
        );
        assert_eq!(Viewer::new(800, 600, 9.0).scale, 2.0);
    }
}
