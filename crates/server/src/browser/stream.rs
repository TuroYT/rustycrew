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
/// Far below what a connection carries in one message.
const MAX_FRAME: usize = 4 * 1024 * 1024;
const STILL_QUALITY: u8 = 85;
/// Without anybody, a page is drawn no longer than this.
const UNWATCHED: Duration = Duration::from_secs(10);
/// A person who took control and left gives it back.
const LEFT: Duration = Duration::from_secs(60);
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
    on_its_way: Option<(u64, Instant)>,
    seen: u64,
    /// How long frames take, smoothed.
    trip: Duration,
}

impl Viewer {
    pub fn new(width: u32, height: u32, scale: f64) -> Self {
        let scale = if scale.is_finite() { scale } else { 1.0 };
        Self {
            width: width.clamp(*WIDTH.start(), *WIDTH.end()),
            height: height.clamp(*HEIGHT.start(), *HEIGHT.end()),
            scale: scale.clamp(1.0, 2.0),
            on_its_way: None,
            seen: 0,
            trip: Duration::ZERO,
        }
    }

    pub fn forget(&mut self) {
        self.on_its_way = None;
        self.seen = 0;
    }

    fn is_free(&self) -> bool {
        self.on_its_way
            .is_none_or(|(_, since)| since.elapsed() > LOST)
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
    width: f64,
    height: f64,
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

    /// Takes a frame in. False for one that shows nothing new.
    fn take(&mut self, data: &str, metrics: Metrics) -> bool {
        let is_same = self.last.as_ref().is_some_and(|last| &*last.data == data);
        if is_same || data.len() > MAX_FRAME {
            return false;
        }
        self.count += 1;
        self.last = Some(Frame {
            number: self.count,
            data: data.into(),
            width: metrics.width.into(),
            height: metrics.height.into(),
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
    fn sharpen(&mut self, data: &str, metrics: Metrics) -> bool {
        let lower = self.best.lower();
        if data.len() > MAX_FRAME && lower != self.best {
            self.best = lower;
            self.needs_still = true;
            return false;
        }
        self.take(data, metrics)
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

    /// A frame came from the browser.
    pub fn framed(&mut self, hub: &Hub, number: i64, data: &str) {
        let metrics = self.metrics();
        let Some(live) = &mut self.live else {
            return;
        };
        let is_too_large = data.len() > MAX_FRAME;
        if is_too_large && live.stream.level != Level::Least {
            live.stream.best = live.stream.level.lower();
            live.stream.level = live.stream.best;
            live.stream.level_since = Some(Instant::now());
            // Starts it anew, which also answers this one.
            return self.show();
        }
        live.stream.owed = Some(number);
        if !live.stream.take(data, metrics) {
            return live.stream.answer(&live.page);
        }
        live.stream.moved = Some(Instant::now());
        live.stream.needs_still = true;
        self.deliver(hub);
    }

    fn sharpened(&mut self, hub: &Hub, data: &str) {
        let metrics = self.metrics();
        let Some(live) = &mut self.live else {
            return;
        };
        if live.stream.sharpen(data, metrics) {
            self.deliver(hub);
        }
    }

    pub fn seen(&mut self, hub: &Hub, client: ClientId, number: u64) {
        let Some(viewer) = self.viewers.get_mut(&client) else {
            return;
        };
        let Some((_, since)) = viewer.on_its_way.take_if(|(sent, _)| *sent == number) else {
            return;
        };
        viewer.seen = number;
        viewer.trip = (viewer.trip * 3 + since.elapsed()) / 4;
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
    fn wants_still(&mut self) -> Option<(Page, u8)> {
        let is_watched = self.is_watched();
        // It cannot be drawn while it waits for an answer.
        let is_blocked = self.info.dialog.is_some();
        let live = self.live.as_mut()?;
        let stream = &mut live.stream;
        let rests = stream.moved.is_none_or(|at| at.elapsed() > SETTLED);
        if !is_watched || is_blocked || !rests || !stream.needs_still {
            return None;
        }
        stream.needs_still = false;
        Some((live.page.clone(), stream.still_quality()))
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
        let unused = self.used.elapsed();
        if self.info.held && unused > LEFT {
            self.info.held = false;
        }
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

fn send(hub: &Hub, tab: &BrowserTabId, frame: &Frame, viewers: &mut HashMap<ClientId, Viewer>) {
    for (client, viewer) in viewers {
        let has_room = hub.is_congested(*client) == Some(false);
        if viewer.seen >= frame.number || !viewer.is_free() || !has_room {
            continue;
        }
        viewer.on_its_way = Some((frame.number, Instant::now()));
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
            if let Some((page, quality)) = tab.wants_still() {
                let (app, id) = (app.clone(), id.clone());
                tokio::spawn(async move {
                    // One that is busy will move again.
                    if let Ok(data) = page.picture(Some(quality), None).await
                        && let Some(tab) = app.browser.state().tabs.get_mut(&id)
                    {
                        tab.sharpened(&app.hub, &data);
                    }
                });
            }
            tab.publish(&app.hub);
        }
        let is_watched = state.tabs.values().any(Tab::is_watched);
        if is_watched {
            state.used = Some(Instant::now());
        }
        let unused = state.used.map_or(Duration::MAX, |used| used.elapsed());
        state.stopping != state.starts && unused >= self.idle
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
        let metrics = Metrics {
            width: 800,
            height: 600,
            scale: 1.0,
            is_mobile: false,
        };
        let mut stream = Stream::default();
        let too_large = "x".repeat(MAX_FRAME + 1);
        let mut asked = vec![stream.still_quality()];
        for _ in 0..2 {
            assert!(!stream.sharpen(&too_large, metrics));
            assert!(std::mem::take(&mut stream.needs_still));
            asked.push(stream.still_quality());
        }
        assert_eq!(asked, [85, 55, 35]);
        assert!(!stream.sharpen(&too_large, metrics));
        assert!(!stream.needs_still, "it does not ask for ever");
        assert!(stream.sharpen(&too_large[1..], metrics));
        assert!(!stream.sharpen(&too_large[1..], metrics), "nothing new");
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
