//! What the pickers share under the mouse. Quick Open, the Command Palette,
//! both symbol pickers, the process, directory, path, branch and list pickers
//! each show a list of rows, and in all nine the wheel moves the selection,
//! a press outside closes the picker and a left press on a row takes it, as
//! VS Code's quick pick does. [`answer_mouse`] is that rule; each picker
//! says only how it closes and what taking a row does.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

/// A picker's list as the mouse sees it.
pub trait PickerRows {
    /// The picker's outer rectangle, as last drawn.
    fn last_rect(&self) -> Rect;
    /// Move the selection one row down, stopping at the last row.
    fn select_next(&mut self);
    /// Move the selection one row up, stopping at the first row.
    fn select_prev(&mut self);
    /// The row drawn at screen row `y`, if a row is drawn there.
    fn row_index_at(&self, y: u16) -> Option<usize>;
    /// Make row `idx` the selected one.
    fn select(&mut self, idx: usize);
}

/// What a mouse event asks of a picker, once [`answer_mouse`] has moved its
/// selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerMouse {
    /// Nothing more: the wheel moved the selection, or the event asks for
    /// nothing.
    Stay,
    /// A left or right press outside the picker: close it.
    Close,
    /// A left press on a row, which is now the selected one: take it.
    Accept,
}

/// The rows one notch of the wheel moves the selection.
const WHEEL_ROWS: usize = 3;

/// The rows one visible page holds in a picker: the list height its last
/// render recorded, or 10 before the first frame.
pub fn page_rows(last_inner_height: u16) -> usize {
    if last_inner_height == 0 {
        10
    } else {
        usize::from(last_inner_height)
    }
}

/// Where Ctrl+F moves a scrolled list: one visible page down from the
/// viewport top `scroll`, selecting the new page's first row at the top.
/// `None` when no row lies past the current viewport (the end is already
/// visible) or the list is empty.
pub fn page_down_row(scroll: usize, page: usize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let target = scroll.saturating_add(page.max(1));
    (target < len).then_some(target)
}

/// Where Ctrl+B moves a scrolled list: one visible page up from the viewport
/// top `scroll`, selecting the new page's first row at the top. `None` when
/// the list is already at the top or empty.
pub fn page_up_row(scroll: usize, page: usize, len: usize) -> Option<usize> {
    if len == 0 || scroll == 0 {
        return None;
    }
    Some(scroll.saturating_sub(page.max(1)))
}

/// One display row of a picker whose list mixes selectable rows with
/// non-selectable ones (group headers, separators, notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageRow {
    /// A selectable row carrying its selection index.
    Selectable(usize),
    /// A group header naming the rows directly below it.
    Header,
    /// Any other non-selectable row, such as a separator or a note.
    Other,
}

/// Where a page turn lands in a display of [`PageRow`]s: the first
/// selectable row at or after `target`, paired with the display offset to
/// show from. A group header directly above that row becomes the page's
/// first line so it travels with the group it names; otherwise the
/// selectable row itself is at the top. `None` when no selectable row lies at
/// or after `target`.
pub fn page_start_row(display: &[PageRow], target: usize) -> Option<(usize, usize)> {
    let pos = (target.min(display.len())..display.len())
        .find(|&i| matches!(display[i], PageRow::Selectable(_)))?;
    let PageRow::Selectable(row) = display[pos] else {
        return None;
    };
    let top = if pos > 0 && display[pos - 1] == PageRow::Header {
        pos - 1
    } else {
        pos
    };
    Some((top, row))
}

/// Answer `m` over an open `picker`: the wheel moves the selection three
/// rows, a left or right press outside the picker asks to close it, and a
/// left press on a row selects that row and asks to take it.
pub fn answer_mouse(picker: &mut impl PickerRows, m: MouseEvent) -> PickerMouse {
    let inside = picker.last_rect().contains(Position::new(m.column, m.row));
    match m.kind {
        MouseEventKind::ScrollDown => {
            for _ in 0..WHEEL_ROWS {
                picker.select_next();
            }
            PickerMouse::Stay
        }
        MouseEventKind::ScrollUp => {
            for _ in 0..WHEEL_ROWS {
                picker.select_prev();
            }
            PickerMouse::Stay
        }
        MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Down(MouseButton::Right)
            if !inside =>
        {
            PickerMouse::Close
        }
        MouseEventKind::Down(MouseButton::Left) => match picker.row_index_at(m.row) {
            Some(idx) => {
                picker.select(idx);
                PickerMouse::Accept
            }
            None => PickerMouse::Stay,
        },
        _ => PickerMouse::Stay,
    }
}

/// [`PickerRows`] for each picker, through its own list methods and its
/// `last_rect` and `selected` fields.
macro_rules! picker_rows {
    ($($picker:ty),* $(,)?) => {$(
        impl PickerRows for $picker {
            fn last_rect(&self) -> Rect {
                self.last_rect
            }
            fn select_next(&mut self) {
                <$picker>::select_next(self)
            }
            fn select_prev(&mut self) {
                <$picker>::select_prev(self)
            }
            fn row_index_at(&self, y: u16) -> Option<usize> {
                <$picker>::row_index_at(self, y)
            }
            fn select(&mut self, idx: usize) {
                self.selected = idx;
            }
        }
    )*};
}

picker_rows!(
    crate::widgets::file_finder::FileFinder,
    crate::widgets::command_palette::CommandPalette,
    crate::widgets::symbol_picker::SymbolPicker,
    crate::widgets::workspace_symbols::WorkspaceSymbolPicker,
    crate::widgets::process_picker::ProcessPicker,
    crate::widgets::zoxide_jump::ZoxideJump,
    crate::widgets::path_picker::PathPicker,
    crate::widgets::branch_picker::BranchPicker,
    crate::widgets::list_picker::ListPicker,
);

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    /// Ten rows drawn from screen row 3 down, inside a box at rows 0..20.
    struct Rows {
        selected: usize,
    }

    const COUNT: usize = 10;
    const LIST_TOP: u16 = 3;

    impl PickerRows for Rows {
        fn last_rect(&self) -> Rect {
            Rect::new(10, 0, 40, 20)
        }
        fn select_next(&mut self) {
            self.selected = (self.selected + 1).min(COUNT - 1);
        }
        fn select_prev(&mut self) {
            self.selected = self.selected.saturating_sub(1);
        }
        fn row_index_at(&self, y: u16) -> Option<usize> {
            let idx = usize::from(y.checked_sub(LIST_TOP)?);
            (idx < COUNT).then_some(idx)
        }
        fn select(&mut self, idx: usize) {
            self.selected = idx;
        }
    }

    fn event(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn the_wheel_moves_the_selection_three_rows_and_stops_at_the_ends() {
        let mut rows = Rows { selected: 0 };
        let down = event(MouseEventKind::ScrollDown, 20, 5);
        assert_eq!(answer_mouse(&mut rows, down), PickerMouse::Stay);
        assert_eq!(rows.selected, 3);
        for _ in 0..5 {
            answer_mouse(&mut rows, down);
        }
        assert_eq!(rows.selected, COUNT - 1, "the last row stops the wheel");
        let up = event(MouseEventKind::ScrollUp, 20, 5);
        assert_eq!(answer_mouse(&mut rows, up), PickerMouse::Stay);
        assert_eq!(rows.selected, COUNT - 4);
        for _ in 0..5 {
            answer_mouse(&mut rows, up);
        }
        assert_eq!(rows.selected, 0, "the first row stops the wheel");
    }

    #[test]
    fn the_wheel_moves_the_selection_wherever_the_pointer_is() {
        let mut rows = Rows { selected: 0 };
        let outside = event(MouseEventKind::ScrollDown, 0, 30);
        assert_eq!(answer_mouse(&mut rows, outside), PickerMouse::Stay);
        assert_eq!(rows.selected, 3);
    }

    #[test]
    fn a_left_or_right_press_outside_closes_the_picker() {
        for button in [MouseButton::Left, MouseButton::Right] {
            for (column, row) in [(9, 5), (50, 5), (20, 20), (0, 0)] {
                let mut rows = Rows { selected: 2 };
                let press = event(MouseEventKind::Down(button), column, row);
                assert_eq!(
                    answer_mouse(&mut rows, press),
                    PickerMouse::Close,
                    "{button:?} press at {column},{row}"
                );
                assert_eq!(rows.selected, 2, "closing moves no selection");
            }
        }
    }

    #[test]
    fn a_left_press_on_a_row_selects_and_takes_it() {
        let mut rows = Rows { selected: 0 };
        let press = event(MouseEventKind::Down(MouseButton::Left), 20, LIST_TOP + 4);
        assert_eq!(answer_mouse(&mut rows, press), PickerMouse::Accept);
        assert_eq!(rows.selected, 4);
    }

    #[test]
    fn a_press_inside_but_on_no_row_asks_for_nothing() {
        // The query field, above the rows; then below the last row.
        for row in [1, LIST_TOP + COUNT as u16] {
            let mut rows = Rows { selected: 2 };
            let press = event(MouseEventKind::Down(MouseButton::Left), 20, row);
            assert_eq!(answer_mouse(&mut rows, press), PickerMouse::Stay);
            assert_eq!(rows.selected, 2);
        }
    }

    #[test]
    fn a_right_press_inside_and_every_other_event_ask_for_nothing() {
        for kind in [
            MouseEventKind::Down(MouseButton::Right),
            MouseEventKind::Down(MouseButton::Middle),
            MouseEventKind::Up(MouseButton::Left),
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Moved,
            MouseEventKind::ScrollLeft,
            MouseEventKind::ScrollRight,
        ] {
            let mut rows = Rows { selected: 2 };
            let press = event(kind, 20, LIST_TOP + 4);
            assert_eq!(
                answer_mouse(&mut rows, press),
                PickerMouse::Stay,
                "{kind:?}"
            );
            assert_eq!(rows.selected, 2, "{kind:?}");
        }
    }

    #[test]
    fn page_start_row_keeps_a_group_header_with_its_first_item() {
        let display = [
            PageRow::Header,
            PageRow::Selectable(0),
            PageRow::Selectable(1),
            PageRow::Header,
            PageRow::Selectable(2),
            PageRow::Other,
            PageRow::Selectable(3),
        ];
        assert_eq!(
            page_start_row(&display, 0),
            Some((0, 0)),
            "a header directly before the first item stays at the page top"
        );
        assert_eq!(
            page_start_row(&display, 2),
            Some((2, 1)),
            "a mid-group item starts the page on its own row"
        );
        assert_eq!(
            page_start_row(&display, 3),
            Some((3, 2)),
            "a page landing on a header keeps it above its first item"
        );
        assert_eq!(
            page_start_row(&display, 5),
            Some((6, 3)),
            "non-header rows are skipped so a selectable row starts the page"
        );
        assert_eq!(
            page_start_row(&display, display.len()),
            None,
            "past the end there is no selectable row"
        );
    }
}
