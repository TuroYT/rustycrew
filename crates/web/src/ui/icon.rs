//! The icon set: 16 px, one 1.5 px stroke, round ends, drawn for this app.

use leptos::prelude::*;

macro_rules! icons {
    ($($name:ident = $path:literal;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($name),+ }

        impl Icon {
            pub const ALL: &[Self] = &[$(Self::$name),+];
            fn path(self) -> &'static str {
                match self { $(Self::$name => $path),+ }
            }
        }
    };
}

icons! {
    Plus = "M8 3v10M3 8h10";
    Close = "M4 4l8 8M12 4l-8 8";
    Check = "M3 8.5l3.2 3.2L13 4.8";
    ChevronRight = "M6 3.5L10.5 8 6 12.5";
    ChevronDown = "M3.5 6L8 10.5 12.5 6";
    ArrowLeft = "M13 8H3M7 4L3 8l4 4";
    ArrowUp = "M8 13V3M4 7l4-4 4 4";
    ArrowDown = "M8 3v10M4 9l4 4 4-4";
    More = "M3.2 8h.01M8 8h.01M12.8 8h.01";
    Search = "M7 12A5 5 0 1 0 7 2a5 5 0 0 0 0 10zM10.6 10.6L14 14";
    Settings = "M2 4.5h6M12 4.5h2M10 6.3a1.8 1.8 0 1 0 0-3.6 1.8 1.8 0 0 0 0 3.6zM2 11.5h2M8 11.5h6M6 13.3a1.8 1.8 0 1 0 0-3.6 1.8 1.8 0 0 0 0 3.6z";
    Folder = "M2 12.5v-9h4l1.5 2H14v7z";
    File = "M4 14V2h5l3 3v9zM9 2v3h3";
    Branch = "M4.5 5.5v5M4.5 5.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM4.5 13.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM11.5 7a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM11.5 7c0 2.5-4 1.8-6.4 3.6";
    Commit = "M8 10.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM1.5 8h4M10.5 8h4";
    PullRequest = "M4 5.5v5M4 5.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM4 13.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM12 13.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM12 10.5V6a2 2 0 0 0-2-2H7.5M9 2.2L7.2 4 9 5.8";
    Diff = "M8 2v7M4.5 5.5h7M4.5 13h7";
    Terminal = "M2 3h12v10H2zM4.8 6l2 2-2 2M8.5 10.2H11";
    Pin = "M5.5 2h5M6.2 2v4L4 9h8L9.8 6V2M8 9v5";
    Archive = "M2 3h12v3H2zM3 6v7h10V6M6.5 9h3";
    Trash = "M2.5 4h11M6 4V2h4v2M4 4l.6 10h6.8L12 4M6.8 6.8v4.4M9.2 6.8v4.4";
    Pencil = "M3 13l.6-2.8L11 2.8l2.2 2.2-7.4 7.4zM9.4 4.4l2.2 2.2";
    Copy = "M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3";
    Play = "M4.5 2.8v10.4L13 8z";
    Stop = "M4 4h8v8H4z";
    Pause = "M5.5 3v10M10.5 3v10";
    Clock = "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 4.8V8l2.3 1.6";
    Chart = "M2.5 13.5h11M4.5 13.5V9M8 13.5V3.5M11.5 13.5V6.5";
    Sidebar = "M2 3h12v10H2zM6 3v10";
    Panel = "M2 3h12v10H2zM10 3v10";
    Drawer = "M2 3h12v10H2zM2 9h12";
    Attach = "M12.8 7.4l-5 5a3 3 0 0 1-4.3-4.3l5.4-5.4a2 2 0 0 1 2.9 2.9l-5.3 5.3a1 1 0 0 1-1.5-1.5l4.6-4.6";
    Image = "M2 3h12v10H2zM2 11l3.5-3.5 3 3 2-2L14 12M10.8 6h.01";
    At = "M8 10.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM10.5 5.5v3.4c0 2 3 2 3-1A5.6 5.6 0 1 0 11 12.6";
    Refresh = "M13.2 7A5.4 5.4 0 0 0 3.6 4.9L2.5 6.2M2.5 2.8v3.4h3.4M2.8 9a5.4 5.4 0 0 0 9.6 2.1l1.1-1.3M13.5 13.2V9.8h-3.4";
    External = "M6.5 3H3v10h10V9.5M9.5 2.5h4v4M13.3 2.7L7.5 8.5";
    Link = "M6.8 9.2a2.4 2.4 0 0 0 3.4 0l2.3-2.3a2.4 2.4 0 0 0-3.4-3.4L8 4.6M9.2 6.8a2.4 2.4 0 0 0-3.4 0L3.5 9.1a2.4 2.4 0 0 0 3.4 3.4L8 11.4";
    Keyboard = "M1.5 4h13v8.5h-13zM4 6.6h.01M6.7 6.6h.01M9.3 6.6h.01M12 6.6h.01M4.8 10h6.4";
    Device = "M4.5 1.8h7v12.4h-7zM7.2 12h1.6";
    Eye = "M1.5 8S4 3.5 8 3.5 14.5 8 14.5 8 12 12.5 8 12.5 1.5 8 1.5 8zM8 9.8a1.8 1.8 0 1 0 0-3.6 1.8 1.8 0 0 0 0 3.6z";
    Undo = "M3 6h6.5a3.8 3.8 0 0 1 0 7.5H6M6 3L3 6l3 3";
    Fork = "M4 5.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM12 5.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM8 13.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM4 5.5C4 8 8 8 8 10.5M12 5.5C12 8 8 8 8 10.5";
    Shield = "M8 1.8l5 1.8v4c0 3.2-2.1 5.4-5 6.6-2.9-1.2-5-3.4-5-6.6v-4z";
    Globe = "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM2 8h12M8 2c3.6 3.6 3.6 8.4 0 12M8 2C4.4 5.6 4.4 10.4 8 14";
    Agent = "M3 6h10v7H3zM8 6V3M8 3h.01M6 9v1M10 9v1M1.5 8.5v2M14.5 8.5v2";
    Steps = "M2.5 4l1 1 1.8-2M2.5 8.5l1 1 1.8-2M2.5 13l1 1 1.8-2M8 4h5.5M8 8.5h5.5M8 13h5.5";
    Info = "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 7.4V11M8 5h.01";
    Warning = "M8 2.2L14.5 13.5h-13zM8 6.5v3.2M8 11.6h.01";
    Download = "M8 2v8M4.5 6.8L8 10.3l3.5-3.5M2.5 13.5h11";
    Upload = "M8 10.3V2.2M4.5 5.5L8 2l3.5 3.5M2.5 13.5h11";
    Filter = "M2 4h12M4.5 8h7M6.8 12h2.4";
    Sun = "M8 10.8a2.8 2.8 0 1 0 0-5.6 2.8 2.8 0 0 0 0 5.6zM8 1.5v1M8 13.5v1M1.5 8h1M13.5 8h1M3.4 3.4l.7.7M11.9 11.9l.7.7M3.4 12.6l.7-.7M11.9 4.1l.7-.7";
    Moon = "M13.5 9.8A6 6 0 0 1 6.2 2.5a6 6 0 1 0 7.3 7.3z";
    Screen = "M2 3h12v8H2zM5.5 13.8h5M8 11v2.8";
    Comment = "M2 3h12v8.5H7.5L4.5 14v-2.5H2z";
    Lock = "M3.5 7h9v6.5h-9zM5.5 7V5a2.5 2.5 0 0 1 5 0v2";
    Speed = "M2.6 12a6.5 6.5 0 1 1 10.8 0M8 9.5L10.8 6";
    Unplug = "M5.2 6.2l4.6 4.6-1.2 1.2a3.2 3.2 0 0 1-4.6-4.6zM4 12l-2 2M10.8 9.8L6.2 5.2 7.4 4A3.2 3.2 0 0 1 12 8.6zM12 4l2-2";
}

/// An icon in the colour of the text around it. Hidden from screen readers: the
/// control that holds it carries the name.
#[component]
pub fn Glyph(#[prop(into)] icon: Signal<Icon>) -> impl IntoView {
    view! {
        <svg class="icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
            <path d=move || icon.get().path()/>
        </svg>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_drawn_once_and_starts_with_a_move() {
        let mut paths: Vec<&str> = Icon::ALL.iter().map(|icon| icon.path()).collect();
        assert!(paths.iter().all(|path| path.starts_with('M')));
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), Icon::ALL.len());
    }
}
