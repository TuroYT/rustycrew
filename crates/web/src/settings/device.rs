//! "Restore device defaults": what the settings of this device go back to, and what stays.

use crate::prefs::PrefsData;

/// The preferences with every one that has a row in the settings put back to its default.
/// What the app remembers by itself, such as the width of the sidebar, the projects folded
/// in it or the last project chosen, stays as it is.
pub fn restore(data: &PrefsData) -> PrefsData {
    let d = PrefsData::default();
    PrefsData {
        theme: d.theme,
        palette_light: d.palette_light,
        palette_dark: d.palette_dark,
        contrast: d.contrast,
        glass: d.glass,
        interface_size: d.interface_size,
        prompt_size: d.prompt_size,
        code_size: d.code_size,
        terminal_font_size: d.terminal_font_size,
        interface_font: d.interface_font,
        prompt_font: d.prompt_font,
        code_font: d.code_font,
        terminal_font: d.terminal_font,
        font_smoothing: d.font_smoothing,
        panel_animation_ms: d.panel_animation_ms,
        chat_width: d.chat_width,
        time_format: d.time_format,
        shared_panel_width: d.shared_panel_width,
        working_shelf: d.working_shelf,
        project_order: d.project_order,
        confirm_delete: d.confirm_delete,
        confirm_archive: d.confirm_archive,
        confirm_unpin: d.confirm_unpin,
        confirm_terminal_close: d.confirm_terminal_close,
        send_key: d.send_key,
        follow_up: d.follow_up,
        resize_images: d.resize_images,
        effort_display: d.effort_display,
        composer_context: d.composer_context,
        tool_calls: d.tool_calls,
        open_at_last_message: d.open_at_last_message,
        default_editor: d.default_editor,
        wrap_code: d.wrap_code,
        diff_layout: d.diff_layout,
        diff_colors: d.diff_colors,
        diff_ignore_whitespace: d.diff_ignore_whitespace,
        diff_files_collapsed: d.diff_files_collapsed,
        proactive_panels: d.proactive_panels,
        notifications: d.notifications,
        notify_only_waiting: d.notify_only_waiting,
        notify_in_app: d.notify_in_app,
        usage_show_used: d.usage_show_used,
        ..data.clone()
    }
}

/// Whether anything that [`restore`] would change was changed.
pub fn differs(data: &PrefsData) -> bool {
    restore(data) != *data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::{ChatWidth, Palette, Theme};
    use rustycrew_proto::ProjectId;

    #[test]
    fn defaults_need_no_restoring() {
        assert!(!differs(&PrefsData::default()));
        assert_eq!(restore(&PrefsData::default()), PrefsData::default());
    }

    #[test]
    fn a_changed_setting_is_noticed_and_put_back() {
        let data = PrefsData {
            theme: Theme::Dark,
            contrast: 140,
            chat_width: ChatWidth::Full,
            palette_dark: Palette::Ember,
            interface_font: "Iosevka".into(),
            ..PrefsData::default()
        };
        assert!(differs(&data));
        assert_eq!(restore(&data), PrefsData::default());
    }

    #[test]
    fn what_the_app_remembers_stays() {
        let mut data = PrefsData {
            theme: Theme::Light,
            sidebar_width: 300.0,
            panel_width: 700.0,
            drawer_height: 400.0,
            folder_mode: true,
            usage_period: crate::prefs::UsagePeriod::Day,
            last_project: Some(ProjectId::from("p")),
            ..PrefsData::default()
        };
        data.collapsed.insert(ProjectId::from("p"));
        data.palette_opens.insert("palette.open".into(), 3);
        data.details_order.push(crate::prefs::DetailsItem::Usage);
        let restored = restore(&data);
        assert_eq!(restored.theme, Theme::System);
        assert_eq!(restored.sidebar_width, 300.0);
        assert_eq!(restored.panel_width, 700.0);
        assert_eq!(restored.drawer_height, 400.0);
        assert!(restored.folder_mode);
        assert_eq!(restored.usage_period, data.usage_period);
        assert_eq!(restored.last_project, data.last_project);
        assert_eq!(restored.collapsed, data.collapsed);
        assert_eq!(restored.palette_opens, data.palette_opens);
        assert_eq!(restored.details_order, data.details_order);
    }

    #[test]
    fn remembered_state_alone_is_not_a_difference() {
        let data = PrefsData {
            sidebar_width: 300.0,
            sidebar_open: false,
            ..PrefsData::default()
        };
        assert!(!differs(&data));
    }
}
