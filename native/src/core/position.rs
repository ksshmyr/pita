//! 表示位置（Dittoの3択が土台） (`position.ts` の移植)。
//! caret位置はWindows API検証が要るため、まずはカーソル近くで代替する。
//! 実際の移動は Win32 側が行い、ここの計算はその鏡像で、
//! クランプ計算をテスト可能にするために置く。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayPositionMode {
    Cursor,
    Center,
    Previous,
}

pub const DISPLAY_POSITION_MODES: [DisplayPositionMode; 3] = [
    DisplayPositionMode::Cursor,
    DisplayPositionMode::Center,
    DisplayPositionMode::Previous,
];

impl DisplayPositionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            DisplayPositionMode::Cursor => "cursor",
            DisplayPositionMode::Center => "center",
            DisplayPositionMode::Previous => "previous",
        }
    }

    /// TS 版 `isDisplayPositionMode` 相当 (保存値の検証用)
    pub fn from_str(value: &str) -> Option<DisplayPositionMode> {
        DISPLAY_POSITION_MODES
            .iter()
            .find(|mode| mode.as_str() == value)
            .copied()
    }

    pub fn label(&self) -> &'static str {
        match self {
            DisplayPositionMode::Cursor => "カーソル近く",
            DisplayPositionMode::Center => "画面中央",
            DisplayPositionMode::Previous => "前回位置",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// カーソルから少しずらして開く（カーソル自体を隠さないため）。
pub const CURSOR_OFFSET: i32 = 12;

/// ウィンドウが作業領域（タスクバーを除く）からはみ出さないよう寄せる。
/// ウィンドウが作業領域より大きい場合は左上に合わせる。
pub fn clamp_to_work_area(pos: Point, size: Size, area: Rect) -> Point {
    let max_x = area.x + (area.width - size.width).max(0);
    let max_y = area.y + (area.height - size.height).max(0);
    Point {
        x: pos.x.clamp(area.x, max_x),
        y: pos.y.clamp(area.y, max_y),
    }
}

pub struct DisplayPositionArgs {
    pub cursor: Point,
    pub size: Size,
    pub work_area: Rect,
    pub previous: Option<Point>,
}

/// モードごとの表示位置。previous で前回位置がなければ中央に倒す。
/// center は作業領域の中央。
pub fn compute_display_position(mode: DisplayPositionMode, args: &DisplayPositionArgs) -> Point {
    let DisplayPositionArgs { cursor, size, work_area, previous } = *args;
    if mode == DisplayPositionMode::Previous {
        if let Some(previous) = previous {
            return clamp_to_work_area(previous, size, work_area);
        }
    }
    if mode == DisplayPositionMode::Cursor {
        return clamp_to_work_area(
            Point { x: cursor.x + CURSOR_OFFSET, y: cursor.y + CURSOR_OFFSET },
            size,
            work_area,
        );
    }
    // Math.floor((a - b) / 2) は負数でも切り下げるため div_euclid を使う
    clamp_to_work_area(
        Point {
            x: work_area.x + (work_area.width - size.width).div_euclid(2),
            y: work_area.y + (work_area.height - size.height).div_euclid(2),
        },
        size,
        work_area,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect { x: 0, y: 0, width: 1920, height: 1040 }
    }

    fn size() -> Size {
        Size { width: 420, height: 560 }
    }

    #[test]
    fn clamp_pulls_back_from_bottom_right() {
        assert_eq!(
            clamp_to_work_area(Point { x: 1800, y: 900 }, size(), area()),
            Point { x: 1500, y: 480 }
        );
    }

    #[test]
    fn clamp_negative_coordinates_use_area_origin() {
        let left = Rect { x: -1920, y: 0, width: 1920, height: 1040 };
        assert_eq!(
            clamp_to_work_area(Point { x: -2000, y: -10 }, size(), left),
            Point { x: -1920, y: 0 }
        );
    }

    #[test]
    fn clamp_larger_than_area_aligns_top_left() {
        assert_eq!(
            clamp_to_work_area(
                Point { x: 100, y: 100 },
                Size { width: 2000, height: 1200 },
                area()
            ),
            Point { x: 0, y: 0 }
        );
    }

    fn args(cursor: Point, previous: Option<Point>) -> DisplayPositionArgs {
        DisplayPositionArgs { cursor, size: size(), work_area: area(), previous }
    }

    #[test]
    fn cursor_mode_offsets_a_little() {
        assert_eq!(
            compute_display_position(
                DisplayPositionMode::Cursor,
                &args(Point { x: 500, y: 300 }, None)
            ),
            Point { x: 512, y: 312 }
        );
    }

    #[test]
    fn center_mode_is_work_area_center() {
        assert_eq!(
            compute_display_position(
                DisplayPositionMode::Center,
                &args(Point { x: 0, y: 0 }, None)
            ),
            Point { x: 750, y: 240 }
        );
    }

    #[test]
    fn previous_mode_or_center_fallback() {
        assert_eq!(
            compute_display_position(
                DisplayPositionMode::Previous,
                &args(Point { x: 0, y: 0 }, Some(Point { x: 100, y: 120 }))
            ),
            Point { x: 100, y: 120 }
        );
        assert_eq!(
            compute_display_position(
                DisplayPositionMode::Previous,
                &args(Point { x: 0, y: 0 }, None)
            ),
            Point { x: 750, y: 240 }
        );
    }
}
