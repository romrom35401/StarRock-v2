//! The settings file: an ini of `key = value` lines under `[section]`
//! headers, with `;` or `#` comments. Kept as its lines, so that a value
//! changed from the menu replaces its one line and every comment stays.
//! Keys are found by key whatever section they are under, so a file of an
//! older layout (`[picture]` and `[untested]`) still loads.

use starrock_game::settings::{Page, SETTINGS, Setting, When};

pub(super) struct File {
    lines: Vec<String>,
}

/// One `key = value` line: its number (from 1), the key and the value,
/// trimmed, without an inline comment.
pub(super) struct Entry<'a> {
    pub(super) line: usize,
    pub(super) key: &'a str,
    pub(super) value: &'a str,
}

/// A line's key and value, if it is a `key = value` line.
fn entry(line: &str) -> Option<(&str, &str)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with([';', '#', '[']) {
        return None;
    }
    let (key, value) = t.split_once('=')?;
    let value = value.split([';', '#']).next().unwrap_or("");
    Some((key.trim(), value.trim()))
}

/// The section a page's options are in.
pub(super) fn section(page: Page) -> &'static str {
    match page {
        Page::Display => "display",
        Page::Picture => "picture",
        Page::Frames => "frames",
        Page::RayTracing => "ray_tracing",
        Page::GameQuality => "game_quality",
    }
}

impl File {
    pub(super) fn parse(text: &str) -> File {
        File {
            lines: text.lines().map(str::to_owned).collect(),
        }
    }

    /// Lines that are not entries, comments, blank or a section header.
    pub(super) fn strays(&self) -> impl Iterator<Item = usize> + '_ {
        self.lines.iter().enumerate().filter_map(|(i, l)| {
            let t = l.trim();
            let plain = t.is_empty()
                || t.starts_with([';', '#'])
                || (t.starts_with('[') && t.ends_with(']'));
            (!plain && entry(l).is_none()).then_some(i + 1)
        })
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = Entry<'_>> {
        self.lines.iter().enumerate().filter_map(|(i, l)| {
            entry(l).map(|(key, value)| Entry {
                line: i + 1,
                key,
                value,
            })
        })
    }

    /// `key = value` in place of the key's last line; a key the file does
    /// not have goes at the end of its section, a section it does not have
    /// at the end of the file.
    pub(super) fn set(&mut self, key: &str, value: &str, page: Page) {
        let line = format!("{key} = {value}");
        if let Some(i) = self
            .lines
            .iter()
            .rposition(|l| entry(l).is_some_and(|(k, _)| k == key))
        {
            self.lines[i] = line;
            return;
        }
        let header = format!("[{}]", section(page));
        match self.lines.iter().position(|l| l.trim() == header) {
            Some(start) => {
                // After the section's last entry, or its header.
                let end = self.lines[start + 1..]
                    .iter()
                    .position(|l| l.trim().starts_with('['))
                    .map_or(self.lines.len(), |n| start + 1 + n);
                let after = (start + 1..end)
                    .rev()
                    .find(|&i| entry(&self.lines[i]).is_some())
                    .unwrap_or(start);
                self.lines.insert(after + 1, line);
            }
            None => {
                self.lines.push(String::new());
                self.lines.push(header);
                self.lines.push(line);
            }
        }
    }

    pub(super) fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }
}

/// The values an option takes, for its comment and for a warning.
pub(super) fn values(setting: &Setting) -> String {
    let numbers: Vec<Option<i64>> = setting
        .choices
        .iter()
        .map(|c| c.text.parse::<i64>().ok().filter(|&n| n as f64 == c.value))
        .collect();
    let consecutive = numbers.len() > 4
        && numbers.iter().all(Option::is_some)
        && numbers
            .windows(2)
            .all(|w| w[1].unwrap() == w[0].unwrap() + 1);
    if consecutive {
        return format!(
            "default, {} to {}",
            setting.choices[0].text,
            setting.choices[setting.choices.len() - 1].text
        );
    }
    let mut out = String::from("default");
    for c in setting.choices {
        out.push_str(", ");
        out.push_str(c.text);
    }
    out
}

/// When a change takes effect, as the file's comments say it.
pub(super) fn when(when: When) -> String {
    match when {
        When::Now => "Takes effect at once.".into(),
        When::Reset => {
            "Takes effect at once: the game makes its renderer's resources again.".into()
        }
        When::Start(why) => format!("Takes effect at the next start ({why})."),
    }
}

/// The first-run picture preset. Existing settings files are read as saved.
pub(super) fn default_text() -> String {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    // SAFETY: a sized output structure with no private driver data; null selects the primary display.
    let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
    mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    let found = unsafe { EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut mode) };
    default_for_display(if found != 0 { mode.dmPelsWidth } else { 0 }, mode.dmPelsHeight)
}

fn default_for_display(width: u32, height: u32) -> String {
    let resolution = if height >= 1440 && u64::from(width) * 10 >= u64::from(height) * 32 {
        "5120x1440"
    } else if height >= 1440 && u64::from(width) * 10 >= u64::from(height) * 22 {
        "3440x1440"
    } else {
        "2560x1440"
    };
    let mut out = String::from(
        "; StarRock's settings for the game: the game's graphics settings, which its console
; build has no menu for, and StarRock's own options.
;
; `default` leaves the game's own value (StarRock's, for one of its own options, and 1/1 for
; the render scale): with every key at default this file changes nothing but the render scale.
; The settings menu over the game (F1) shows the same options and writes each change here at
; once, keeping these comments. An environment variable that sets the same thing (each option's
; comment names it) wins over this file. Unknown keys and values not listed are reported in
; the log and ignored.
",
    );
    for page in Page::ALL {
        out.push('\n');
        out.push_str(match page {
            Page::Display => "; The picture's size, the frame rate and the gamma.\n",
            Page::Picture => "; Upscaling, sharpening, anti-aliasing, motion blur and textures.\n",
            Page::Frames => "; Frame generation and NVIDIA Reflex.\n",
            Page::RayTracing => {
                "; The game's ray tracing. Not all of it is tested. Quality levels: low,\n\
                 ; medium, high, ultra.\n"
            }
            Page::GameQuality => {
                "; The game's own quality settings. Not all of them are tested. Quality\n\
                 ; levels: low, medium, high, ultra.\n"
            }
        });
        out.push_str(&format!("[{}]\n", section(page)));
        for s in SETTINGS.iter().filter(|s| s.page == page) {
            out.push('\n');
            out.push_str(&format!("; {}. {}\n", s.label, s.about));
            let mut tail = format!("Values: {}. {}", values(s), when(s.when));
            if let Some(var) = s.env {
                tail.push_str(&format!(" {var} wins over it."));
            }
            out.push_str(&format!("; {tail}\n"));
            let initial = match s.key {
                "resolution" => resolution,
                "upscaler" => "dlss",
                "upscaler_mode" => "balanced",
                "scaling_mode" => "3/4",
                "frame_rate" => "unlimited",
                "motion_blur" | "frame_generation" => "off",
                "ray_tracing" => "on",
                _ => "default",
            };
            out.push_str(&format!("{} = {initial}\n", s.key));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ultrawide_defaults_follow_the_monitor_only_on_first_run() {
        for (w, h, expected) in [(3440, 1440, "3440x1440"), (5120, 1440, "5120x1440"),
            (2560, 1080, "2560x1440"), (3840, 2160, "2560x1440")] {
            assert!(default_for_display(w, h).contains(&format!("resolution = {expected}\n")));
        }
    }

    /// A new file has every option once, under its page's section, and no
    /// retired key.
    #[test]
    fn a_new_file_has_every_option_under_its_section() {
        let text = default_for_display(2560, 1440);
        let file = File::parse(&text);
        assert_eq!(file.strays().count(), 0);
        let mut section = "";
        let mut seen = Vec::new();
        for line in text.lines() {
            if let Some(name) = line.strip_prefix('[') {
                section = name.trim_end_matches(']');
            } else if let Some((key, value)) = entry(line) {
                let s = SETTINGS.iter().find(|s| s.key == key).expect("a key of the table");
                assert_eq!(section, super::section(s.page), "{key}");
                let expected = match key {
                    "resolution" => "2560x1440",
                    "upscaler" => "dlss",
                    "upscaler_mode" => "balanced",
                    "scaling_mode" => "3/4",
                    "frame_generation" | "motion_blur" => "off",
                    "frame_rate" => "unlimited",
                    "ray_tracing" => "on",
                    _ => "default",
                };
                assert_eq!(value, expected, "{key}");
                seen.push(key);
            }
        }
        assert_eq!(seen.len(), SETTINGS.len());
        assert!(starrock_game::settings::RETIRED.iter().all(|k| !seen.contains(k)));
    }

    /// A key of an older file is changed where it is; a key it lacks goes
    /// under its section, made at the end if the file has none.
    #[test]
    fn a_change_keeps_its_line_or_finds_its_section() {
        let mut file = File::parse("[picture]\nupscaler = dlss ; mine\n\n[untested]\ngamma = 15\n");
        file.set("gamma", "20", Page::Display);
        file.set("upscaler", "fsr", Page::Picture);
        file.set("resolution", "2560x1440", Page::Display);
        file.set("reflex", "boost", Page::Frames);
        file.set("frame_rate", "60", Page::Display);
        assert_eq!(
            file.text(),
            "[picture]\nupscaler = fsr\n\n[untested]\ngamma = 20\n\n\
             [display]\nresolution = 2560x1440\nframe_rate = 60\n\n[frames]\nreflex = boost\n"
        );
    }
}
