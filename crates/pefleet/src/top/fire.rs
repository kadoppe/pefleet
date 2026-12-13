//! The top of the screen: a face with horns, and a fire that is as high as the workers were busy.

use serde_json::Value;

use super::full::{BG, EMBER, GREEN, INK, LINE, Look};
use super::object::{done, numbers};
use crate::screen::{Color, Grid, mix};

/// Two pixels for each cell, one above the other. `h` is a horn, `t` a flame between the horns, `f` the face, `s` its
/// shadow, `k` is dark, `e` an eye, `w` a tooth.
const FACE: [&str; 10] = [
    "..hh...........hh..",
    ".hh.............hh.",
    "hhh....t.t.t....hhh",
    "hhhh..ttttttt..hhhh",
    ".hhhhfffffffffhhhh.",
    "..ffkkfffffffkkff..",
    "..ffeekkfffkkeeff..",
    "...ffeeekfkeeeff...",
    "....fkwkkkkkwkf....",
    ".....sfffffffs.....",
];

/// The colors of a flame, from the tip to where it is hottest
const GREEN_FIRE: [Color; 5] = [
    [0x08, 0x30, 0x1b],
    [0x0f, 0x6b, 0x3d],
    [0x1f, 0xbf, 0x6a],
    GREEN,
    [0xa8, 0xff, 0xc9],
];
const ORANGE_FIRE: [Color; 5] = [
    [0x7a, 0x15, 0x05],
    [0xd8, 0x33, 0x0a],
    EMBER,
    [0xff, 0xc4, 0x4a],
    [0xff, 0xf3, 0xc4],
];

/// Where the fire begins when the face is there
const FIRE: usize = 23;

pub fn draw(grid: &mut Grid, object: &Value, look: &Look, y: usize, lines: usize) {
    // With fewer lines, nobody would recognise the face.
    let left = if lines * 2 >= FACE.len() {
        face(grid, object, look, y);
        FIRE
    } else {
        1
    };
    fire(grid, object, look, (left, y), lines);
}

/// How far into a color a flame is, in so few steps that most cells stay as they are from one picture to the next
fn burn(colors: &[Color; 5], heat: f64) -> Color {
    let heat = (heat.clamp(0.0, 0.999) * 12.0).floor() / 3.0;
    let at = (heat as usize).min(3);
    mix(colors[at], colors[at + 1], heat - at as f64)
}

/// Two pixels in one cell, the upper one first
pub fn half_blocks(
    grid: &mut Grid,
    (x, y): (usize, usize),
    up: Option<Color>,
    down: Option<Color>,
) {
    match (up, down) {
        (None, None) => {}
        // The background has the color too, so that no font leaves a gap.
        (Some(up), Some(down)) if up == down => grid.set(x, y, '█', up, Some(up), false),
        (Some(up), _) => grid.set(x, y, '▀', up, down, false),
        (None, Some(down)) => grid.set(x, y, '▄', down, None, false),
    }
}

fn face(grid: &mut Grid, object: &Value, look: &Look, y: usize) {
    let awake = !object["daemon"].is_null();
    let t = look.flicker(6.0);
    let pixel = |x: usize, y: usize| -> Option<Color> {
        let part = y as f64 / 9.0;
        let side = (x as f64 - 9.0).abs() / 9.0;
        let color = match FACE[y].as_bytes()[x] {
            b'h' => {
                // Hot at the root, and the tips go out and flare up again.
                let lick = 0.1 * (t * 5.0 + x as f64 * 1.9 - y as f64 * 1.3).sin();
                burn(&ORANGE_FIRE, 0.2 + 1.5 * part + lick)
            }
            b't' => {
                let lick = 0.12 * (t * 7.0 + x as f64 * 2.3).sin();
                burn(&ORANGE_FIRE, 0.2 + 1.5 * part + lick)
            }
            b'f' => mix(GREEN, GREEN_FIRE[1], 1.6 * (part - 0.5) + 0.4 * side),
            b's' => mix(GREEN_FIRE[1], BG, 0.3),
            b'k' => [2, 5, 3],
            b'w' => mix(INK, GREEN, 0.3),
            b'e' if !awake => [0x1c, 0x2a, 0x22],
            // They glow slowly, like embers when somebody breathes on them.
            b'e' => mix(ORANGE_FIRE[3], ORANGE_FIRE[4], 0.6 + 0.4 * (t * 1.5).sin()),
            _ => return None,
        };
        // Without a daemon, the fire is out.
        Some(if awake {
            color
        } else {
            let gray = color.iter().map(|part| f64::from(*part)).sum::<f64>() / 3.0;
            mix(mix([gray as u8; 3], LINE, 0.5), BG, 0.35)
        })
    };
    for x in 0..FACE[0].len() {
        for line in 0..FACE.len() / 2 {
            let (up, down) = (pixel(x, 2 * line), pixel(x, 2 * line + 1));
            half_blocks(grid, (2 + x, y + line), up, down);
        }
    }
}

/// The average of each value and its neighbours
fn soft(values: &[f64]) -> Vec<f64> {
    let around = |at: usize| &values[at.saturating_sub(2)..(at + 3).min(values.len())];
    (0..values.len())
        .map(|at| around(at).iter().sum::<f64>() / around(at).len() as f64)
        .collect()
}

/// How high the fire burns in each of the last columns, between 0 and 1. Each has two values of the pulse. The root
/// makes a single record visible next to a minute with hundreds.
fn heights(pulse: &[f64], columns: usize) -> Vec<f64> {
    let pulse = soft(pulse);
    let used = &pulse[pulse.len().saturating_sub(2 * columns)..];
    let top = used.iter().copied().fold(2.0, f64::max);
    // From the end, so that the newest pair is complete
    let mut heights: Vec<f64> = used
        .rchunks(2)
        .map(|pair| (pair.iter().sum::<f64>() / pair.len() as f64 / top).sqrt())
        .collect();
    heights.resize(columns, 0.0);
    heights.reverse();
    heights
}

fn fire(grid: &mut Grid, object: &Value, look: &Look, (left, y): (usize, usize), lines: usize) {
    let columns = grid.width - left - 1;
    let every = object["pulse"]["every"].as_i64().unwrap_or(5).max(1);
    let heights = heights(&numbers(&object["pulse"], "counts"), columns);
    let rows = lines * 2;
    let top = rows as f64;
    let flares: Vec<f64> = done(object)
        .into_iter()
        .map(|at| (look.now - at).max(0) / (2 * every))
        .filter(|back| *back < columns as i64)
        .map(|back| (columns - 1) as f64 - back as f64)
        .collect();
    let t = look.flicker(5.0);
    for (column, height) in heights.into_iter().enumerate() {
        let q = column as f64;
        // Any record at all has to be seen.
        let busy = match height {
            0.0 => 0.0,
            _ => (height * (top - 1.0)).max(1.0),
        };
        let lick = match look.still {
            true => 0.0,
            false => {
                (q * 0.9 + t * 5.0).sin() * (q * 0.37 - t * 3.1).sin() * 0.8
                    + 0.5 * (q * 2.3 + t * 9.0).sin()
            }
        };
        // Near a goal that got done, the flame goes up over what the data says, in its own color.
        let near = flares.iter().map(|at| 1.0 - (q - at).abs() / 4.5);
        let near = near.fold(0.0, f64::max);
        let flare = if near > 0.0 {
            near.powf(0.6) * (top - 0.5) + lick
        } else {
            0.0
        };
        let flame = (busy + lick * (busy / top * 1.6).min(1.0)).max(busy.min(1.0));
        let pixel = |up: usize| -> Option<Color> {
            let up = up as f64;
            let over = flame.max(flare) - up;
            if over < 0.35 || flame.max(flare) == 0.0 {
                return None;
            }
            let part = |from: f64, to: f64| (up + 0.5 - from) / (to - from).max(1.0);
            let color = match near > 0.0 {
                false => burn(&GREEN_FIRE, 1.03 - 0.95 * part(0.0, flame)),
                // Bright as far as the data goes, and dark above
                true if up < busy => burn(&ORANGE_FIRE, 1.0 - 0.4 * part(0.0, busy)),
                true => burn(&ORANGE_FIRE, 0.5 - 0.45 * part(busy, flare)),
            };
            // The tip fades, so that a flame can end between two pixels.
            Some(if over < 0.7 {
                mix(color, BG, 0.45)
            } else {
                color
            })
        };
        for line in 0..lines {
            let up = rows - 1 - 2 * line;
            half_blocks(grid, (left + column, y + line), pixel(up), pixel(up - 1));
        }
        if grid
            .cell(left + column, y + lines - 1)
            .is_some_and(|cell| cell.ch == ' ' && cell.bg == BG)
        {
            let ash = mix(LINE, BG, 0.3);
            grid.set(left + column, y + lines - 1, '·', ash, None, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fire_is_as_high_as_the_workers_were_busy() {
        let mut pulse = vec![0.0; 40];
        pulse[10..20].fill(16.0);
        pulse[30..40].fill(4.0);
        let heights = heights(&pulse, 20);
        assert_eq!(heights.len(), 20);
        assert_eq!(heights[0], 0.0);
        assert_eq!(heights[7], 1.0);
        // A quarter of the records, and so half of the height
        assert_eq!(heights[18], 0.5);
    }

    #[test]
    fn a_single_record_does_not_burn_to_the_top() {
        let mut pulse = vec![0.0; 40];
        pulse[39] = 1.0;
        let heights = heights(&pulse, 20);
        assert!(heights[19] > 0.0 && heights[19] < 0.5, "{heights:?}");
    }
}
