use crate::screen::{Color, Style};
pub const BG: Color = [0x03, 0x08, 0x05];
pub const DIM: Color = [0x2d, 0x7a, 0x4e];
pub const MID: Color = [0x62, 0xb5, 0x87];
pub const INK: Color = [0xd6, 0xff, 0xe6];
pub const GREEN: Color = [0x35, 0xff, 0x8a];
pub const AMBER: Color = [0xff, 0xb0, 0x2e];
pub const RED: Color = [0xff, 0x45, 0x45];
/// A duration in at most five characters, such as `26s`, `4m`, `1h05` or `3d04h`
pub fn ago(secs: i64) -> String {
    match secs.max(0) {
        secs @ 0..60 => format!("{secs}s"),
        secs @ 60..3600 => format!("{}m", secs / 60),
        secs @ 3600..86400 => format!("{}h{:02}", secs / 3600, secs % 3600 / 60),
        secs => format!("{}d{:02}h", secs / 86400, secs % 86400 / 3600),
    }
}

/// Text on a colored block
pub fn block(color: Color) -> Style {
    Style::bold(BG).on(color)
}
