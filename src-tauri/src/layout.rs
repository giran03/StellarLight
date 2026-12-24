//! Maps each LED onto the screen area it sits behind.

use crate::settings::{Area, Point, Settings};

/// Screen area in desktop pixels.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

fn length(a: Point, b: Point) -> f32 {
    (b.x - a.x).hypot(b.y - a.y)
}

/// Where one LED takes its colour from.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Led {
    /// Path segment the LED sits on.
    pub segment: usize,
    #[serde(flatten)]
    pub rect: Rect,
}

/// Cuts a hand-placed area into `count` slices along the direction of its segment,
/// and returns slice `index` counted from the segment's start.
fn slice(area: Area, from: Point, to: Point, index: usize, count: usize) -> Rect {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let horizontal = dx.abs() >= dy.abs();
    let backwards = if horizontal { dx < 0.0 } else { dy < 0.0 };
    let k = if backwards { count - 1 - index } else { index } as f32;
    let (w, h) = (area.width, area.height);
    if horizontal {
        let step = w / count as f32;
        Rect { x0: area.x + step * k, y0: area.y, x1: area.x + step * (k + 1.0), y1: area.y + h }
    } else {
        let step = h / count as f32;
        Rect { x0: area.x, y0: area.y + step * k, x1: area.x + w, y1: area.y + step * (k + 1.0) }
    }
}

/// One sample area per LED, in strip order. `s` must have passed `validate`.
pub fn leds(s: &Settings) -> Vec<Led> {
    // The path is open: repeat the first point at the end to close a loop.
    let edges: Vec<(Point, Point, f32, usize)> = s
        .path
        .windows(2)
        .enumerate()
        .map(|(segment, p)| (p[0], p[1], length(p[0], p[1]), segment))
        .filter(|e| e.2 > 0.0)
        .collect();
    if edges.is_empty() {
        return vec![Led { segment: 0, rect: Rect { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 } }; s.leds];
    }
    let total: f32 = edges.iter().map(|e| e.2).sum();
    // (LED position, distance along the path): the two ends plus any pinned points.
    let mut marks = vec![(0.0, 0.0)];
    let mut walked = 0.0;
    for (i, point) in s.path.iter().enumerate() {
        if i > 0 {
            walked += length(s.path[i - 1], *point);
        }
        if let Some(led) = point.led {
            marks.push((led as f32, walked));
        }
    }
    marks.push((s.leds as f32, total));

    let mut leds: Vec<Led> = (0..s.leds)
        .map(|led| {
            let at = led as f32 + 0.5;
            let span = marks.windows(2).find(|m| at <= m[1].0).expect("last mark is the LED count");
            let step = (span[1].1 - span[0].1) / (span[1].0 - span[0].0);
            let mut left = span[0].1 + (at - span[0].0) * step;
            let mut edge = edges.len() - 1;
            for (i, e) in edges.iter().enumerate() {
                if left <= e.2 {
                    edge = i;
                    break;
                }
                left -= e.2;
            }
            let (a, b, len, segment) = edges[edge];
            let (dx, dy) = ((b.x - a.x) / len, (b.y - a.y) / len);
            let (px, py) = (a.x + dx * left, a.y + dy * left);
            // Clockwise on screen (y down), so (-dy, dx) points into the picture.
            let (hx, hy) = (dx * step / 2.0, dy * step / 2.0);
            let (ix, iy) = (-dy * s.depth, dx * s.depth);
            let xs = [px - hx, px + hx, px - hx + ix, px + hx + ix];
            let ys = [py - hy, py + hy, py - hy + iy, py + hy + iy];
            let rect = Rect {
                x0: xs.iter().copied().fold(f32::MAX, f32::min),
                y0: ys.iter().copied().fold(f32::MAX, f32::min),
                x1: xs.iter().copied().fold(f32::MIN, f32::max),
                y1: ys.iter().copied().fold(f32::MIN, f32::max),
            };
            Led { segment, rect }
        })
        .collect();
    // Segments with a hand-placed area share it out between their LEDs instead.
    for area in &s.areas {
        let Some(&(from, to, ..)) = edges.iter().find(|e| e.3 == area.segment) else { continue };
        let count = leds.iter().filter(|l| l.segment == area.segment).count();
        for (index, led) in leds.iter_mut().filter(|l| l.segment == area.segment).enumerate() {
            led.rect = slice(*area, from, to, index, count);
        }
    }
    if s.reverse {
        leds.reverse();
    }
    leds.rotate_left(s.offset % s.leds);
    leds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn led_rects(s: &Settings) -> Vec<Rect> {
        leds(s).iter().map(|l| l.rect).collect()
    }

    fn square(pin: Option<usize>) -> Settings {
        let p = |x, y| Point { x, y, led: None };
        let mut path = vec![p(0.0, 100.0), p(0.0, 0.0), p(100.0, 0.0), p(100.0, 100.0), p(0.0, 100.0)];
        path[1].led = pin;
        Settings { leds: 4, depth: 10.0, path, ..Default::default() }
    }

    #[test]
    fn one_led_per_side_samples_inward() {
        let r = led_rects(&square(None));
        assert_eq!(r[0], Rect { x0: 0.0, y0: 0.0, x1: 10.0, y1: 100.0 });
        assert_eq!(r[1], Rect { x0: 0.0, y0: 0.0, x1: 100.0, y1: 10.0 });
        assert_eq!(r[2], Rect { x0: 90.0, y0: 0.0, x1: 100.0, y1: 100.0 });
        assert_eq!(r[3], Rect { x0: 0.0, y0: 90.0, x1: 100.0, y1: 100.0 });
    }

    #[test]
    fn placed_area_is_shared_out_along_the_segment() {
        let mut s = square(None);
        s.leds = 8;
        // Segment 0 runs upwards, so its first LED takes the bottom slice.
        s.areas = vec![Area { segment: 0, x: 0.0, y: 0.0, width: 80.0, height: 100.0 }];
        let r = led_rects(&s);
        assert_eq!(r[0], Rect { x0: 0.0, y0: 50.0, x1: 80.0, y1: 100.0 });
        assert_eq!(r[1], Rect { x0: 0.0, y0: 0.0, x1: 80.0, y1: 50.0 });
        assert_eq!(leds(&s)[2].segment, 1);
    }

    #[test]
    fn pinned_point_moves_the_corner() {
        let r = led_rects(&square(Some(2)));
        // Two LEDs now share the first side.
        assert_eq!((r[0].x1, r[1].x1), (10.0, 10.0));
    }
}
