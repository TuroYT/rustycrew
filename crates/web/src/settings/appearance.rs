//! Settings: appearance, and how code and changes are shown. All of it is kept on this
//! device.

use super::controls::{Block, ChoiceRow, Pref, SliderRow, SwitchRow, TextRow, choices};
use super::index;
use super::swatches::{self, Swatch};
use crate::app::use_app;
use crate::prefs::{
    ChatWidth, DiffColors, DiffLayout, EffortDisplay, Motion, Palette, PrefsData, Theme,
};
use crate::ui::{Button, Glyph, Icon, Kind, Size, unique};
use leptos::prelude::*;
use rustycrew_i18n::t;

fn set_terminal_size(prefs: &mut PrefsData, size: u16) {
    prefs.terminal_font_size = u8::try_from(size).unwrap_or(u8::MAX);
}

fn terminal_size() -> Pref<u16> {
    Pref::new(|p| u16::from(p.terminal_font_size), set_terminal_size)
}

#[component]
pub fn Appearance() -> impl IntoView {
    view! {
        <ColorScheme/>
        <Themes/>
        <Block title={t!("Interface", "Interface")}>
            <SliderRow
                entry=&index::CONTRAST binding=Pref::new(|p| p.contrast, |p, v| p.contrast = v)
                min=50 max=200 step=5 unit="%"
            />
            <SwitchRow entry=&index::SHARED_PANEL binding=Pref::new(|p| p.shared_panel_width, |p, v| p.shared_panel_width = v)/>
            <ChoiceRow
                entry=&index::CHAT_WIDTH binding=Pref::new(|p| p.chat_width, |p, v| p.chat_width = v)
                options=choices(ChatWidth::ALL, ChatWidth::label)
            />
            <ChoiceRow
                entry=&index::EFFORT_DISPLAY binding=Pref::new(|p| p.effort_display, |p, v| p.effort_display = v)
                options=choices(EffortDisplay::ALL, EffortDisplay::label)
            />
            <ChoiceRow
                entry=&index::MOTION binding=Pref::new(|p| p.motion, |p, v| p.motion = v)
                options=choices(Motion::ALL, Motion::label)
            />
            <SwitchRow entry=&index::COMPOSER_CONTEXT binding=Pref::new(|p| p.composer_context, |p, v| p.composer_context = v)/>
        </Block>
        <Block title={t!("Typography", "Typographie")}>
            <SliderRow
                entry=&index::INTERFACE_SIZE binding=Pref::new(|p| p.interface_size, |p, v| p.interface_size = v)
                min=12 max=20 step=1 unit=" px"
            />
            <SliderRow
                entry=&index::PROMPT_SIZE binding=Pref::new(|p| p.prompt_size, |p, v| p.prompt_size = v)
                min=12 max=20 step=1 unit=" px"
            />
            <SliderRow
                entry=&index::CODE_SIZE binding=Pref::new(|p| p.code_size, |p, v| p.code_size = v)
                min=10 max=18 step=1 unit=" px"
            />
            <SliderRow entry=&index::TERMINAL_SIZE binding=terminal_size() min=10 max=20 step=1 unit=" px"/>
            <TextRow
                words=&index::INTERFACE_FONT placeholder="Atkinson Hyperlegible Next"
                binding=Pref::new(|p| p.interface_font.clone(), |p, v| p.interface_font = v)
            />
            <TextRow
                words=&index::PROMPT_FONT
                binding=Pref::new(|p| p.prompt_font.clone(), |p, v| p.prompt_font = v)
            />
            <TextRow
                words=&index::CODE_FONT placeholder="Atkinson Hyperlegible Mono" mono=true
                binding=Pref::new(|p| p.code_font.clone(), |p, v| p.code_font = v)
            />
            <TextRow
                words=&index::TERMINAL_FONT mono=true
                binding=Pref::new(|p| p.terminal_font.clone(), |p, v| p.terminal_font = v)
            />
            <SwitchRow entry=&index::FONT_SMOOTHING binding=Pref::new(|p| p.font_smoothing, |p, v| p.font_smoothing = v)/>
            <SwitchRow entry=&index::WRAP_CODE binding=Pref::new(|p| p.wrap_code, |p, v| p.wrap_code = v)/>
        </Block>
    }
}

/// A button that puts the values of a block back, shown only when they differ.
#[component]
fn ResetBlock(
    #[prop(into)] changed: Signal<bool>,
    label: &'static str,
    #[prop(into)] on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <Show when=move || changed.get()>
            <Button kind=Kind::Ghost size=Size::Xs attr:aria-label=label on:click=move |_| on_click.run(())>
                <Glyph icon=Icon::Undo2/>
                {t!("Reset", "Réinitialiser")}
            </Button>
        </Show>
    }
}

/// The wireframe of the app in the colours of one palette.
#[component]
fn Wire(swatch: Swatch) -> impl IntoView {
    view! {
        <div class="wire" style=swatch.style() aria-hidden="true">
            <div class="wire-side"><i></i><i class="wire-open"></i><i></i><i></i></div>
            <div class="wire-main">
                <i class="wire-said"></i>
                <i class="wire-bar"></i>
                <i class="wire-bar wire-bar-short"></i>
                <div class="wire-composer"><i></i><b></b></div>
            </div>
        </div>
    }
}

/// System, light or dark, as three pictures.
#[component]
fn ColorScheme() -> impl IntoView {
    let app = use_app();
    let name = format!("mode-{}", unique());
    let theme = app.prefs.memo(|p| p.theme);
    let light = app.prefs.memo(|p| swatches::of(p.palette_light, false));
    let dark = app.prefs.memo(|p| swatches::of(p.palette_dark, true));
    let changed = Signal::derive(move || theme.get() != Theme::default());
    let tile = move |mode: Theme, aria: &'static str| {
        let name = name.clone();
        view! {
            <label class="scheme">
                <input
                    type="radio" name=name class="unseen" aria-label=aria
                    prop:checked=move || theme.get() == mode
                    on:change=move |_| app.prefs.update(|p| p.theme = mode)
                />
                <div class="scheme-art">
                    {match mode {
                        Theme::Light => view! { {move || view! { <Wire swatch=light.get()/> }} }.into_any(),
                        Theme::Dark => view! { {move || view! { <Wire swatch=dark.get()/> }} }.into_any(),
                        Theme::System => view! {
                            {move || view! { <Wire swatch=light.get()/> }}
                            <div class="wire-half">{move || view! { <Wire swatch=dark.get()/> }}</div>
                        }
                        .into_any(),
                    }}
                </div>
                <span>{mode.label()}</span>
            </label>
        }
    };
    view! {
        <section class="sblock" id=index::MODE.id>
            <header class="sblock-head">
                <h2>{index::MODE.title.get()}</h2>
                <ResetBlock
                    changed label={t!("Reset the color scheme to follow the system", "Revenir au mode de couleur du système")}
                    on_click=move |()| app.prefs.update(|p| p.theme = Theme::default())
                />
            </header>
            <div class="tiles" role="radiogroup" aria-label={t!("Appearance mode", "Mode d’apparence")}>
                {tile(Theme::System, t!("Follow the system appearance", "Suivre l’apparence du système"))}
                {tile(Theme::Light, t!("Use light mode", "Utiliser le mode clair"))}
                {tile(Theme::Dark, t!("Use dark mode", "Utiliser le mode sombre"))}
            </div>
        </section>
    }
}

/// The palettes, each with a small picture for light mode and one for dark mode.
#[component]
fn Themes() -> impl IntoView {
    let app = use_app();
    let light = app.prefs.memo(|p| p.palette_light);
    let dark = app.prefs.memo(|p| p.palette_dark);
    let default = PrefsData::default();
    let changed = Signal::derive(move || {
        light.get() != default.palette_light || dark.get() != default.palette_dark
    });
    let card = move |palette: Palette| {
        let shade = move |is_dark: bool| {
            let chosen = move || if is_dark { dark.get() } else { light.get() } == palette;
            let mode = if is_dark { "dark" } else { "light" };
            let look = swatches::of(palette, is_dark);
            view! {
                <button
                    type="button" class="shade" class:chosen=chosen
                    style=look.style()
                    aria-pressed=move || chosen().to_string()
                    aria-label={t!(format!("Use {} in {mode} mode", palette.label()), format!("Utiliser {} en mode {mode}", palette.label()))}
                    data-tip={t!(format!("{} in {mode} mode", palette.label()), format!("{} en mode {mode}", palette.label()))}
                    on:click=move |_| app.prefs.update(|p| {
                        if is_dark {
                            p.palette_dark = palette;
                        } else {
                            p.palette_light = palette;
                        }
                    })
                >
                    <Glyph icon=if is_dark { Icon::Moon } else { Icon::Sun }/>
                </button>
            }
        };
        view! {
            <li class="theme">
                <div class="shades">{shade(false)}{shade(true)}</div>
                <span>{palette.label()}</span>
            </li>
        }
    };
    view! {
        <section class="sblock" id=index::THEMES.id>
            <header class="sblock-head">
                <h2>{index::THEMES.title.get()}</h2>
                <ResetBlock
                    changed label={t!("Reset both themes to the standard one", "Remettre les deux thèmes sur le thème standard")}
                    on_click=move |()| app.prefs.update(|p| {
                        p.palette_light = Palette::default();
                        p.palette_dark = Palette::default();
                    })
                />
            </header>
            <ul class="themes">{Palette::ALL.iter().map(|palette| card(*palette)).collect_view()}</ul>
        </section>
    }
}

/// How code and changes are shown.
#[component]
pub fn Diffs() -> impl IntoView {
    view! {
        <Block title={t!("Changes", "Changements")}>
            <ChoiceRow
                entry=&index::DIFF_LAYOUT binding=Pref::new(|p| p.diff_layout, |p, v| p.diff_layout = v)
                options=vec![(DiffLayout::Unified, t!("Unified", "Unifié")), (DiffLayout::Split, t!("Side by side", "Côte à côte"))]
            />
            <ChoiceRow
                entry=&index::DIFF_COLORS binding=Pref::new(|p| p.diff_colors, |p, v| p.diff_colors = v)
                options=choices(DiffColors::ALL, DiffColors::label)
            />
            <SwitchRow entry=&index::DIFF_WHITESPACE binding=Pref::new(|p| p.diff_ignore_whitespace, |p, v| p.diff_ignore_whitespace = v)/>
            <SwitchRow entry=&index::DIFF_COLLAPSED binding=Pref::new(|p| p.diff_files_collapsed, |p, v| p.diff_files_collapsed = v)/>
            <SwitchRow entry=&index::PROACTIVE_PANELS binding=Pref::new(|p| p.proactive_panels, |p, v| p.proactive_panels = v)/>
        </Block>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::controls::Binding;

    #[test]
    fn the_terminal_size_is_stored_whole_and_never_wraps() {
        let mut prefs = PrefsData::default();
        set_terminal_size(&mut prefs, 14);
        assert_eq!(prefs.terminal_font_size, 14);
        set_terminal_size(&mut prefs, 256);
        assert_eq!(prefs.terminal_font_size, u8::MAX);
        set_terminal_size(&mut prefs, u16::MAX);
        assert_eq!(prefs.terminal_font_size, u8::MAX);
        assert_eq!(terminal_size().default_value(), 12);
    }
}
