//! The modifier keys held with Enter to start a quick feature (`quick_translate.modifier`, `quick_chat.modifier`).
//!
//! Written as one or more keys joined with `+`: `alt`, `shift+meta`, `right-alt`, `ctrl+left-shift`. A key without
//! `left-` / `right-` is either one of the pair.

use serde::Serialize;

/// One of the four modifier keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Ctrl,
    /// Option on macOS.
    Alt,
    Shift,
    /// Command on macOS, the Windows key on Windows.
    Meta,
}

impl Key {
    /// In the order they are written.
    pub const ALL: [Key; 4] = [Key::Ctrl, Key::Alt, Key::Shift, Key::Meta];

    pub fn name(self) -> &'static str {
        match self {
            Key::Ctrl => "ctrl",
            Key::Alt => "alt",
            Key::Shift => "shift",
            Key::Meta => "meta",
        }
    }

    /// Also takes the names hotkeys use for the same keys (`option`, `cmd`, …).
    pub fn from_name(name: &str) -> Option<Key> {
        match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(Key::Ctrl),
            "alt" | "option" | "opt" => Some(Key::Alt),
            "shift" => Some(Key::Shift),
            "meta" | "cmd" | "command" | "super" | "win" => Some(Key::Meta),
            _ => None,
        }
    }
}

/// Which of the pair of a modifier key has to be held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Either,
    Left,
    Right,
}

impl Side {
    /// Whether some way of holding the key satisfies both.
    fn meets(self, other: Side) -> bool {
        self == Side::Either || other == Side::Either || self == other
    }
}

/// The keys held with Enter. `None`: the key must not be held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Modifiers {
    pub ctrl: Option<Side>,
    pub alt: Option<Side>,
    pub shift: Option<Side>,
    pub meta: Option<Side>,
}

impl Modifiers {
    /// `key` alone, either side.
    pub const fn only(key: Key) -> Modifiers {
        let mut modifiers = Modifiers {
            ctrl: None,
            alt: None,
            shift: None,
            meta: None,
        };
        match key {
            Key::Ctrl => modifiers.ctrl = Some(Side::Either),
            Key::Alt => modifiers.alt = Some(Side::Either),
            Key::Shift => modifiers.shift = Some(Side::Either),
            Key::Meta => modifiers.meta = Some(Side::Either),
        }
        modifiers
    }

    pub fn side(&self, key: Key) -> Option<Side> {
        match key {
            Key::Ctrl => self.ctrl,
            Key::Alt => self.alt,
            Key::Shift => self.shift,
            Key::Meta => self.meta,
        }
    }

    fn side_mut(&mut self, key: Key) -> &mut Option<Side> {
        match key {
            Key::Ctrl => &mut self.ctrl,
            Key::Alt => &mut self.alt,
            Key::Shift => &mut self.shift,
            Key::Meta => &mut self.meta,
        }
    }

    /// Reads `shift+right-meta`. Names ignore case and spaces around `+`. The error says what is wrong, for showing
    /// after the name of the setting.
    pub fn parse(text: &str) -> Result<Modifiers, String> {
        if text.trim().is_empty() {
            return Err("needs at least one key (`alt`, `ctrl`, `shift` or `meta`)".to_string());
        }
        let mut modifiers = Modifiers::default();
        for part in text.split('+') {
            let part = part.trim();
            let lower = part.to_ascii_lowercase();
            let (side, name) = if let Some(name) = lower.strip_prefix("left-") {
                (Side::Left, name)
            } else if let Some(name) = lower.strip_prefix("right-") {
                (Side::Right, name)
            } else {
                (Side::Either, lower.as_str())
            };
            let Some(key) = Key::from_name(name) else {
                return Err(format!(
                    "unknown modifier `{part}` (expected `alt`, `ctrl`, `shift` or `meta`, each optionally with \
                     `left-` or `right-`, joined with `+`)"
                ));
            };
            let slot = modifiers.side_mut(key);
            if slot.is_some() {
                return Err(format!("`{}` is written twice", key.name()));
            }
            *slot = Some(side);
        }
        Ok(modifiers)
    }

    /// As written in `settings.yaml`: `shift+right-meta`.
    pub fn name(&self) -> String {
        Key::ALL
            .into_iter()
            .filter_map(|key| {
                Some(match self.side(key)? {
                    Side::Either => key.name().to_string(),
                    Side::Left => format!("left-{}", key.name()),
                    Side::Right => format!("right-{}", key.name()),
                })
            })
            .collect::<Vec<_>>()
            .join("+")
    }

    /// Whether some way of holding the keys starts both: the same keys, and no key that one wants on the left and the
    /// other on the right. `alt` and `right-alt` overlap; `left-alt` and `right-alt`, or `alt` and `alt+shift`, do
    /// not.
    pub fn overlaps(&self, other: &Modifiers) -> bool {
        Key::ALL.into_iter().all(|key| match (self.side(key), other.side(key)) {
            (None, None) => true,
            (Some(mine), Some(theirs)) => mine.meets(theirs),
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Modifiers {
        Modifiers::parse(text).unwrap_or_else(|problem| panic!("{text}: {problem}"))
    }

    #[test]
    fn one_key_is_read_by_its_names() {
        for key in Key::ALL {
            assert_eq!(Modifiers::parse(key.name()), Ok(Modifiers::only(key)));
        }
        assert_eq!(parsed("Option"), Modifiers::only(Key::Alt));
        assert_eq!(parsed("cmd"), Modifiers::only(Key::Meta));
        assert_eq!(parsed("control"), Modifiers::only(Key::Ctrl));
    }

    #[test]
    fn several_keys_and_sides_are_read() {
        // Act
        let modifiers = parsed(" Shift + right-CMD+left-option ");

        // Assert
        assert_eq!(
            modifiers,
            Modifiers {
                ctrl: None,
                alt: Some(Side::Left),
                shift: Some(Side::Either),
                meta: Some(Side::Right),
            }
        );
    }

    #[test]
    fn the_name_is_written_in_a_fixed_order_and_reads_back_the_same() {
        for text in [
            "alt",
            "ctrl+alt+shift+meta",
            "right-alt",
            "ctrl+left-shift",
            "left-ctrl+right-meta",
        ] {
            assert_eq!(parsed(text).name(), text);
        }
        assert_eq!(parsed("cmd+shift").name(), "shift+meta");
        assert_eq!(parsed("Right-Option").name(), "right-alt");
    }

    #[test]
    fn what_cannot_be_held_is_refused() {
        assert!(Modifiers::parse("fn").unwrap_err().starts_with("unknown modifier `fn`"));
        assert!(Modifiers::parse(" ").unwrap_err().starts_with("needs at least one key"));
        assert!(Modifiers::parse("alt+").unwrap_err().starts_with("unknown modifier ``"));
        assert!(
            Modifiers::parse("middle-alt")
                .unwrap_err()
                .starts_with("unknown modifier `middle-alt`")
        );
        assert!(
            Modifiers::parse("left-")
                .unwrap_err()
                .starts_with("unknown modifier `left-`")
        );
        assert_eq!(
            Modifiers::parse("alt+option"),
            Err("`alt` is written twice".to_string())
        );
        assert_eq!(
            Modifiers::parse("left-meta+right-cmd"),
            Err("`meta` is written twice".to_string())
        );
    }

    #[test]
    fn combinations_overlap_when_one_way_of_holding_the_keys_starts_both() {
        let overlapping = [
            ("alt", "alt"),
            ("alt", "right-alt"),
            ("left-alt", "option"),
            ("shift+meta", "cmd+left-shift"),
            ("right-meta", "right-cmd"),
        ];
        let apart = [
            ("alt", "meta"),
            ("left-alt", "right-alt"),
            ("alt", "alt+shift"),
            ("ctrl+alt", "ctrl+meta"),
            ("shift+left-meta", "shift+right-meta"),
        ];
        for (one, other) in overlapping {
            assert!(parsed(one).overlaps(&parsed(other)), "{one} / {other}");
            assert!(parsed(other).overlaps(&parsed(one)), "{other} / {one}");
        }
        for (one, other) in apart {
            assert!(!parsed(one).overlaps(&parsed(other)), "{one} / {other}");
            assert!(!parsed(other).overlaps(&parsed(one)), "{other} / {one}");
        }
    }

    #[test]
    fn the_page_gets_the_side_of_each_key() {
        // Act
        let json = serde_json::to_value(parsed("shift+right-meta")).unwrap();

        // Assert
        assert_eq!(
            json,
            serde_json::json!({ "ctrl": null, "alt": null, "shift": "either", "meta": "right" })
        );
    }
}
