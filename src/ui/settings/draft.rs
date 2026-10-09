//! The values being edited in Settings, kept apart from the window that edits
//! them so that saving can be tested without drawing anything.

use std::path::PathBuf;

use lanshare::config::{Accent, Appearance, Config, KeepHistory, Visibility};

pub struct SettingsDraft {
    pub name: String,
    pub dir: String,
    pub appearance: Appearance,
    pub accent: Accent,
    pub discovery_port: u16,
    pub transfer_port: u16,
    pub announce_interval: u64,
    pub offline_after: u64,
    /// Not part of [`Config`]: it lives in the registry (see `autostart`).
    pub autostart: bool,
    pub ask_before_receiving: bool,
    pub ask_unverified: bool,
    pub visible_to: Visibility,
    pub sound: bool,
    pub overwrite: bool,
    pub keep_history: KeepHistory,
}

impl SettingsDraft {
    pub fn from_config(c: &Config, autostart: bool) -> Self {
        Self {
            name: c.name.clone(),
            dir: c.download_dir.display().to_string(),
            appearance: c.appearance,
            accent: c.accent,
            discovery_port: c.discovery_port,
            transfer_port: c.transfer_port,
            announce_interval: c.announce_interval,
            offline_after: c.offline_after,
            autostart,
            ask_before_receiving: c.ask_before_receiving,
            ask_unverified: c.ask_unverified,
            visible_to: c.visible_to,
            sound: c.sound,
            overwrite: c.overwrite,
            keep_history: c.keep_history,
        }
    }

    /// Copy the edited values into `config`. A blank name or folder keeps the
    /// current one. Start-at-sign-in is left to the caller.
    pub fn apply_to(&self, config: &mut Config) {
        let name = self.name.trim();
        if !name.is_empty() {
            config.name = name.to_string();
        }
        let dir = self.dir.trim();
        if !dir.is_empty() {
            config.download_dir = PathBuf::from(dir);
        }
        config.appearance = self.appearance;
        config.accent = self.accent;
        config.discovery_port = self.discovery_port;
        config.transfer_port = self.transfer_port;
        config.announce_interval = self.announce_interval;
        // A device that announces every N s must not look offline in between.
        config.offline_after = self.offline_after.max(self.announce_interval * 2);
        config.ask_before_receiving = self.ask_before_receiving;
        config.ask_unverified = self.ask_unverified;
        config.visible_to = self.visible_to;
        config.sound = self.sound;
        config.overwrite = self.overwrite;
        config.keep_history = self.keep_history;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(c: &Config) -> serde_json::Value {
        serde_json::to_value(c).unwrap()
    }

    #[test]
    fn saving_unchanged_values_keeps_the_config() {
        let config = Config::default();
        let mut saved = config.clone();
        SettingsDraft::from_config(&config, false).apply_to(&mut saved);
        assert_eq!(json(&saved), json(&config));
    }

    #[test]
    fn edits_are_saved_trimmed() {
        let mut config = Config::default();
        let mut draft = SettingsDraft::from_config(&config, false);
        draft.name = "  Reception PC ".into();
        draft.dir = " D:\\Incoming ".into();
        draft.appearance = Appearance::Dark;
        draft.accent = Accent::Orange;
        draft.discovery_port = 50000;
        draft.transfer_port = 50002;
        draft.overwrite = !config.overwrite;
        draft.keep_history = KeepHistory::Week;
        draft.visible_to = Visibility::Contacts;
        draft.apply_to(&mut config);
        assert_eq!(config.name, "Reception PC");
        assert_eq!(config.download_dir, PathBuf::from("D:\\Incoming"));
        assert_eq!(config.appearance, Appearance::Dark);
        assert_eq!(config.accent, Accent::Orange);
        assert_eq!(
            (config.discovery_port, config.transfer_port),
            (50000, 50002)
        );
        assert_eq!(config.overwrite, draft.overwrite);
        assert_eq!(config.keep_history, KeepHistory::Week);
        assert_eq!(config.visible_to, Visibility::Contacts);
    }

    #[test]
    fn blank_name_and_folder_keep_the_current_ones() {
        let mut config = Config::default();
        let before = config.clone();
        let mut draft = SettingsDraft::from_config(&config, false);
        draft.name = "   ".into();
        draft.dir = String::new();
        draft.apply_to(&mut config);
        assert_eq!(config.name, before.name);
        assert_eq!(config.download_dir, before.download_dir);
    }

    #[test]
    fn devices_are_not_shown_offline_between_announcements() {
        let mut config = Config::default();
        let mut draft = SettingsDraft::from_config(&config, false);
        draft.announce_interval = 10;
        draft.offline_after = 5;
        draft.apply_to(&mut config);
        assert_eq!(config.offline_after, 20);
    }
}
