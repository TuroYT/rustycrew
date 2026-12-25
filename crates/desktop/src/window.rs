//! The size, place and zoom the window had last time.

use crate::{
    folder::Folder,
    message::{Choice, Zoom, colour},
};
#[cfg(target_os = "linux")]
use gtk::prelude::GtkWindowExt;
use serde::{Deserialize, Serialize};
#[cfg(target_os = "linux")]
use tao::platform::unix::WindowExtUnix;
use tao::{
    dpi::LogicalPosition,
    window::{Theme, Window},
};

const FILE: &str = "window.json";
pub const MIN_SIZE: (f64, f64) = (400.0, 360.0);
const DEFAULT_SIZE: (f64, f64) = (1100.0, 780.0);
/// The steps of a browser.
const ZOOMS: [f64; 15] = [
    0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0,
];
/// How much of the title bar must be on a screen to move the window back from there.
const GRIP: (f64, f64) = (100.0, 30.0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remembered {
    pub size: (f64, f64),
    /// Unknown on desktops that do not tell, like Wayland ones.
    pub position: Option<(f64, f64)>,
    pub maximized: bool,
    pub zoom: f64,
    pub theme: Choice,
    pub background: Option<(u8, u8, u8)>,
}

impl Default for Remembered {
    fn default() -> Self {
        Self {
            size: DEFAULT_SIZE,
            position: None,
            maximized: false,
            zoom: 1.0,
            theme: Choice::System,
            background: None,
        }
    }
}

/// A screen, in the same units as the window.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub position: (f64, f64),
    pub size: (f64, f64),
}

impl Remembered {
    pub fn read(folder: &Folder) -> Self {
        folder.read::<Self>(FILE).unwrap_or_default().checked()
    }

    /// The file may have been edited, or come from another version.
    fn checked(mut self) -> Self {
        let fits = |length: f64, least: f64| (least..=20_000.0).contains(&length);
        if !fits(self.size.0, MIN_SIZE.0) || !fits(self.size.1, MIN_SIZE.1) {
            self.size = DEFAULT_SIZE;
        }
        if !ZOOMS.contains(&self.zoom) {
            self.zoom = 1.0;
        }
        self
    }

    pub fn write(&self, folder: &Folder) {
        if let Err(error) = folder.write(FILE, self) {
            tracing::warn!("could not keep the size of the window: {error}");
        }
    }

    /// Where to open, unless the screen it was on is gone.
    pub fn place(&self, screens: &[Screen]) -> Option<(f64, f64)> {
        let (x, y) = self.position?;
        let reachable = |screen: &Screen| {
            let overlap =
                (x + self.size.0).min(screen.position.0 + screen.size.0) - x.max(screen.position.0);
            let below = screen.position.1 + screen.size.1 - y;
            overlap >= GRIP.0 && y >= screen.position.1 && below >= GRIP.1
        };
        screens.iter().any(reachable).then_some((x, y))
    }

    /// Follows a window that was moved or resized. A maximized one keeps the size it goes
    /// back to.
    pub fn follow(&mut self, window: &Window) {
        if window.is_minimized() || window.fullscreen().is_some() {
            return;
        }
        self.maximized = window.is_maximized();
        if self.maximized {
            return;
        }
        let size = size_of(window);
        if size.0 >= MIN_SIZE.0 && size.1 >= MIN_SIZE.1 {
            self.size = size;
        }
        if knows_places()
            && let Ok(position) = window.outer_position()
        {
            let position: LogicalPosition<f64> = position.to_logical(window.scale_factor());
            self.position = Some((position.x, position.y));
        }
    }

    pub fn zoom(&mut self, to: Zoom) -> f64 {
        self.zoom = match to {
            Zoom::Reset => Some(1.0),
            Zoom::In => ZOOMS.into_iter().find(|zoom| *zoom > self.zoom),
            Zoom::Out => ZOOMS.into_iter().rev().find(|zoom| *zoom < self.zoom),
        }
        .unwrap_or(self.zoom);
        self.zoom
    }

    pub fn look(&mut self, choice: Choice, background: &str) {
        self.theme = choice;
        self.background = colour(background);
    }

    /// `None` follows the system.
    pub fn theme(&self) -> Option<Theme> {
        match self.theme {
            Choice::System => None,
            Choice::Light => Some(Theme::Light),
            Choice::Dark => Some(Theme::Dark),
        }
    }
}

/// Wayland tells no program where its window is.
fn knows_places() -> bool {
    cfg!(target_os = "macos")
        || std::env::var_os("GDK_BACKEND").is_some_and(|backend| backend == "x11")
        || std::env::var_os("WAYLAND_DISPLAY").is_none_or(|display| display.is_empty())
}

/// The size that opens the same window again. On Wayland the inner size has the title bar and
/// the shadow in it, and the window would grow at each start.
#[cfg(target_os = "linux")]
fn size_of(window: &Window) -> (f64, f64) {
    let (width, height) = window.gtk_window().size();
    (width.into(), height.into())
}

#[cfg(not(target_os = "linux"))]
fn size_of(window: &Window) -> (f64, f64) {
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    (size.width, size.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREENS: [Screen; 2] = [
        Screen {
            position: (0.0, 0.0),
            size: (1920.0, 1080.0),
        },
        Screen {
            position: (1920.0, 200.0),
            size: (1280.0, 720.0),
        },
    ];

    fn at(x: f64, y: f64) -> Remembered {
        Remembered {
            position: Some((x, y)),
            ..Remembered::default()
        }
    }

    #[test]
    fn a_window_opens_where_it_can_be_moved() {
        assert_eq!(Remembered::default().place(&SCREENS), None);
        for (x, y, reachable) in [
            (0.0, 0.0, true),
            (-1000.0, 10.0, true),
            (-1001.0, 10.0, false),
            (1820.0, 0.0, true),
            (1821.0, 0.0, false),
            (1950.0, 200.0, true),
            (3100.0, 200.0, true),
            (3101.0, 200.0, false),
            (10.0, 1050.0, true),
            (10.0, 1051.0, false),
            (10.0, -1.0, false),
        ] {
            let place = at(x, y).place(&SCREENS);
            assert_eq!(place.is_some(), reachable, "{x} {y}");
        }
        assert_eq!(at(0.0, 0.0).place(&[]), None);
    }

    #[test]
    fn a_strange_file_falls_back() {
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::create(home.path()).unwrap();
        assert_eq!(Remembered::read(&folder), Remembered::default());
        let kept = Remembered {
            size: (400.0, 360.0),
            zoom: 1.25,
            ..Remembered::default()
        };
        kept.write(&folder);
        assert_eq!(Remembered::read(&folder), kept);
        let strange = Remembered {
            size: (399.0, 1e9),
            zoom: 0.0,
            ..Remembered::default()
        };
        strange.write(&folder);
        assert_eq!(Remembered::read(&folder), Remembered::default());
    }

    #[test]
    fn zooming_stops_at_both_ends() {
        let mut window = Remembered::default();
        assert_eq!(window.zoom(Zoom::In), 1.1);
        assert_eq!(window.zoom(Zoom::Reset), 1.0);
        for _ in 0..20 {
            window.zoom(Zoom::Out);
        }
        assert_eq!(window.zoom, 0.33);
        for _ in 0..20 {
            window.zoom(Zoom::In);
        }
        assert_eq!(window.zoom, 4.0);
    }
}
