//! Render-owned hit regions.
use super::{
    components::reader::{ReviewStage, VisibleRows},
    shell::Action,
};
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Position, Rect},
};
use std::cell::{Cell, RefCell};

pub(super) fn page_alias(key: KeyEvent) -> Option<KeyEvent> {
    let code = match (key.code, key.modifiers) {
        (KeyCode::Char('f'), KeyModifiers::CONTROL) => KeyCode::PageDown,
        (KeyCode::Char('b'), KeyModifiers::CONTROL) => KeyCode::PageUp,
        _ => return None,
    };
    Some(KeyEvent {
        code,
        modifiers: KeyModifiers::NONE,
        ..key
    })
}

#[derive(Clone, Copy)]
pub enum Target {
    Workspace(super::workspace::Scope, super::workspace::Region),
    Done,
    TreeFold(usize),
    TreeMark(usize),
    BatchControl(usize, bool),
    BatchEdit,
    BatchDetails,
    DiscoverFocus(bool),
    Action(Action),
    NavigationBlocked,
    DismissDialog,
    Key(KeyEvent),
    More,
    MoreRow(usize),
    ChoiceRow(usize),
    Destination(super::app::Tab),
    LocalDestination(usize, usize),
    Row(usize),
    SavedCopy(usize),
    Filter,
    FormControl(usize, bool),
    FormAction(super::forms::Command),
    ToolInstallControl(usize, bool),
    ToolInstallProvider,
    ToolAttemptRow(usize),
    ToolsControl(usize, bool),
    ToolsRow(usize),
    ToolDeclarationField(usize),
    ToolDeclarationReview,
    Picker(usize, bool),
    PickerDetails,
    Back,
    Continue,
}
#[derive(Clone, Copy)]
pub enum Wheel {
    Content,
    Rows,
    SavedCopies,
    Choices,
    Details,
    Overlay,
    Preview,
    GitPatch,
    Tools,
}
struct Hit {
    area: Rect,
    click: Option<Target>,
    wheel: Option<Wheel>,
}
#[derive(Clone, Copy)]
struct RenderedReview {
    stage: ReviewStage,
    rows: VisibleRows,
    current: bool,
}

#[derive(Default)]
pub struct Hits {
    regions: RefCell<Vec<Hit>>,
    size: Cell<(u16, u16)>,
    input_focus: Cell<bool>,
    workspace: Cell<Option<super::workspace::Workspace>>,
    actions: RefCell<Vec<super::components::ActionButton>>,
    review: Cell<Option<RenderedReview>>,
    max_scroll: Cell<Option<usize>>,
    feedback: RefCell<Option<String>>,
    help_actions: RefCell<Vec<super::components::menu::Item>>,
    page_rows: Cell<u16>,
}
impl Hits {
    pub fn begin(&self, area: Rect) {
        self.clear();
        self.invalidate_review();
        self.max_scroll.set(None);
        self.feedback.borrow_mut().take();
        self.help_actions.borrow_mut().clear();
        self.workspace.set(None);
        self.size.set((area.width, area.height));
        self.input_focus.set(true);
        self.page_rows.set(1);
    }
    /// These are snapshots of the last foreground render, separate from
    /// hit regions invalidated by keyboard or pointer dispatch.
    pub fn set_feedback(&self, text: String) {
        *self.feedback.borrow_mut() = Some(text);
    }
    pub fn feedback(&self) -> Option<String> {
        self.feedback.borrow().clone()
    }
    pub fn set_help_actions(&self, actions: Vec<super::components::menu::Item>) {
        *self.help_actions.borrow_mut() = actions;
    }
    pub fn help_actions(&self) -> Vec<super::components::menu::Item> {
        self.help_actions.borrow().clone()
    }
    pub fn page_rows(&self) -> u16 {
        self.page_rows.get().max(1)
    }
    pub fn set_page_rows(&self, rows: u16) {
        self.page_rows.set(rows.max(1));
    }
    pub fn observe_render(&self, rows: VisibleRows) {
        self.max_scroll
            .set((rows.max_scroll > 0).then_some(rows.max_scroll));
    }
    pub fn max_scroll(&self) -> Option<usize> {
        self.max_scroll.get()
    }
    pub fn observe_review(&self, stage: ReviewStage, rows: VisibleRows) {
        self.review.set(Some(RenderedReview {
            stage,
            rows,
            current: true,
        }));
    }
    pub fn invalidate_review(&self) {
        self.review.set(None);
    }
    pub fn hide_review_tail(&self) {
        self.review.set(self.review.get().map(|mut review| {
            review.current = false;
            review
        }));
    }
    pub fn review_end(&self, stage: ReviewStage) -> Option<usize> {
        self.review
            .get()
            .filter(|review| review.stage == stage)
            .map(|review| review.rows.max_scroll)
    }
    pub fn review_tail_drawn(&self, stage: ReviewStage) -> bool {
        self.review.get().is_some_and(|review| {
            review.stage == stage && review.current && review.rows.shows_tail()
        })
    }
    pub fn input_focus_allowed(&self) -> bool {
        self.input_focus.get()
    }
    pub fn input_focus(&self, allowed: bool) {
        self.input_focus.set(allowed);
    }
    pub fn size(&self) -> (u16, u16) {
        self.size.get()
    }
    pub fn clear(&self) {
        self.regions.borrow_mut().clear();
        self.actions.borrow_mut().clear();
    }
    pub fn retain_file_rows(&self) {
        self.regions
            .borrow_mut()
            .retain(|hit| matches!(hit.click, Some(Target::Row(_))));
        self.actions.borrow_mut().clear();
    }
    pub fn present(&self, action: super::components::ActionButton) {
        if !self
            .actions
            .borrow()
            .iter()
            .any(|a| a.label == action.label && a.key == action.key)
        {
            self.actions.borrow_mut().push(action);
        }
    }
    pub fn invalidate_workspace(&self) {
        self.workspace.set(None);
    }
    pub fn bind_workspace(&self, workspace: super::workspace::Workspace) {
        self.workspace.set(Some(workspace));
    }
    pub fn workspace(&self, size: (u16, u16)) -> Option<super::workspace::Workspace> {
        (self.size() == size)
            .then(|| self.workspace.get())
            .flatten()
    }
    pub fn actions(&self) -> Vec<super::components::ActionButton> {
        self.actions.borrow().clone()
    }
    pub fn click(&self, area: Rect, target: Target) {
        self.regions.borrow_mut().push(Hit {
            area,
            click: Some(target),
            wheel: None,
        });
    }
    pub fn wheel(&self, area: Rect, target: Wheel) {
        self.regions.borrow_mut().push(Hit {
            area,
            click: None,
            wheel: Some(target),
        });
    }
    pub fn target(&self, x: u16, y: u16) -> Option<Target> {
        self.regions.borrow().iter().rev().find_map(|r| {
            r.area
                .contains(Position::new(x, y))
                .then_some(r.click)
                .flatten()
        })
    }
    pub fn scroll(&self, x: u16, y: u16) -> Option<Wheel> {
        self.regions.borrow().iter().rev().find_map(|r| {
            r.area
                .contains(Position::new(x, y))
                .then_some(r.wheel)
                .flatten()
        })
    }
}
