//! Commands sent from the hotkey thread to the tiler/focus worker thread.

#[derive(Clone, Copy, Debug)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    /// `true` for the "previous" directions (left/up).
    pub fn is_prev(self) -> bool {
        matches!(self, Direction::Left | Direction::Up)
    }
}

pub enum Command {
    /// A desktop switch just happened: stop flashes and focus the new desktop.
    /// Carries the GUID of the desktop we asked to switch to (as a u128) so
    /// the worker focuses a window on that desktop instead of trusting
    /// Windows' "current desktop" query during the transition.
    FocusAfterSwitch(Option<u128>),
    /// Move focus to the previous/next tiled window.
    Focus(Direction),
    /// Move the focused window in the tile order.
    Reorder(Direction),
    /// Toggle the focused window between floating and tiled.
    ToggleFloat,
    /// Move the focused window to an edge of the tile order (stays tiled).
    Snap(Direction),
    /// Adjust the master ratio for the focused window's desktop + monitor.
    AdjustRatio(f64),
    /// Apply a hot-reloaded config (tiling/float settings).
    Reload(Box<crate::config::Config>),
}
