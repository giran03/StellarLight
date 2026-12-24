//! User settings: defaults, validation and storage in %APPDATA%\StellarLight.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// WLED's DRGB packet holds at most this many LEDs.
pub const MAX_LEDS: usize = 490;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    /// LED number measured at this point, if pinned.
    #[serde(default)]
    pub led: Option<usize>,
}

/// How the pixels of an area become one colour.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    #[default]
    Average,
    Vivid,
    Dominant,
}

/// A hand-placed capture area for the LEDs of one path segment, in desktop pixels.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Area {
    /// Segment from path point `segment` to the next one.
    pub segment: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub host: String,
    pub leds: usize,
    pub brightness: f32,
    pub smoothing: f32,
    pub fps: u32,
    pub depth: f32,
    pub reverse: bool,
    pub offset: usize,
    pub path: Vec<Point>,
    pub enabled: bool,
    pub theme: String,
    pub window_controls: String,
    pub method: Method,
    /// 1.0 leaves colours as captured.
    pub saturation: f32,
    pub areas: Vec<Area>,
    /// Top-left corners of monitors that are not captured.
    pub off_monitors: Vec<[i32; 2]>,
}

impl Default for Settings {
    fn default() -> Self {
        let p = |x, y, led| Point { x, y, led };
        Settings {
            host: "wled.local".into(),
            leds: 120,
            brightness: 0.5,
            smoothing: 0.5,
            fps: 30,
            depth: 150.0,
            reverse: false,
            offset: 0,
            path: vec![
                p(3840.0, 1083.0, None),
                p(1920.0, 1083.0, None),
                p(1920.0, 1080.0, None),
                p(0.0, 1080.0, Some(62)),
                p(0.0, 0.0, None),
                p(-349.0, 0.0, None),
                p(-349.0, -1080.0, None),
            ],
            enabled: true,
            theme: "system".into(),
            window_controls: "macos".into(),
            method: Method::Average,
            saturation: 1.0,
            areas: Vec::new(),
            off_monitors: Vec::new(),
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        let host_ok = !self.host.is_empty()
            && self.host.len() <= 253
            && self.host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        if !host_ok {
            return Err("WLED address must be an IP address or host name".into());
        }
        if !(1..=MAX_LEDS).contains(&self.leds) {
            return Err(format!("LED count must be 1 to {MAX_LEDS}"));
        }
        if !(0.0..=1.0).contains(&self.brightness) || !(0.0..=0.95).contains(&self.smoothing) {
            return Err("brightness or smoothing out of range".into());
        }
        if !(1..=60).contains(&self.fps) || !(1.0..=2000.0).contains(&self.depth) {
            return Err("update rate or sample depth out of range".into());
        }
        if !(2..=64).contains(&self.path.len()) || self.path.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            return Err("the strip path needs 2 to 64 points".into());
        }
        if !(0.0..=2.0).contains(&self.saturation) || self.off_monitors.len() > 16 {
            return Err("saturation or monitor list out of range".into());
        }
        let area_ok = |a: &Area| {
            [a.x, a.y].iter().all(|v| v.abs() <= 100_000.0) && [a.width, a.height].iter().all(|v| (8.0..=32_768.0).contains(v))
        };
        if self.areas.len() > 64 || !self.areas.iter().all(area_ok) {
            return Err("a capture area needs to be at least 8 pixels wide and high".into());
        }
        let pins: Vec<usize> = self.path.iter().filter_map(|p| p.led).collect();
        if pins.iter().any(|&l| l == 0 || l >= self.leds) || pins.windows(2).any(|w| w[0] >= w[1]) {
            return Err("pinned LED numbers must increase along the path and stay inside the strip".into());
        }
        Ok(())
    }
}

fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("StellarLight").join("settings.json"))
}

/// Falls back to defaults when there is no usable file. A broken file is kept as `.bad`.
pub fn load() -> Settings {
    let Some(path) = file() else { return Settings::default() };
    let Ok(text) = std::fs::read_to_string(&path) else { return Settings::default() };
    match serde_json::from_str::<Settings>(&text) {
        Ok(s) if s.validate().is_ok() => s,
        _ => {
            let _ = std::fs::rename(&path, path.with_extension("bad"));
            Settings::default()
        }
    }
}

pub fn save(settings: &Settings) -> Result<(), String> {
    let path = file().ok_or("APPDATA is not set")?;
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(path.parent().ok_or("bad settings path")?).map_err(|e| e.to_string())?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, &path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_bad_values_are_not() {
        assert!(Settings::default().validate().is_ok());
        let bad = [
            Settings { host: "a b".into(), ..Default::default() },
            Settings { leds: 0, ..Default::default() },
            Settings { leds: 50, ..Default::default() }, // pin 62 is outside
            Settings { brightness: 2.0, ..Default::default() },
            Settings { saturation: 3.0, ..Default::default() },
            Settings { areas: vec![Area { segment: 0, x: 0.0, y: 0.0, width: 1.0, height: 90.0 }], ..Default::default() },
        ];
        assert!(bad.iter().all(|s| s.validate().is_err()));
    }

    #[test]
    fn missing_fields_take_defaults() {
        let s: Settings = serde_json::from_str(r#"{"leds":90}"#).unwrap();
        assert_eq!((s.leds, s.fps), (90, 30));
    }
}
